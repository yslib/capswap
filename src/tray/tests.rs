use super::*;
use crate::model::{ApplyResult, Dispatch, Verification};
use std::collections::VecDeque;

fn device(id: &str, mapping: Mapping) -> Keyboard {
    Keyboard {
        id: id.into(),
        instance: id.into(),
        name: "Identical keyboards".into(),
        configured: Some(true),
        access: WriteAccess::Writable,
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
    devices[2].configured = Some(false);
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
    fn update(&self, _: Target<'_>, _: Action) -> io::Result<ApplyResult> {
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
        let Operation::Update(Action::Set(enabled), Target::Id(id)) = op else {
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
            Verification::Local { can_verify: true }
        })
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
            assert_eq!(
                op,
                Operation::Update(Action::Set(true), Target::Id("internal"))
            );
            self.requests += 1;
            self.pending = true;
            Ok(Dispatch::Delegated)
        }
        fn pending(&mut self) -> io::Result<bool> {
            Ok(self.pending)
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
    assert!(row.read_only);
    assert!(row.detail.contains("Restart required to turn on"));
    presenter.respond(Event::Toggle("system".into())).unwrap();
    assert!(presenter.app.authorization_mut().changes.is_empty());
}

struct System(LinkingCapability);

impl Backend for System {
    fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
        unreachable!()
    }

    fn update(&self, _: Target<'_>, _: Action) -> io::Result<ApplyResult> {
        unreachable!()
    }

    fn link_capability(&self) -> LinkingCapability {
        self.0
    }
}

#[derive(Default)]
struct SessionHelper {
    live: Vec<Keyboard>,
    requests: Vec<(Option<String>, bool)>,
    pending: bool,
    denied: bool,
    fail_read: bool,
}

impl Authorization for SessionHelper {
    fn delegate(&mut self, op: Operation<'_>, mode: Mode) -> io::Result<Dispatch> {
        assert_eq!(mode, Mode::Background);
        assert!(!self.pending);
        self.requests.push(match op {
            Operation::Update(Action::Set(value), Target::Id(id)) => (Some(id.into()), value),
            Operation::Update(Action::Set(value), Target::All) => (None, value),
            _ => panic!("only explicit desired states may be sent by the tray"),
        });
        self.pending = true;
        Ok(Dispatch::Delegated)
    }

    fn pending(&mut self) -> io::Result<bool> {
        if std::mem::take(&mut self.denied) {
            self.pending = false;
            return Err(io::Error::other("cancelled"));
        }
        Ok(self.pending)
    }

    fn verification(&mut self) -> io::Result<Verification> {
        if std::mem::take(&mut self.fail_read) {
            return Err(io::Error::other("reader disconnected"));
        }
        Ok(Verification::Live(self.live.clone()))
    }
}

fn session(mode: LinkingCapability, live: Vec<Keyboard>) -> Presenter<System, SessionHelper> {
    let helper = SessionHelper {
        live,
        ..Default::default()
    };
    let mut p = Presenter::new(Application::new(System(mode), helper));
    p.step(Event::Open);
    p
}

#[test]
fn mixed_link_uses_one_batch_and_unlink_never_restores_old_values() {
    let mut p = session(
        LinkingCapability::Switchable,
        vec![device("a", Mapping::Normal), device("b", Mapping::Swapped)],
    );
    p.step(Event::Link);
    assert!(p.panel.choosing);
    p.step(Event::Cancel);
    assert!(p.panel.group.is_none());
    p.step(Event::Link);
    p.step(Event::Choose(true));
    assert!(p.panel.rows.is_empty());
    let helper = p.app.authorization_mut();
    assert_eq!(helper.requests, [(None, true)]);
    helper.pending = false;
    // A successful exit does not prove both live states yet.
    p.step(Event::Refresh);
    let group = p.panel.group.as_ref().unwrap();
    assert_eq!(group.checked, None);
    assert!(group.detail.contains("1/2"));
    assert_eq!(group.retry, Some(true));
    p.app.authorization_mut().live[0].mapping = Mapping::Swapped;
    p.step(Event::Refresh);
    assert_eq!(p.panel.group.as_ref().unwrap().checked, Some(true));
    p.step(Event::Unlink);
    assert!(p.panel.group.is_none());
    assert!(p.panel.rows.iter().all(|r| r.checked == Some(true)));
    assert_eq!(p.app.authorization_mut().requests, [(None, true)]);
}

