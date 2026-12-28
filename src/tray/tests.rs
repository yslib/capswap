use super::*;
use crate::model::Action;
use std::collections::VecDeque;

fn device(id: &str, mapping: Mapping) -> Keyboard {
    Keyboard {
        id: id.into(),
        name: "Identical keyboards".into(),
        configured: true,
        mapping,
        ambiguous: false,
    }
}

#[test]
fn only_known_live_states_render_switches() {
    let mut devices = [
        device("a", Mapping::Unknown("Permission denied".into())),
        device("b", Mapping::Normal),
        device("c", Mapping::Swapped),
        device("d", Mapping::Mixed),
        device("e", Mapping::Custom),
        device("f", Mapping::Normal),
    ];
    devices[2].configured = false;
    devices[5].ambiguous = true;
    let items = rows(&devices);
    let ticks: Vec<_> = items.iter().map(|r| r.checked).collect();
    assert_eq!(ticks, [None, Some(false), Some(true), None, None, None]);
    assert!(items[0].detail.contains("Permission denied"));
    assert_ne!(items[1].detail, items[2].detail);
    assert!(items[1].detail.contains("differs from saved"));
}

struct Local;
impl Backend for Local {
    fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
        Ok(vec![device(
            "a",
            Mapping::Unknown("Permission denied".into()),
        )])
    }
    fn update(&self, _: &str, _: Action) -> io::Result<bool> {
        panic!("a view cannot write to the kernel")
    }
}

#[derive(Default)]
struct Helper {
    requested: bool,
    changes: Vec<(String, bool)>,
    snapshots: VecDeque<Verification>,
}

impl Authorization for Helper {
    fn start(&mut self, id: &str, enabled: bool) -> io::Result<()> {
        self.changes.push((id.to_owned(), enabled));
        Err(io::Error::other("cancelled"))
    }
    fn verify(&mut self) -> io::Result<()> {
        self.requested = true;
        Ok(())
    }
    fn verification(&mut self) -> io::Result<Verification> {
        Ok(if self.requested {
            self.snapshots.pop_front().unwrap()
        } else {
            Verification::Local
        })
    }
    fn pending(&mut self) -> io::Result<bool> {
        Ok(false)
    }
}

#[test]
fn verify_then_cancel_write_then_hotplug_and_external_change() {
    let both = vec![device("a", Mapping::Swapped), device("b", Mapping::Normal)];
    let mut presenter = Presenter {
        system: Local,
        authorization: Helper {
            snapshots: VecDeque::from([
                Verification::Waiting,
                Verification::Live(both.clone()),
                Verification::Live(both),
                Verification::Live(vec![device("b", Mapping::Swapped)]),
            ]),
            ..Helper::default()
        },
    };
    let mut state = Session::default();
    presenter.step(&mut state, Event::Open);
    assert!(state.panel.offer_verification);
    assert_eq!(state.panel.rows[0].checked, None);
    presenter.step(&mut state, Event::Verify);
    assert!(state.panel.rows.is_empty());
    presenter.step(&mut state, Event::Refresh);
    assert_eq!(state.panel.rows[1].checked, Some(false));
    presenter.step(&mut state, Event::Toggle("b".into()));
    assert_eq!(state.panel.notice, "cancelled");
    assert_eq!(state.panel.rows[1].checked, Some(false));
    presenter.step(&mut state, Event::Refresh);
    assert_eq!(state.panel.rows.len(), 1);
    assert_eq!(state.panel.rows[0].id, "b");
    assert_eq!(state.panel.rows[0].checked, Some(true));
    // A delayed event from the removed keyboard must not target its replacement.
    presenter
        .respond(&state.panel, Event::Toggle("a".into()))
        .unwrap();
    assert_eq!(presenter.authorization.changes, [("b".to_owned(), true)]);
}

