//! Linux implementation. Resolve device IDs again in the privileged process.
mod access;
mod discovery;
mod evdev;
mod files;
mod prompt;
mod rules;
mod selectors;
mod tray;
mod watch;

use super::{Entry, Platform};
use crate::app::Application;
use crate::model::{self, Action, ApplyResult, Backend, Keyboard, LinkingCapability, Mapping};
use discovery::Keyboard as Physical;
use prompt::Prompt;
use std::io;

pub(crate) struct Linux;
pub(crate) struct System;

impl Platform for Linux {
    type System = System;
    type Auth = Prompt;

    const HELP: &'static str = "\
Linux access management

  capswap access grant USER   Allow one active local user to use the helper
  capswap access revoke USER  Restore standard authorization for that user

Use 'internal' for the built-in AT keyboard. Changes use polkit or sudo.
SAVED reports the native capswap udev rule. LIVE reports the driver map.
Run 'sudo capswap status' to verify an unknown live mapping.
After installing the package, run 'sudo capswap access grant \"$USER\"'
to enable passwordless CLI and tray access.";

    fn application() -> Application<System, Prompt> {
        Application::new(System, Prompt::default())
    }

    fn entry(args: &[String]) -> io::Result<Entry<'_>> {
        match args {
            [cmd, rest @ ..] if cmd == access::ENTRY => return access::run(rest),
            _ => {
                let Some((action, user)) = access::admin::parse(args) else {
                    return Ok(Entry::Public);
                };
                access::admin::configure(action, user)?;
            }
        }
        Ok(Entry::Handled)
    }

    fn prepare_tray() -> io::Result<()> {
        tray::wait_for_tray().map_err(io::Error::other)
    }
}

fn describe(devices: &[Physical]) -> Vec<Keyboard> {
    devices
        .iter()
        .map(|device| Keyboard {
            id: device.id.clone(),
            name: device.name.clone(),
            configured: rules::configured(device),
            instance: selectors::instance(device),
            restart_required: false,
            mapping: evdev::inspect(&device.nodes)
                .unwrap_or_else(|e| Mapping::Unknown(e.to_string())),
            ambiguous: ambiguous(devices, device),
        })
        .collect()
}

fn effective_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

fn require_root() -> io::Result<()> {
    if effective_uid() != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "use sudo to change keyboard mappings",
        ));
    }
    Ok(())
}

impl Backend for System {
    fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
        Ok(describe(&discovery::discover()?))
    }

    fn link_capability(&self) -> LinkingCapability {
        LinkingCapability::Switchable
    }

    fn matches(&self, id: &str, selector: &str) -> bool {
        id == selector || (selector == "internal" && id.starts_with("i8042:"))
    }

    fn update(&self, id: &str, action: Action) -> io::Result<ApplyResult> {
        update(Some(id), action)
    }

    fn update_all(&self, action: Action) -> io::Result<ApplyResult> {
        update(None, action)
    }

    fn warning(&self) -> Option<&'static str> {
        let entries = std::fs::read_dir("/sys/class/input").ok()?;
        entries
            .flatten()
            .any(|e| {
                e.file_name().as_encoded_bytes().starts_with(b"event")
                    && std::fs::read_to_string(e.path().join("device/name"))
                        .is_ok_and(|s| s.trim() == "keyd virtual keyboard")
            })
            .then_some("keyd is active. A second swap can cancel the first.")
    }
}

fn ambiguous(devices: &[Physical], device: &Physical) -> bool {
    let tag = discovery::fingerprint(selectors::key(device));
    devices
        .iter()
        .filter(|d| discovery::fingerprint(selectors::key(d)) == tag)
        .count()
        != 1
}

// None explicitly requests all devices. Some("") still requires exactly one.
fn select_devices<'a>(
    devices: &'a [Physical],
    selector: Option<&str>,
) -> io::Result<Vec<&'a Physical>> {
    if devices.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no keyboards connected",
        ));
    }
    let chosen = match selector {
        None => devices.iter().collect(),
        Some(id) => vec![model::select(
            devices
                .iter()
                .filter(|k| id.is_empty() || System.matches(&k.id, id)),
        )?],
    };
    if chosen.iter().any(|k| ambiguous(devices, k)) {
        return Err(io::Error::other("cannot distinguish keyboard instances"));
    }
    Ok(chosen)
}

