//! Linux implementation. Resolve device IDs again in the privileged process.
#[cfg(feature = "tray")]
mod prompt;
#[cfg(feature = "tray")]
mod watch;
#[cfg(feature = "tray")]
pub(crate) use prompt::Prompt;
pub(crate) mod access;
mod discovery;
mod evdev;
mod store;

use crate::model::{self, Action, Backend, Keyboard, Mapping};
use discovery::Keyboard as Physical;
use std::io;
use std::path::Path;

pub(crate) struct System;

fn describe(devices: &[Physical], enabled: &store::Enabled) -> Vec<Keyboard> {
    devices
        .iter()
        .map(|device| Keyboard {
            id: device.id.clone(),
            name: device.name.clone(),
            configured: enabled.contains(&device.id),
            mapping: evdev::inspect(&device.nodes)
                .unwrap_or_else(|e| Mapping::Unknown(e.to_string())),
            ambiguous: devices.iter().filter(|d| d.id == device.id).count() != 1,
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
        Ok(describe(
            &discovery::discover()?,
            &store::read(Path::new(store::ROOT))?,
        ))
    }

    fn update(&self, id: &str, action: Action) -> io::Result<bool> {
        require_root()?;
        let state = store::Locked::acquire(Path::new(store::ROOT))?;
        let devices = discovery::discover()?;
        let keyboard = model::select(&devices, id, |k| &k.id)?;
        let mut enabled = state.read()?;
        let target = match action {
            Action::Set(value) => value,
            Action::Switch => match evdev::inspect(&keyboard.nodes)? {
                Mapping::Normal => true,
                Mapping::Swapped => false,
                _ => {
                    return Err(io::Error::other(
                        "cannot toggle an inconsistent or custom keymap",
                    ));
                }
            },
        };
        evdev::change(&keyboard.nodes, target, || {
            if target {
                enabled.insert(keyboard.id.clone());
            } else {
                enabled.remove(&keyboard.id);
            }
            state.save(&enabled)
        })?;
        Ok(target)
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

/// udev adds each input interface separately. Only replay the arriving node,
/// since a sibling may not have a /dev entry yet. Never toggle on hotplug.
pub(crate) fn replay(event: &str) -> io::Result<()> {
    require_root()?;
    let dir = Path::new(store::ROOT);
    if !dir.try_exists()? {
        return Ok(());
    }
    let state = store::Locked::acquire(dir)?;
    let enabled = state.read()?;
    if !enabled.is_empty() {
        let devices = discovery::discover()?;
        if let Some(node) = replay_node(&devices, &enabled, event)? {
            evdev::change(std::slice::from_ref(node), true, || Ok(()))?;
        }
    }
    Ok(())
}

fn replay_node<'a>(
    devices: &'a [Physical],
    enabled: &store::Enabled,
    event: &str,
) -> io::Result<Option<&'a discovery::Node>> {
    for keyboard in devices {
        if !enabled.contains(&keyboard.id) {
            continue;
        }
        if let Some(node) = keyboard.nodes.iter().find(|n| n.event == event) {
            model::select(devices, &keyboard.id, |d| &d.id)?;
            return Ok(Some(node));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use discovery::{Node, Scan};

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
        let enabled = store::Enabled::from([id.into()]);
        let rows = describe(&[keyboard(id, "event4294967295")], &enabled);
        assert!(rows[0].configured);
        let Mapping::Unknown(reason) = &rows[0].mapping else {
            panic!("missing device appeared live")
        };
        assert!(reason.contains("/dev/input/event4294967295"));
    }

    #[test]
    fn replay_follows_identity_across_reenumeration() {
        let enabled = store::Enabled::from(["usb:a".into()]);
        let mut devices = vec![keyboard("usb:a", "event8"), keyboard("usb:b", "event2")];
        devices[0]
            .nodes
            .push(keyboard("usb:a", "event9").nodes.remove(0));
        for event in ["event8", "event9"] {
            assert_eq!(
                replay_node(&devices, &enabled, event)
                    .unwrap()
                    .unwrap()
                    .event,
                event
            );
        }
        assert!(replay_node(&devices, &enabled, "event2").unwrap().is_none());
        devices[0].nodes[0].event = "event10".into();
        assert!(replay_node(&devices, &enabled, "event8").unwrap().is_none());
        assert!(
            replay_node(&devices, &enabled, "event10")
                .unwrap()
                .is_some()
        );
        devices.push(keyboard("usb:a", "event12"));
        assert!(replay_node(&devices, &enabled, "event12").is_err());
    }
}
