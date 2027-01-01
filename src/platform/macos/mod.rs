//! Update the same live and persistent modifier maps as macOS Modifier Keys.
#[cfg(target_os = "macos")]
mod hid;
mod keyboard;
mod keymap;
#[cfg(target_os = "macos")]
mod saved;
#[cfg(test)]
mod tests;

use crate::model::{Action, ApplyResult, Keyboard, Mapping, Target, WriteAccess};
use keymap::KeyMap;
use std::io;

#[cfg(target_os = "macos")]
use {
    super::{Direct, Platform},
    crate::{
        app::Application,
        model::{Backend, LinkingCapability},
    },
    std::fs::File,
};

#[cfg(target_os = "macos")]
pub(crate) struct MacOS;

#[cfg(target_os = "macos")]
impl Platform for MacOS {
    type System = Self;
    type Auth = Direct;
    const HELP: &'static str = "\
macOS uses System Settings → Keyboard → Keyboard Shortcuts → Modifier Keys.
Use 'internal' for the built-in keyboard. SAVED shows the macOS preference
for this user and Mac. LIVE shows the active HID modifier map.
Shared or unavailable preferences are read-only. An unreadable HID modifier
table shows LIVE unknown and blocks changes.";

    fn application() -> Application<Self, Direct> {
        Application::new(Self, Direct)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Live,
    Saved,
}

trait Service {
    fn preference_key(&self) -> Option<&str>;
    // All services use the same preferences domain. Saved reads use its cache,
    // and successful saved writes already synchronize it.
    fn sync_preferences(&self) -> io::Result<()>;
    // None is an absent preference. A live map is always present, possibly empty.
    fn read(&self, layer: Layer) -> io::Result<Option<KeyMap>>;
    fn write(&self, layer: Layer, map: Option<&KeyMap>) -> io::Result<()>;
}

const MISSING_KEY: &str = "macOS Modifier Keys preference key unavailable";
const SHARED_KEY: &str = "keyboards share a macOS Modifier Keys preference";

struct Device<S> {
    id: String,
    name: String,
    instance: String,
    service: S,
}

impl<S: Service> Device<S> {
    fn ambiguous(&self, devices: &[Self]) -> bool {
        devices.iter().filter(|other| self.id == other.id).count() > 1
    }

    fn shares_preference(&self, devices: &[Self]) -> bool {
        let key = self.service.preference_key();
        key.is_some()
            && devices
                .iter()
                .filter(|other| key == other.service.preference_key())
                .count()
                > 1
    }

    fn saved_state(
        &self,
        devices: &[Self],
        synced: &io::Result<()>,
    ) -> (Option<bool>, WriteAccess) {
        if self.service.preference_key().is_none() {
            return (None, WriteAccess::ReadOnly(MISSING_KEY.into()));
        }
        if let Err(e) = synced {
            return (None, WriteAccess::ReadOnly(e.to_string()));
        }
        let configured = match self.service.read(Layer::Saved) {
            // An absent preference is the system default, unlike a failed read.
            Ok(map) => map.unwrap_or_default().mapping().swapped(),
            Err(e) => {
                return (
                    None,
                    WriteAccess::ReadOnly(format!("macOS Modifier Keys: {e}")),
                );
            }
        };
        let access = if self.shares_preference(devices) {
            WriteAccess::ReadOnly(SHARED_KEY.into())
        } else if configured.is_none() {
            WriteAccess::ReadOnly("custom macOS Modifier Keys preference".into())
        } else {
            WriteAccess::Writable
        };
        (configured, access)
    }

    fn read(&self, layer: Layer) -> io::Result<Option<KeyMap>> {
        self.service
            .read(layer)
            .map_err(|e| io::Error::new(e.kind(), format!("{} {layer:?}: {e}", self.id)))
    }
}

fn sync_preferences(devices: &[Device<impl Service>]) -> io::Result<()> {
    devices
        .iter()
        .find(|device| device.service.preference_key().is_some())
        .map_or(Ok(()), |device| device.service.sync_preferences())
}

fn matches(id: &str, selector: &str) -> bool {
    id == selector || (selector == "internal" && id.starts_with("builtin:"))
}

fn describe(devices: &[Device<impl Service>]) -> Vec<Keyboard> {
    let synced = sync_preferences(devices);
    devices
        .iter()
        .map(|device| {
            let live = device.read(Layer::Live);
            let (configured, access) = device.saved_state(devices, &synced);
            Keyboard {
                id: device.id.clone(),
                instance: device.instance.clone(),
                name: device.name.clone(),
                mapping: match live {
                    Ok(Some(map)) => map.mapping(),
                    Ok(None) => Mapping::Unknown("missing HID service".into()),
                    Err(e) => Mapping::Unknown(e.to_string()),
                },
                configured,
                access,
                restart_required: false,
                ambiguous: device.ambiguous(devices),
            }
        })
        .collect()
}

#[cfg(target_os = "macos")]
impl Backend for MacOS {
    fn link_capability(&self) -> LinkingCapability {
        LinkingCapability::Switchable
    }