fn toggle_target(maps: impl IntoIterator<Item = io::Result<Mapping>>) -> io::Result<bool> {
    let mut target = None;
    for map in maps {
        let next = match map? {
            Mapping::Normal => true,
            Mapping::Swapped => false,
            _ => {
                return Err(io::Error::other(
                    "cannot toggle an inconsistent or custom keymap",
                ));
            }
        };
        if target
            .replace(next)
            .is_some_and(|previous| previous != next)
        {
            return Err(io::Error::other(
                "keyboards differ, use 'on --all' or 'off --all'",
            ));
        }
    }
    target.ok_or_else(|| io::Error::other("no keyboards connected"))
}

fn update(selector: Option<&str>, action: Action) -> io::Result<ApplyResult> {
    require_root()?;
    let dir = rules::lock()?;
    let devices = discovery::discover()?;
    let chosen = select_devices(&devices, selector)?;
    let target = match action {
        Action::Set(value) => value,
        Action::Switch => toggle_target(chosen.iter().map(|k| evdev::inspect(&k.nodes)))?,
    };
    let changes = rules::Plan::prepare(&chosen, target)?;
    // A single transaction spans every physical keyboard and all its nodes.
    evdev::change(chosen.iter().flat_map(|k| &k.nodes), target, || {
        changes.commit(&dir)
    })?;
    Ok(ApplyResult::Applied(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use discovery::{Node, Scan};

    #[test]
    fn only_at_devices_use_the_internal_alias() {
        assert!(System.matches("i8042:serio0", "internal"));
        assert!(!System.matches("usb:abc", "internal"));
        assert!(System.matches("usb:abc", "usb:abc"));
        assert!(!System.matches("usb:abc", "usb"));
    }

    #[test]
    fn privileged_snapshots_override_local_read_errors() {
        use crate::app::Snapshot;
        // Both legacy readers and those with a trailing diagnostic field.
        for suffix in ["", "|"] {
            let rows = format!(
                "i8042:serio0 off false false AT Translated Set 2 keyboard{suffix}\t\
                 usb:04fe:0021:port:0000000000000000:3:2 off false false PFU Limited HHKB-Hybrid{suffix}"
            );
            let mut app = Application::new(System, Prompt::with_live_snapshot(&rows));
            app.panel_opened();
            let Snapshot::Ready {
                devices,
                offer_verification,
            } = app.snapshot().unwrap()
            else {
                panic!("expected an authorized snapshot");
            };
            assert!(!offer_verification);
            assert_eq!(devices.len(), 2);
            assert_ne!(devices[0].id, devices[1].id);
            assert_eq!(devices[0].name, "AT Translated Set 2 keyboard");
            assert_eq!(devices[1].name, "PFU Limited HHKB-Hybrid");
            for device in devices {
                assert_eq!(device.mapping, Mapping::Normal);
                assert_eq!(device.configured, Some(false));
                assert!(!device.restart_required);
            }
        }
    }

    fn keyboard(id: &str, event: &str) -> Physical {
        Physical {
            name: "Keyboard".into(),
            id: id.into(),
            nodes: vec![Node {
                event: event.into(),
                instance: event.into(),
                dev: (13, 64),
                scan: Scan::Hid,
            }],
        }
    }

    #[test]
    fn a_missing_device_reports_its_node_and_never_uses_the_saved_value() {
        let id = "usb:a";
        let rows = describe(&[keyboard(id, "event4294967295")]);
        assert_eq!(rows[0].configured, Some(false));
        let Mapping::Unknown(reason) = &rows[0].mapping else {
            panic!("missing device appeared live")
        };
        assert!(reason.contains("/dev/input/event4294967295"));
    }

    #[test]
    fn all_is_explicit_and_never_targets_colliding_slots() {
        let mut devices = vec![
            keyboard("usb:a:serial:11", "event8"),
            keyboard("usb:b", "event9"),
        ];
        assert_eq!(select_devices(&devices, None).unwrap().len(), 2);
        assert!(select_devices(&devices, Some("")).is_err());
        assert!(select_devices(&[], None).is_err());
        devices.push(keyboard("usb:a:serial:22", "event10"));
        assert!(select_devices(&devices, None).is_err());
        assert!(select_devices(&devices, Some("usb:a:serial:11")).is_err());
        assert!(select_devices(&devices, Some("usb:b")).is_ok());
    }

    #[test]
    fn switch_all_requires_one_known_value() {
        use Mapping::{Custom, Mixed, Normal, Swapped};
        assert!(toggle_target([Ok(Normal), Ok(Normal)]).unwrap());
        assert!(!toggle_target([Ok(Swapped), Ok(Swapped)]).unwrap());
        for other in [
            Swapped,
            Custom,
            Mixed,
            Mapping::Unknown("no permission".into()),
        ] {
            assert!(toggle_target([Ok(Normal), Ok(other)]).is_err());
        }
        assert!(toggle_target([]).is_err());
    }
}
