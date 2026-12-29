//! Update the same live and persistent modifier maps as macOS Modifier Keys.
mod hid;
mod keymap;
mod saved;
#[cfg(test)]
mod tests;

use super::{Direct, Platform};
use crate::app::Application;
use crate::model::{Action, ApplyResult, Backend, Keyboard, LinkingCapability, Mapping, Target};
use keymap::KeyMap;
use std::fs::File;
use std::io;

pub(crate) struct MacOS;

impl Platform for MacOS {
    type System = Self;
    type Auth = Direct;
    const HELP: &'static str = "\
macOS uses System Settings → Keyboard → Keyboard Shortcuts → Modifier Keys.
Use 'internal' for the built-in keyboard. SAVED shows the macOS preference
for this user and Mac. LIVE shows the active HID modifier map.
macOS can share a preference across keyboards of the same model. Capswap
refuses changes if connected keyboards share a preference.";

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
    // None is an absent preference. A live map is always present, possibly empty.
    fn read(&self, layer: Layer) -> io::Result<Option<KeyMap>>;
    fn write(&self, layer: Layer, map: Option<&KeyMap>) -> io::Result<()>;
}

struct Device<S> {
    id: String,
    name: String,
    instance: String,
    service: S,
}

impl<S: Service> Device<S> {
    fn ambiguous(&self, devices: &[Self]) -> bool {
        let key = self.service.preference_key();
        devices
            .iter()
            .filter(|other| {
                self.id == other.id || key.is_some() && key == other.service.preference_key()
            })
            .count()
            > 1
    }

    fn read(&self, layer: Layer) -> io::Result<Option<KeyMap>> {
        self.service
            .read(layer)
            .map_err(|e| io::Error::new(e.kind(), format!("{} {layer:?}: {e}", self.id)))
    }
}

fn matches(id: &str, selector: &str) -> bool {
    id == selector || (selector == "internal" && id.starts_with("builtin:"))
}

fn describe(devices: &[Device<impl Service>]) -> Vec<Keyboard> {
    devices
        .iter()
        .map(|device| {
            let live = device.read(Layer::Live);
            let saved = device.read(Layer::Saved);
            Keyboard {
                id: device.id.clone(),
                instance: device.instance.clone(),
                name: device.name.clone(),
                mapping: match live {
                    Ok(Some(map)) => map.mapping(),
                    Ok(None) => Mapping::Unknown("missing HID service".into()),
                    Err(e) => Mapping::Unknown(e.to_string()),
                },
                configured: saved
                    .ok()
                    .and_then(|map| map.unwrap_or_default().mapping().swapped()),
                restart_required: false,
                ambiguous: device.ambiguous(devices),
            }
        })
        .collect()
}

impl Backend for MacOS {
    fn link_capability(&self) -> LinkingCapability {
        LinkingCapability::Switchable
    }

    fn write_block_reason(&self, keyboard: &Keyboard) -> Option<&'static str> {
        // An absent preference reads as Some(false). None means the preference
        // cannot be resolved, read or safely updated.
        keyboard
            .configured
            .is_none()
            .then_some("Modifier Keys preference unavailable or customized")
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
        let original = self.before.as_ref().cloned().unwrap_or_default();
        let next = original
            .changed(enabled)
            .map_err(|e| io::Error::other(format!("{} {:?}: {e}", self.device.id, self.layer)))?;
        // System Settings removes the preference when its last pair is removed.
        // Preserve the distinction between absent and empty during rollback.
        self.after = if next == original {
            self.before.clone()
        } else if self.layer == Layer::Saved && next.is_empty() {
            None
        } else {
            Some(next)
        };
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
                "{}: keyboards share an ID or a macOS Modifier Keys preference",
                device.id
            )));
        }
        if device.service.preference_key().is_none() {
            return Err(io::Error::other(format!(
                "{}: macOS Modifier Keys preference key unavailable",
                device.id
            )));
        }
    }

    // Save and live may contain different unrelated assignments. Preflight each
    // separately and only use the live layer to resolve a toggle.
    let mut changes = Vec::new();
    for layer in [Layer::Live, Layer::Saved] {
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
