//! Linux implementation. Resolve device IDs again in the privileged process.
mod access;
mod discovery;
mod evdev;
mod prompt;
mod store;
mod tray;
mod watch;

use super::{Entry, Platform};
use crate::app::Application;
use crate::model::{self, Action, ApplyResult, Backend, Keyboard, Mapping};
use discovery::Keyboard as Physical;
use prompt::Prompt;
use std::io;
use std::path::Path;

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
Run 'sudo capswap status' to verify an unknown live mapping.
After installing the package, run 'sudo capswap access grant \"$USER\"'
to enable passwordless CLI and tray access.";

    fn application() -> Application<System, Prompt> {
        Application::new(System, Prompt::default())
    }

    fn entry(args: &[String]) -> io::Result<Entry<'_>> {
        match args {
            [cmd, event] if cmd == "__apply" => replay(event)?,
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

fn describe(devices: &[Physical], enabled: &store::Enabled) -> Vec<Keyboard> {
    devices
        .iter()
        .map(|device| Keyboard {
            id: device.id.clone(),
            name: device.name.clone(),
            configured: enabled.contains(&device.id),
            restart_required: false,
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

    fn matches(&self, id: &str, selector: &str) -> bool {
        id == selector || (selector == "internal" && id.starts_with("i8042:"))
    }

    fn update(&self, id: &str, action: Action) -> io::Result<ApplyResult> {
        require_root()?;
        let state = store::Locked::acquire(Path::new(store::ROOT))?;
        let devices = discovery::discover()?;
        let keyboard = model::select(
            devices
                .iter()
                .filter(|k| id.is_empty() || self.matches(&k.id, id)),
        )?;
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
        Ok(ApplyResult::Applied(target))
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
fn replay(event: &str) -> io::Result<()> {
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
            model::select(devices.iter().filter(|d| d.id == keyboard.id))?;
            return Ok(Some(node));
        }
    }
    Ok(None)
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
                assert!(!device.configured);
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