#[test]
fn a_cancelled_link_does_not_affect_later_arrivals() {
    let mut p = session(
        LinkingCapability::Switchable,
        vec![device("a", Mapping::Normal), device("b", Mapping::Swapped)],
    );
    p.step(Event::Link);
    p.step(Event::Choose(false));
    p.app.authorization_mut().denied = true;
    p.step(Event::Refresh);
    assert_eq!(p.panel.notice, "cancelled");
    p.app
        .authorization_mut()
        .live
        .push(device("c", Mapping::Swapped));
    p.step(Event::Refresh);
    assert!(p.panel.group.is_none());
    assert_eq!(p.app.authorization_mut().requests, [(None, false)]);
}

#[test]
fn uniform_link_tracks_attachments_without_repeating_writes_or_fighting_external_edits() {
    let mut p = session(
        LinkingCapability::Switchable,
        vec![device("a", Mapping::Swapped)],
    );
    p.step(Event::Link);
    assert_eq!(p.panel.group.as_ref().unwrap().checked, Some(true));
    let helper = p.app.authorization_mut();
    assert!(helper.requests.is_empty());
    helper.live[0].mapping = Mapping::Normal;
    p.step(Event::Refresh);
    assert_eq!(p.panel.group.as_ref().unwrap().checked, Some(false));
    assert!(p.app.authorization_mut().requests.is_empty());
    // The ID is unchanged but the physical device reconnected between polls.
    p.app.authorization_mut().live[0].instance = "new".into();
    p.step(Event::Refresh);
    p.app.authorization_mut().denied = true;
    p.step(Event::Refresh);
    p.step(Event::Refresh);
    p.step(Event::Open);
    assert_eq!(
        p.app.authorization_mut().requests,
        [(Some("a".into()), true)]
    );
    assert!(p.panel.group.is_some());
    p.step(Event::Unlink);
    p.app
        .authorization_mut()
        .live
        .push(device("b", Mapping::Normal));
    p.step(Event::Refresh);
    assert_eq!(p.app.authorization_mut().requests.len(), 1);
}

#[test]
fn a_disconnected_keyboard_follows_the_new_target_only_while_linked() {
    for unlink in [false, true] {
        let mut p = session(
            LinkingCapability::Switchable,
            vec![
                device("internal", Mapping::Swapped),
                device("hhkb", Mapping::Swapped),
            ],
        );
        p.step(Event::Link);
        assert!(p.app.authorization_mut().requests.is_empty());
        let mut hhkb = p.app.authorization_mut().live.pop().unwrap();
        p.step(Event::Refresh);
        p.step(Event::ToggleAll);
        let helper = p.app.authorization_mut();
        assert_eq!(helper.requests, [(None, false)]);
        helper.live[0].mapping = Mapping::Normal;
        helper.live[0].configured = Some(false);
        helper.pending = false;
        p.step(Event::Refresh);
        assert_eq!(p.link.target, Some(false));

        if unlink {
            p.step(Event::Unlink);
        }
        // The OS applies the HHKB's own saved swap when it reconnects.
        hhkb.instance = "reconnected".into();
        p.app.authorization_mut().live.push(hhkb);
        p.step(Event::Refresh);
        let requests = &p.app.authorization_mut().requests;
        if unlink {
            assert_eq!(*requests, [(None, false)]);
            assert_eq!(p.panel.rows[1].checked, Some(true));
        } else {
            assert_eq!(*requests, [(None, false), (Some("hhkb".into()), false)]);
        }
    }
}

#[test]
fn empty_link_waits_for_verified_arrivals_and_supports_unlink_while_unverified() {
    let mut p = session(LinkingCapability::Switchable, vec![]);
    p.step(Event::Link);
    p.step(Event::Choose(false));
    assert_eq!(p.panel.group.as_ref().unwrap().checked, None);
    let helper = p.app.authorization_mut();
    helper
        .live
        .push(device("a", Mapping::Unknown("unreadable".into())));
    p.step(Event::Refresh);
    assert_eq!(p.panel.group.as_ref().unwrap().checked, None);
    p.step(Event::Unlink);
    assert!(!p.panel.can_link);
    p.step(Event::Link);
    assert!(p.panel.group.is_none() && !p.panel.choosing);
    assert!(p.app.authorization_mut().requests.is_empty());
}

