use super::*;
use crate::model::Backend;
use crate::platform::system_wide::{SystemSetting, SystemWide};
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy)]
enum Failure {
    Write,
    Verify,
    Commit,
}

#[derive(Default)]
struct Store {
    saved: RefCell<Option<Vec<u8>>>,
    writes: Cell<usize>,
    fail: Option<Failure>,
}

struct Staged<'a> {
    store: &'a Store,
    value: Option<Vec<u8>>,
}

impl Edit for Staged<'_> {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.value.clone())
    }

    fn replace(&mut self, value: Option<&[u8]>) -> io::Result<()> {
        self.store.writes.set(self.store.writes.get() + 1);
        match self.store.fail {
            Some(Failure::Write) => return Err(io::ErrorKind::PermissionDenied.into()),
            Some(Failure::Verify) => self.value = Some(vec![0]),
            _ => self.value = value.map(<[u8]>::to_vec),
        }
        Ok(())
    }

    fn commit(self) -> io::Result<()> {
        if matches!(self.store.fail, Some(Failure::Commit)) {
            return Err(io::Error::other("transaction conflict"));
        }
        self.store.saved.replace(self.value);
        Ok(())
    }
}

impl SystemSetting for Store {
    fn read(&self) -> io::Result<State> {
        describe(self.saved.borrow().as_deref())
    }

    fn update(&self, resolve: impl FnOnce(Mapping) -> io::Result<bool>) -> io::Result<ApplyResult> {
        let value = self.saved.borrow().clone();
        update(Staged { store: self, value }, resolve)
    }
}

#[test]
fn switch_uses_the_saved_map_without_claiming_live_state() {
    let backend = SystemWide(Store::default());
    let check = |enabled| {
        let devices = backend.keyboards().unwrap();
        let [device] = devices.as_slice() else {
            panic!("expected one system map")
        };
        assert_eq!(device.id, "system");
        assert_eq!(device.configured, Some(enabled));
        assert_eq!(device.access, WriteAccess::OnRestart);
        assert!(matches!(device.mapping, Mapping::Unknown(_)));
        assert!(!device.restart_required);
    };
    check(false);
    for (action, expected, value) in [
        (Action::Set(true), ApplyResult::RestartRequired(true), true),
        (Action::Set(true), ApplyResult::AlreadySaved(true), true),
        (Action::Switch, ApplyResult::RestartRequired(false), false),
        (Action::Switch, ApplyResult::RestartRequired(true), true),
        (
            Action::Set(false),
            ApplyResult::RestartRequired(false),
            false,
        ),
        (Action::Set(false), ApplyResult::AlreadySaved(false), false),
    ] {
        assert_eq!(backend.update(Target::Only, action).unwrap(), expected);
        check(value);
    }
    assert!(backend.0.saved.borrow().is_none());
    assert_eq!(backend.0.writes.get(), 4);
}

#[test]
fn failed_edits_leave_the_original_map_intact() {
    let original = scancode::changed(None, true).unwrap();
    for fail in [Failure::Write, Failure::Verify, Failure::Commit] {
        let backend = SystemWide(Store {
            saved: RefCell::new(original.clone()),
            fail: Some(fail),
            ..Store::default()
        });
        assert!(backend.update(Target::All, Action::Switch).is_err());
        assert_eq!(backend.0.writes.get(), 1);
        assert_eq!(*backend.0.saved.borrow(), original);
    }
}

#[test]
fn custom_and_malformed_maps_never_reach_replace() {
    let backend = SystemWide(Store::default());
    let mut custom = scancode::changed(None, true).unwrap().unwrap();
    custom[12] = 0; // Left Ctrl disabled.
    backend.0.saved.replace(Some(custom));
    let state = backend.0.read().unwrap();
    assert_eq!(state.configured, None);
    assert!(matches!(state.access, WriteAccess::ReadOnly(_)));
    let reject = || {
        for action in [Action::Set(true), Action::Set(false), Action::Switch] {
            assert!(backend.update(Target::Only, action).is_err());
        }
        assert_eq!(backend.0.writes.get(), 0);
    };
    reject();
    backend.0.saved.replace(Some(vec![0]));
    assert!(backend.keyboards().is_err());
    reject();
}

#[test]
fn elevation_accepts_only_fixed_actions_on_the_system_map() {
    let parse =
        |args: &[&str]| helper_action(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(parse(&[]).unwrap(), None);
    assert_eq!(parse(&["on"]).unwrap(), None);
    assert_eq!(update_action(Operation::List(None)), None);
    for (arg, action) in [
        ("on", Action::Set(true)),
        ("off", Action::Set(false)),
        ("switch", Action::Switch),
    ] {
        assert_eq!(parse(&["__windows-update", arg]).unwrap(), Some(action));
        for target in [Target::Only, Target::All, Target::Id("system")] {
            assert_eq!(
                update_action(Operation::Update(action, target)),
                Some(action)
            );
        }
        assert_eq!(
            update_action(Operation::Update(action, Target::Id("other"))),
            None
        );
    }
    for args in [
        &["__windows-update"][..],
        &["__windows-update", "list"],
        &["__windows-update", "on", "--all"],
    ] {
        assert_eq!(parse(args).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
}

#[test]
fn private_exit_codes_distinguish_changes_from_concurrent_noops() {
    for on in [false, true] {
        for result in [
            ApplyResult::RestartRequired(on),
            ApplyResult::AlreadySaved(on),
        ] {
            assert_eq!(helper_result(helper_code(result) as u32).unwrap(), result);
        }
    }
    for code in [0, 1, 101, u32::MAX] {
        assert!(helper_result(code).is_err());
    }
}
