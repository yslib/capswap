use super::scancode::{Edit, mapping};
use super::*;
use crate::model::{Backend, Target};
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
        scancode::update(Staged { store: self, value }, resolve)
    }
}

// Run the binary fixtures through the same transaction as a real change.
fn changed(value: Option<&[u8]>, enabled: bool) -> io::Result<Option<Vec<u8>>> {
    let backend = SystemWide(Store::default());
    backend.0.saved.replace(value.map(<[u8]>::to_vec));
    backend.update(Target::Only, Action::Set(enabled))?;
    Ok(backend.0.saved.into_inner())
}

// Microsoft Learn, Scan code mapper for keyboards, examples 1 and 2.
const SWAP: [u8; 24] = [
    0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0x3a, 0, 0x1d, 0, 0x1d, 0, 0x3a, 0, 0, 0, 0, 0,
];
const OTHER: [u8; 24] = [
    0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0x1d, 0xe0, 0x20, 0xe0, 0x38, 0xe0, 0, 0, 0, 0,
];

#[test]
fn native_swap_round_trip_and_noops() {
    assert_eq!(mapping(None).unwrap(), Mapping::Normal);
    assert_eq!(changed(None, false).unwrap(), None);
    assert_eq!(changed(None, true).unwrap().unwrap(), SWAP);
    assert_eq!(mapping(Some(&SWAP)).unwrap(), Mapping::Swapped);
    assert_eq!(changed(Some(&SWAP), false).unwrap(), None);
    let mut reversed = SWAP;
    reversed[12..20].rotate_left(4);
    assert_eq!(changed(Some(&reversed), true).unwrap().unwrap(), reversed);
    let mut empty = [0; 16];
    empty[8] = 1;
    assert_eq!(changed(Some(&empty), false).unwrap().unwrap(), empty);
    assert_eq!(changed(Some(&empty), true).unwrap().unwrap(), SWAP);
}

#[test]
fn extended_and_disabled_keys_survive_even_between_swap_entries() {
    assert_eq!(mapping(Some(&OTHER)).unwrap(), Mapping::Normal);
    let mut both = changed(Some(&OTHER), true).unwrap().unwrap();
    assert_eq!(both[8], 5);
    assert_eq!(both[12..20], OTHER[12..20]);
    both[12..24].rotate_right(4);
    assert_eq!(mapping(Some(&both)).unwrap(), Mapping::Swapped);
    assert_eq!(changed(Some(&both), false).unwrap().unwrap(), OTHER);
}

#[test]
fn only_physical_sources_are_owned() {
    let mut bytes = OTHER;
    bytes[12..20].copy_from_slice(&[0x3a, 0, 0x1d, 0xe0, 0x1d, 0, 0x1d, 0xe1]);
    assert_eq!(mapping(Some(&bytes)).unwrap(), Mapping::Normal);
    let both = changed(Some(&bytes), true).unwrap().unwrap();
    assert_eq!(mapping(Some(&both)).unwrap(), Mapping::Swapped);
    assert_eq!(changed(Some(&both), false).unwrap().unwrap(), bytes);
}

#[test]
fn partial_disabled_and_custom_mappings_block_both_directions() {
    for entry in [
        [0x3a, 0, 0x1d, 0],
        [0x1d, 0, 0x3a, 0],
        [0, 0, 0x3a, 0],
        [0x1d, 0xe0, 0x1d, 0],
    ] {
        let mut bytes = OTHER;
        bytes[12..16].copy_from_slice(&entry);
        assert_eq!(mapping(Some(&bytes)).unwrap(), Mapping::Custom);
        for enabled in [true, false] {
            assert!(changed(Some(&bytes), enabled).is_err());
        }
    }
}

#[test]
fn malformed_values_never_turn_into_empty_maps() {
    let reject = |bytes: &[u8]| {
        assert_eq!(
            mapping(Some(bytes)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        for enabled in [true, false] {
            assert!(changed(Some(bytes), enabled).is_err());
        }
    };
    for len in 0..SWAP.len() {
        reject(&SWAP[..len]);
    }
    let mut trailing = SWAP.to_vec();
    trailing.push(0);
    reject(&trailing);
    for offset in [0, 4, 8, 20] {
        let mut bytes = SWAP;
        bytes[offset..offset + 4].fill(0xff);
        reject(&bytes);
    }
    for entry in [
        [0; 4],
        [0x3a, 0, 0, 0],
        [0x3a, 0, 0, 0xe0],
        [0x3a, 0, 0x1d, 0x12],
        [0x3a, 0, 0x38, 0xe0],
    ] {
        let mut bytes = OTHER;
        bytes[12..16].copy_from_slice(&entry);
        reject(&bytes);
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
    let original = Some(SWAP.to_vec());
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
    let mut custom = SWAP.to_vec();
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
fn elevation_accepts_only_a_single_update_verb() {
    let parse =
        |args: &[&str]| helper_action(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(parse(&[]).unwrap(), None);
    assert_eq!(parse(&["on"]).unwrap(), None);

    for (arg, action) in [
        ("on", Action::Set(true)),
        ("off", Action::Set(false)),
        ("switch", Action::Switch),
    ] {
        assert_eq!(parse(&["__windows-update", arg]).unwrap(), Some(action));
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