#[test]
fn arrivals_during_a_change_wait_for_verification_and_run_one_at_a_time() {
    let mut p = session(
        LinkingCapability::Switchable,
        vec![device("a", Mapping::Normal)],
    );
    p.step(Event::Link);
    p.step(Event::ToggleAll);
    p.app.authorization_mut().live.extend([
        device("b", Mapping::Unknown("not ready".into())),
        device("c", Mapping::Normal),
        device("d", Mapping::Swapped),
    ]);
    p.step(Event::Refresh);
    assert_eq!(p.app.authorization_mut().requests, [(None, true)]);
    p.app.authorization_mut().pending = false;
    p.step(Event::Refresh);
    assert_eq!(p.app.authorization_mut().requests.len(), 2);
    p.app.authorization_mut().live[1].mapping = Mapping::Normal;
    p.step(Event::Refresh);
    assert_eq!(p.app.authorization_mut().requests.len(), 2);
    p.app.authorization_mut().pending = false;
    p.step(Event::Refresh);
    p.app.authorization_mut().pending = false;
    p.step(Event::Refresh);
    // Stale live results for already targeted devices only offer manual retry.
    assert_eq!(
        p.app.authorization_mut().requests,
        [
            (None, true),
            (Some("c".into()), true),
            (Some("b".into()), true)
        ]
    );
    assert_eq!(p.panel.group.as_ref().unwrap().retry, Some(true));
}

#[test]
fn fixed_link_has_one_control_and_never_exposes_a_mode_choice() {
    let mut p = session(
        LinkingCapability::LinkedOnly,
        vec![device("system", Mapping::Normal)],
    );
    assert!(!p.panel.switchable);
    p.step(Event::Unlink);
    p.step(Event::Toggle("system".into()));
    assert_eq!(p.panel.group.as_ref().unwrap().checked, Some(false));
    p.step(Event::ToggleAll);
    assert_eq!(p.app.authorization_mut().requests, [(None, true)]);
}

#[test]
fn system_setting_shows_readback_before_and_after_restart_without_a_helper() {
    use crate::platform::Direct;
    use crate::platform::system_wide::{State, SystemSetting, SystemWide};
    use std::cell::{Cell, RefCell};

    struct Deferred {
        state: RefCell<State>,
        writes: Cell<u32>,
    }

    impl SystemSetting for &Deferred {
        fn read(&self) -> io::Result<State> {
            Ok(self.state.borrow().clone())
        }

        fn update(
            &self,
            resolve: impl FnOnce(Mapping) -> io::Result<bool>,
        ) -> io::Result<ApplyResult> {
            let mut state = self.state.borrow_mut();
            let target = resolve(state.mapping.clone())?;
            self.writes.set(self.writes.get() + 1);
            state.configured = Some(target);
            state.restart_required = true;
            Ok(ApplyResult::RestartRequired(target))
        }
    }

    let setting = Deferred {
        state: RefCell::new(State {
            configured: Some(true),
            mapping: Mapping::Unknown("Cannot read live setting".into()),
            access: WriteAccess::Writable,
            restart_required: false,
        }),
        writes: Cell::new(0),
    };
    let mut p = Presenter::new(Application::new(SystemWide(&setting), Direct));
    p.step(Event::Open);
    let group = p.panel.group.as_ref().unwrap();
    assert_eq!(group.checked, None);
    assert_eq!(group.detail, "Cannot read live setting");
    assert!(!group.expanded && !group.show_details_button);
    assert!(!p.panel.offer_verification && !p.panel.switchable);
    p.step(Event::Verify);
    p.step(Event::ToggleAll);
    assert_eq!(setting.writes.get(), 0);
    assert!(p.panel.notice.is_empty());

    setting.state.borrow_mut().mapping = Mapping::Normal;
    setting.state.borrow_mut().access = WriteAccess::ReadOnly("managed setting".into());
    p.step(Event::Refresh);
    let group = p.panel.group.as_ref().unwrap();
    assert_eq!(group.checked, Some(false));
    assert!(group.read_only && group.detail.contains("managed setting"));
    p.step(Event::ToggleAll);
    assert_eq!(setting.writes.get(), 0);

    setting.state.borrow_mut().access = WriteAccess::Writable;
    p.step(Event::Refresh);
    let group = p.panel.group.as_ref().unwrap();
    assert_eq!(group.detail, "differs from saved");
    assert!(!group.read_only);
    p.step(Event::ToggleAll);
    let group = p.panel.group.as_ref().unwrap();
    assert_eq!(group.checked, Some(false));
    assert!(group.read_only);
    assert_eq!(group.detail, "Restart required to turn on");
    p.step(Event::ToggleAll);
    p.step(Event::Open);
    assert_eq!(setting.writes.get(), 1);

    setting.state.borrow_mut().mapping = Mapping::Swapped;
    setting.state.borrow_mut().restart_required = false;
    p.step(Event::Refresh);
    let group = p.panel.group.as_ref().unwrap();
    assert_eq!(group.checked, Some(true));
    assert!(!group.read_only);
    assert_eq!(setting.writes.get(), 1);
}

