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

struct ScriptedView(usize);
impl View for ScriptedView {
    fn render(&mut self, _: &Panel) {}
    fn wait(&mut self, panel: &Panel) -> Event {
        self.0 += 1;
        match self.0 {
            1 => {
                assert_eq!(panel.rows[0].checked, None);
                assert!(panel.offer_verification);
                Event::Verify
            }
            2 => {
                assert!(panel.rows.is_empty());
                Event::Refresh
            }
            3 => {
                assert_eq!(panel.rows.len(), 2);
                assert_eq!(panel.rows[1].checked, Some(false));
                Event::Toggle(1)
            }
            4 => {
                assert_eq!(panel.notice, "cancelled");
                assert_eq!(panel.rows[1].checked, Some(false));
                Event::Refresh
            }
            5 => {
                assert_eq!(panel.rows.len(), 1);
                assert_eq!(panel.rows[0].id, "b");
                assert_eq!(panel.rows[0].checked, Some(true));
                Event::Quit
            }
            _ => unreachable!(),
        }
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
    presenter.show(&mut ScriptedView(0));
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
    presenter.respond(&failed, Event::Toggle(0)).unwrap();
    assert!(presenter.authorization.changes.is_empty());
    let recovered = presenter.refresh().unwrap();
    assert_eq!(recovered.rows[0].checked, Some(false));
    assert_eq!(recovered.rows[0].detail, "differs from saved");
}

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
