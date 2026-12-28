use super::*;
use crate::model::{ApplyResult, Dispatch, Verification};
use std::collections::VecDeque;

fn device(id: &str, mapping: Mapping) -> Keyboard {
    Keyboard {
        id: id.into(),
        name: "Identical keyboards".into(),
        configured: true,
        restart_required: false,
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
    fn update(&self, _: &str, _: Action) -> io::Result<ApplyResult> {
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
    fn delegate(&mut self, op: Operation<'_>, mode: Mode) -> io::Result<Dispatch> {
        assert_eq!(mode, Mode::Background);
        let Operation::Update(Action::Set(enabled), id) = op else {
            panic!("expected an explicit desired state");
        };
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
    let mut presenter = Presenter::new(Application::new(
        Local,
        Helper {
            snapshots: VecDeque::from([
                Verification::Waiting,
                Verification::Live(both.clone()),
                Verification::Live(both),
                Verification::Live(vec![device("b", Mapping::Swapped)]),
            ]),
            ..Helper::default()
        },
    ));
    presenter.step(Event::Open);
    assert!(presenter.panel.offer_verification);
    assert_eq!(presenter.panel.rows[0].checked, None);
    presenter.step(Event::Verify);
    assert!(presenter.panel.rows.is_empty());
    presenter.step(Event::Refresh);
    assert_eq!(presenter.panel.rows[1].checked, Some(false));
    presenter.step(Event::Toggle("b".into()));
    assert_eq!(presenter.panel.notice, "cancelled");
    assert_eq!(presenter.panel.rows[1].checked, Some(false));
    presenter.step(Event::Refresh);
    assert_eq!(presenter.panel.rows.len(), 1);
    assert_eq!(presenter.panel.rows[0].id, "b");
    assert_eq!(presenter.panel.rows[0].checked, Some(true));
    // A delayed event from the removed keyboard must not target its replacement.
    presenter.respond(Event::Toggle("a".into())).unwrap();
    assert_eq!(
        presenter.app.authorization_mut().changes,
        [("b".to_owned(), true)]
    );
}

#[test]
fn unreadable_interface_cannot_toggle_and_recovers_on_live_read() {
    let reason = "/dev/input/event7 · EVIOCGKEYCODE 0x70039 · Invalid argument";
    let mut presenter = Presenter::new(Application::new(
        Local,
        Helper {
            requested: true,
            snapshots: VecDeque::from([
                Verification::Live(vec![device("a", Mapping::Unknown(reason.into()))]),
                Verification::Live(vec![device("a", Mapping::Normal)]),
            ]),
            ..Helper::default()
        },
    ));
    presenter.step(Event::Open);
    let failed = &presenter.panel;
    assert_eq!(failed.rows[0].detail, reason);
    assert_eq!(failed.rows[0].checked, None);
    assert!(!failed.offer_verification);
    presenter.respond(Event::Toggle("a".into())).unwrap();
    assert!(presenter.app.authorization_mut().changes.is_empty());
    let recovered = presenter.refresh().unwrap();
    assert_eq!(recovered.rows[0].checked, Some(false));
    assert_eq!(recovered.rows[0].detail, "differs from saved");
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
        fn delegate(&mut self, op: Operation<'_>, mode: Mode) -> io::Result<Dispatch> {
            assert_eq!(mode, Mode::Background);
            assert_eq!(op, Operation::Update(Action::Set(true), "internal"));
            self.requests += 1;
            self.pending = true;
            Ok(Dispatch::Delegated)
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
    let mut presenter = Presenter::new(Application::new(Local, Delayed::default()));
    assert!(presenter.step(Event::Open));
    assert_eq!(presenter.panel.rows[0].checked, Some(false));
    assert!(presenter.step(Event::Toggle("internal".into())));
    assert!(presenter.panel.rows.is_empty());
    // Ignore an extra click while no verified row is displayed.
    assert!(!presenter.step(Event::Toggle("internal".into())));
    assert_eq!(presenter.app.authorization_mut().requests, 1);
    presenter.app.authorization_mut().pending = false;
    assert!(presenter.step(Event::Refresh));
    assert_eq!(presenter.panel.rows[0].checked, Some(false));
    presenter.app.authorization_mut().swapped = true;
    assert!(presenter.step(Event::Refresh));
    assert_eq!(presenter.panel.rows[0].checked, Some(true));
    assert_eq!(presenter.panel.rows[1].checked, Some(false));
    assert!(!presenter.step(Event::Refresh));
}

#[test]
fn a_deferred_change_keeps_the_live_value_and_rejects_repeat_clicks() {
    let mut keyboard = device("system", Mapping::Normal);
    keyboard.restart_required = true;
    let helper = Helper {
        requested: true,
        snapshots: VecDeque::from([Verification::Live(vec![keyboard])]),
        ..Helper::default()
    };
    let mut presenter = Presenter::new(Application::new(Local, helper));
    presenter.step(Event::Open);
    let row = &presenter.panel.rows[0];
    assert_eq!(row.checked, Some(false));
    assert!(row.restart_required);
    assert!(row.detail.contains("Restart required to turn on"));
    presenter.respond(Event::Toggle("system".into())).unwrap();
    assert!(presenter.app.authorization_mut().changes.is_empty());
}