#[test]
fn unreadable_interface_cannot_toggle_and_recovers_on_live_read() {
    let reason = "/dev/input/event7 · EVIOCGKEYCODE 0x70039 · Invalid argument";
    let mut presenter = Presenter {
        system: Local,
        authorization: Helper {
            requested: true,
            snapshots: VecDeque::from([
                Verification::Live(vec![device("a", Mapping::Unknown(reason.into()))]),
                Verification::Live(vec![device("a", Mapping::Normal)]),
            ]),
            ..Helper::default()
        },
    };
    let failed = presenter.refresh().unwrap();
    assert_eq!(failed.rows[0].detail, reason);
    assert_eq!(failed.rows[0].checked, None);
    assert!(!failed.offer_verification);
    presenter
        .respond(&failed, Event::Toggle("a".into()))
        .unwrap();
    assert!(presenter.authorization.changes.is_empty());
    let recovered = presenter.refresh().unwrap();
    assert_eq!(recovered.rows[0].checked, Some(false));
    assert_eq!(recovered.rows[0].detail, "differs from saved");
}

#[cfg(target_os = "linux")]
#[test]
fn live_thinkpad_and_hhkb_snapshot_overrides_local_permission_errors() {
    // Use an anonymized USB route. Exercise both the original installed
    // helper and the newer wire format that can carry driver diagnostics.
    for suffix in ["", "|"] {
        let rows = format!(
            "i8042:serio0 off false false AT Translated Set 2 keyboard{suffix}\t\
             usb:04fe:0021:port:0000000000000000:3:2 off false false PFU Limited HHKB-Hybrid{suffix}"
        );
        let mut presenter = Presenter {
            system: Local,
            authorization: crate::platform::Prompt::with_live_snapshot(&rows),
        };
        presenter.respond(&Panel::default(), Event::Open).unwrap();
        let panel = presenter.refresh().unwrap();
        assert!(!panel.offer_verification);
        assert_eq!(panel.rows.len(), 2);
        assert_ne!(panel.rows[0].id, panel.rows[1].id);
        assert_eq!(panel.rows[0].label, "AT Translated Set 2 keyboard");
        assert_eq!(panel.rows[1].label, "PFU Limited HHKB-Hybrid");
        for row in panel.rows {
            assert_eq!(row.checked, Some(false));
            assert!(row.detail.is_empty());
        }
    }
}

#[test]
fn toggle_waits_for_readback_and_does_not_reuse_a_disappearing_row() {
    #[derive(Default)]
    struct Delayed {
        pending: bool,
        swapped: bool,
        requests: usize,
    }
    impl Authorization for Delayed {
        fn start(&mut self, id: &str, target: bool) -> io::Result<()> {
            assert_eq!((id, target), ("internal", true));
            self.requests += 1;
            self.pending = true;
            Ok(())
        }
        fn pending(&mut self) -> io::Result<bool> {
            Ok(self.pending)
        }
        fn verify(&mut self) -> io::Result<()> {
            unreachable!()
        }
        fn verification(&mut self) -> io::Result<Verification> {
            let live = if self.swapped {
                Mapping::Swapped
            } else {
                Mapping::Normal
            };
            Ok(Verification::Live(vec![
                device("internal", live),
                device("external", Mapping::Normal),
            ]))
        }
    }
    let mut presenter = Presenter {
        system: Local,
        authorization: Delayed::default(),
    };
    let mut state = Session::default();
    assert!(presenter.step(&mut state, Event::Open));
    assert_eq!(state.panel.rows[0].checked, Some(false));
    assert!(presenter.step(&mut state, Event::Toggle("internal".into())));
    assert!(state.panel.rows.is_empty());
    // Ignore an extra click while no verified row is displayed.
    assert!(!presenter.step(&mut state, Event::Toggle("internal".into())));
    assert_eq!(presenter.authorization.requests, 1);
    presenter.authorization.pending = false;
    assert!(presenter.step(&mut state, Event::Refresh));
    assert_eq!(state.panel.rows[0].checked, Some(false));
    presenter.authorization.swapped = true;
    assert!(presenter.step(&mut state, Event::Refresh));
    assert_eq!(state.panel.rows[0].checked, Some(true));
    assert_eq!(state.panel.rows[1].checked, Some(false));
    assert!(!presenter.step(&mut state, Event::Refresh));
}