    fn matches(&self, id: &str, selector: &str) -> bool {
        matches(id, selector)
    }

    fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
        Ok(describe(&hid::discover()?))
    }

    fn update(&self, target: Target<'_>, action: Action) -> io::Result<ApplyResult> {
        // Serialize CLI/tray writes from this installation without a lock file.
        let executable = File::open(std::env::current_exe()?)?;
        executable.try_lock().map_err(io::Error::from)?;
        update(&hid::discover()?, target, action)
    }
}

struct Change<'a, S> {
    device: &'a Device<S>,
    layer: Layer,
    before: Option<KeyMap>,
    after: Option<KeyMap>,
}

impl<'a, S: Service> Change<'a, S> {
    fn prepare(device: &'a Device<S>, layer: Layer) -> io::Result<Self> {
        let before = device.read(layer)?;
        if layer == Layer::Live && before.is_none() {
            return Err(io::Error::other(format!(
                "{}: missing HID service",
                device.id
            )));
        }
        Ok(Self {
            device,
            layer,
            before,
            after: None,
        })
    }

    fn resolve(&mut self, enabled: bool) -> io::Result<()> {
        let empty = KeyMap::default();
        let original = self.before.as_ref().unwrap_or(&empty);
        let next = original
            .changed(enabled)
            .map_err(|e| io::Error::other(format!("{} {:?}: {e}", self.device.id, self.layer)))?;
        // Preserve an explicit empty preference on no-op. Removing the last
        // pair deletes the preference, but live maps always remain present.
        let keep_empty =
            self.layer == Layer::Live || self.before.as_ref().is_some_and(KeyMap::is_empty);
        self.after = (keep_empty || !next.is_empty()).then_some(next);
        Ok(())
    }

    fn check(&self, expected: &Option<KeyMap>) -> io::Result<()> {
        if self.device.read(self.layer)? != *expected {
            return Err(io::Error::other(format!(
                "{} {:?}: modifier mapping changed or failed verification",
                self.device.id, self.layer
            )));
        }
        Ok(())
    }

    fn rollback(&self) -> io::Result<()> {
        if self.layer == Layer::Saved {
            self.device.service.sync_preferences()?;
        }
        let current = self.device.read(self.layer)?;
        if current == self.before {
            return Ok(());
        }
        // Never undo another writer's edit.
        if current != self.after {
            return Err(io::Error::other("concurrent modifier change"));
        }
        self.device
            .service
            .write(self.layer, self.before.as_ref())?;
        self.check(&self.before)
    }
}

fn update<S: Service>(
    devices: &[Device<S>],
    target: Target<'_>,
    action: Action,
) -> io::Result<ApplyResult> {
    let selected = target.select(devices, |d, selector| matches(&d.id, selector))?;
    for device in selected {
        if device.ambiguous(devices) {
            return Err(io::Error::other(format!(
                "{}: keyboards share an ID",
                device.id
            )));
        }
        if device.service.preference_key().is_none() {
            return Err(io::Error::other(format!("{}: {MISSING_KEY}", device.id)));
        }
        if device.shares_preference(devices) {
            return Err(io::Error::other(format!("{}: {SHARED_KEY}", device.id)));
        }
    }

    // Saved and live maps may contain different unrelated assignments. Preflight each
    // separately and only use the live layer to resolve a toggle.
    let mut changes = Vec::new();
    for layer in [Layer::Live, Layer::Saved] {
        if layer == Layer::Saved {
            sync_preferences(selected)?;
        }
        for device in selected {
            changes.push(Change::prepare(device, layer)?);
        }
    }
    let enabled = action.resolve(
        changes
            .iter()
            .filter(|c| c.layer == Layer::Live)
            .map(|c| Ok(c.before.as_ref().unwrap().mapping())),
    )?;
    for change in &mut changes {
        change.resolve(enabled)?;
    }

    let mut written = Vec::new();
    let result = (|| {
        for change in &changes {
            if change.before == change.after {
                continue;
            }
            // Refresh immediately before overwriting a preference. The write
            // itself synchronizes again, so its readback can use the cache.
            if change.layer == Layer::Saved {
                change.device.service.sync_preferences()?;
            }
            change.check(&change.before)?;
            written.push(change);
            change
                .device
                .service
                .write(change.layer, change.after.as_ref())
                .map_err(|e| {
                    io::Error::other(format!("{} {:?}: {e}", change.device.id, change.layer))
                })?;
            change.check(&change.after)?;
        }
        // Catch removals or outside edits while other keyboards were updated.
        sync_preferences(selected)?;
        for change in &changes {
            change.check(&change.after)?;
        }
        Ok::<_, io::Error>(())
    })();
    if let Err(e) = result {
        let mut error = e.to_string();
        for change in written.into_iter().rev() {
            if let Err(reason) = change.rollback() {
                error.push_str(&format!(
                    ", {} {:?}: rollback unconfirmed ({reason})",
                    change.device.id, change.layer
                ));
            }
        }
        return Err(io::Error::other(error));
    }
    Ok(ApplyResult::Applied(enabled))
}