#[test]
fn snapshot_access_controls_toggles_linking_retries_and_arrivals_independently_of_saved() {
    let mut unavailable = device("external", Mapping::Normal);
    unavailable.access = WriteAccess::ReadOnly("shared preference".into());
    let mut p = session(
        LinkingCapability::Switchable,
        vec![device("internal", Mapping::Normal), unavailable.clone()],
    );
    assert!(p.panel.rows[1].detail.contains("shared preference"));
    assert_eq!(p.panel.rows[1].checked, Some(false));
    assert!(!p.panel.rows[1].editable());
    assert!(!p.panel.can_link);
    p.step(Event::Toggle("external".into()));
    p.step(Event::Link);
    assert!(p.panel.group.is_none());
    assert!(p.app.authorization_mut().requests.is_empty());

    p.app.authorization_mut().live.pop();
    p.step(Event::Refresh);
    p.step(Event::Link);
    assert_eq!(p.link.target, Some(false));
    p.app.authorization_mut().live.push(unavailable);
    p.step(Event::Refresh);
    p.step(Event::ToggleAll);
    assert!(p.app.authorization_mut().requests.is_empty());
    let helper = p.app.authorization_mut();
    helper.live[1].mapping = Mapping::Swapped;
    p.step(Event::Refresh);
    p.step(Event::Retry);
    assert!(p.app.authorization_mut().requests.is_empty());
    // Another backend may support live writes without any saved preference.
    let helper = p.app.authorization_mut();
    helper.live[1].configured = None;
    helper.live[1].access = WriteAccess::Writable;
    p.step(Event::Refresh);
    assert_eq!(
        p.app.authorization_mut().requests,
        [(Some("external".into()), false)]
    );
}

#[test]
fn direct_batch_survives_a_failed_first_readback_without_reversing_a_new_keyboard() {
    use crate::platform::Direct;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Native {
        live: RefCell<Vec<Keyboard>>,
        fail_read: Cell<bool>,
        writes: Cell<usize>,
    }
    impl Backend for &Native {
        fn link_capability(&self) -> LinkingCapability {
            LinkingCapability::Switchable
        }
        fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
            if self.fail_read.take() {
                return Err(io::Error::other("cannot list services"));
            }
            Ok(self.live.borrow().clone())
        }
        fn update(&self, target: Target<'_>, action: Action) -> io::Result<ApplyResult> {
            assert_eq!((target, action), (Target::All, Action::Set(true)));
            self.writes.set(self.writes.get() + 1);
            self.live.borrow_mut()[0].mapping = Mapping::Swapped;
            self.fail_read.set(true);
            Ok(ApplyResult::Applied(true))
        }
    }

    let backend = Native::default();
    backend.live.borrow_mut().push(device("a", Mapping::Normal));
    let mut p = Presenter::new(Application::new(&backend, Direct));
    p.step(Event::Open);
    p.step(Event::Link);
    assert_eq!(p.link.target, Some(false));
    p.step(Event::ToggleAll);
    assert_eq!(p.panel.notice, "cannot list services");
    assert!(p.panel.rows.is_empty());
    assert_eq!(p.link.target, Some(true));
    backend
        .live
        .borrow_mut()
        .push(device("new", Mapping::Swapped));
    p.step(Event::Refresh);
    assert_eq!(p.panel.group.unwrap().checked, Some(true));
    assert_eq!(backend.writes.get(), 1);
}

#[test]
fn helper_completion_and_snapshot_failure_are_independent() {
    for denied in [false, true] {
        let mut p = session(
            LinkingCapability::Switchable,
            vec![device("a", Mapping::Normal)],
        );
        p.step(Event::Link);
        p.step(Event::ToggleAll);
        let helper = p.app.authorization_mut();
        helper.pending = false;
        helper.denied = denied;
        helper.fail_read = !denied;
        p.step(Event::Refresh);
        assert_eq!(
            p.panel.notice,
            if denied {
                "cancelled"
            } else {
                "reader disconnected"
            }
        );
        assert_eq!(p.link.target, Some(!denied));
        p.app
            .authorization_mut()
            .live
            .push(device("new", Mapping::Normal));
        p.step(Event::Refresh);
        let requests = &p.app.authorization_mut().requests;
        if denied {
            assert_eq!(*requests, [(None, true)]);
        } else {
            assert_eq!(*requests, [(None, true), (Some("new".into()), true)]);
        }
    }
}

#[test]
fn delayed_restore_on_reconnect_gets_one_attempt_even_after_denial() {
    let mut p = session(
        LinkingCapability::Switchable,
        vec![device("internal", Mapping::Normal)],
    );
    p.step(Event::Link);
    let mut hhkb = device("hhkb", Mapping::Normal);
    hhkb.configured = Some(true);
    p.app.authorization_mut().live.push(hhkb);
    p.step(Event::Refresh);
    p.step(Event::Open);
    assert!(p.app.authorization_mut().requests.is_empty());
    p.app.authorization_mut().live[1].mapping = Mapping::Swapped;
    p.step(Event::Refresh);
    p.app.authorization_mut().denied = true;
    p.step(Event::Refresh);
    p.step(Event::Refresh);
    assert_eq!(
        p.app.authorization_mut().requests,
        [(Some("hhkb".into()), false)]
    );
    assert_eq!(p.panel.group.unwrap().retry, Some(false));
}

#[test]
fn restore_window_expires_and_never_reopens_for_an_existing_attachment() {
    let now = Instant::now();
    for target in [true, false] {
        let mut link = Session::default();
        link.start(target, &[]);
        let mut keyboard = device(
            "a",
            if target {
                Mapping::Swapped
            } else {
                Mapping::Normal
            },
        );
        keyboard.configured = Some(!target);
        let mut devices = rows(&[keyboard]);
        assert_eq!(link.arrival(&devices, now), None);
        devices[0].checked = Some(!target);
        let later = now + Duration::from_secs(5);
        assert_eq!(link.arrival(&devices, later), None);
        // A new instance may still follow. Once SAVED agrees, subsequent
        // changes are external, even within the initial observation window.
        devices[0].instance = "second".into();
        devices[0].checked = Some(target);
        assert_eq!(link.arrival(&devices, later), None);
        devices[0].configured = Some(target);
        assert_eq!(link.arrival(&devices, later), None);
        devices[0].configured = Some(!target);
        devices[0].checked = Some(!target);
        assert_eq!(link.arrival(&devices, later), None);
        devices[0].instance = "third".into();
        devices[0].checked = Some(target);
        assert_eq!(link.arrival(&devices, later), None);
        devices[0].checked = Some(!target);
        assert_eq!(
            link.arrival(&devices, later + Duration::from_secs(1)),
            Some(("a", target))
        );
        assert_eq!(link.arrival(&devices, later + Duration::from_secs(2)), None);
    }
}

#[test]
fn saved_only_setting_offers_an_explicit_change_without_a_live_switch() {
    let mut setting = device("system", Mapping::Unknown("no live read".into()));
    setting.configured = Some(false);
    setting.access = WriteAccess::OnRestart;
    let mut p = session(LinkingCapability::LinkedOnly, vec![setting]);
    let group = p.panel.group.as_ref().unwrap();
    assert_eq!(group.checked, None);
    assert!(group.detail.contains("Saved off"));
    assert_eq!(p.panel.save_for_restart, Some(true));
    p.step(Event::ToggleAll);
    assert!(p.app.authorization_mut().requests.is_empty());
    p.step(Event::SaveForRestart);
    assert_eq!(p.panel.save_for_restart, None);
    p.step(Event::SaveForRestart);
    assert_eq!(p.app.authorization_mut().requests, [(None, true)]);
    p.app.authorization_mut().denied = true;
    p.step(Event::Refresh);
    assert_eq!(p.panel.notice, "cancelled");
    p.step(Event::Refresh);
    assert_eq!(p.panel.save_for_restart, Some(true));
    p.step(Event::SaveForRestart);
    let helper = p.app.authorization_mut();
    helper.pending = false;
    helper.live[0].configured = Some(true);
    p.step(Event::Refresh);
    assert_eq!(p.panel.save_for_restart, Some(false));
    assert_eq!(p.panel.group.as_ref().unwrap().checked, None);
    assert_eq!(p.link.target, None);
}

#[test]
fn unknown_live_state_alone_does_not_authorize_a_saved_change() {
    let mut setting = device("system", Mapping::Unknown("no live read".into()));
    for access in [
        WriteAccess::Writable,
        WriteAccess::ReadOnly("custom".into()),
        WriteAccess::OnRestart,
    ] {
        if access == WriteAccess::OnRestart {
            setting.configured = None;
        }
        setting.access = access;
        let mut p = session(LinkingCapability::LinkedOnly, vec![setting.clone()]);
        assert_eq!(p.panel.save_for_restart, None);
        p.step(Event::SaveForRestart);
        assert!(p.app.authorization_mut().requests.is_empty());
    }
}
