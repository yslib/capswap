//! Exercise the native transaction without changing real keyboards or system preferences.
use super::*;
use std::cell::{Cell, RefCell};

struct Fake {
    key: Option<String>,
    live: RefCell<Option<KeyMap>>,
    saved: RefCell<Option<KeyMap>>,
    syncs: Cell<usize>,
    fail_sync: Cell<Option<usize>>,
    writes: RefCell<Vec<Layer>>,
    unreadable: Cell<Option<Layer>>,
    reject: Cell<Option<Layer>>,
    ignore: Cell<Option<Layer>>,
}

impl Fake {
    fn map(&self, layer: Layer) -> &RefCell<Option<KeyMap>> {
        match layer {
            Layer::Live => &self.live,
            Layer::Saved => &self.saved,
        }
    }
}

impl Service for Fake {
    fn preference_key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    fn sync_preferences(&self) -> io::Result<()> {
        self.syncs.set(self.syncs.get() + 1);
        if self.fail_sync.get() == Some(self.syncs.get()) {
            return Err(io::Error::other("preferences sync failed"));
        }
        Ok(())
    }

    fn read(&self, layer: Layer) -> io::Result<Option<KeyMap>> {
        if self.unreadable.get() == Some(layer) || layer == Layer::Saved && self.key.is_none() {
            return Err(io::Error::other("unavailable"));
        }
        Ok(self.map(layer).borrow().clone())
    }

    fn write(&self, layer: Layer, map: Option<&KeyMap>) -> io::Result<()> {
        self.writes.borrow_mut().push(layer);
        if self.reject.get() == Some(layer) {
            return Err(io::Error::other("write denied"));
        }
        if self.ignore.get() != Some(layer) {
            self.map(layer).replace(map.cloned());
        }
        Ok(())
    }
}

fn fake(id: &str, key: &str) -> Device<Fake> {
    Device {
        id: id.into(),
        name: "Test keyboard".into(),
        instance: id.into(),
        service: Fake {
            key: Some(key.into()),
            live: RefCell::new(Some(KeyMap::default())),
            saved: RefCell::new(None),
            syncs: Cell::new(0),
            fail_sync: Cell::new(None),
            writes: RefCell::default(),
            unreadable: Cell::new(None),
            reject: Cell::new(None),
            ignore: Cell::new(None),
        },
    }
}

fn devices() -> [Device<Fake>; 2] {
    [fake("builtin:1:2", "1-2-0"), fake("hid:3:4:5", "3-4-0")]
}

fn swapped() -> KeyMap {
    KeyMap::default().changed(true).unwrap()
}

#[test]
fn toggle_uses_live_mapping_and_repairs_only_the_layer_that_differs() {
    let pair = devices();
    let internal = Target::Id("internal");
    let first = &pair[0].service;
    first.saved.replace(Some(swapped()));
    let rows = describe(&pair);
    assert_eq!(rows[0].configured, Some(true));
    assert_eq!(rows[0].mapping, Mapping::Normal);
    assert!(first.writes.borrow().is_empty());
    for target in [Target::Only, Target::Id("missing")] {
        assert!(update(&pair, target, Action::Switch).is_err());
    }
    assert_eq!(
        update(&pair, internal, Action::Switch).unwrap(),
        ApplyResult::Applied(true)
    );
    assert_eq!(*first.writes.borrow(), [Layer::Live]);
    assert!(update(&pair, Target::All, Action::Switch).is_err());
    assert!(pair[1].service.writes.borrow().is_empty());
    first.live.replace(Some(KeyMap::default()));
    update(&pair, internal, Action::Set(false)).unwrap();
    assert_eq!(*first.writes.borrow(), [Layer::Live, Layer::Saved]);
    assert!(first.saved.borrow().is_none());
}

#[test]
fn different_ports_sharing_a_system_preference_are_not_independent() {
    let pair = [fake("hid:1:2:3", "1-2-0"), fake("hid:1:2:4", "1-2-0")];
    pair[1].service.live.replace(Some(swapped()));
    let rows = describe(&pair);
    assert_eq!(rows[0].mapping, Mapping::Normal);
    assert_eq!(rows[1].mapping, Mapping::Swapped);
    for row in rows {
        assert!(!row.ambiguous);
        assert_eq!(row.configured, Some(false));
        assert_eq!(row.access, WriteAccess::ReadOnly(SHARED_KEY.into()));
    }
    for target in [Target::Id(&pair[0].id), Target::All] {
        let e = update(&pair, target, Action::Set(true)).unwrap_err();
        assert!(e.to_string().contains(SHARED_KEY));
    }
    assert!(pair.iter().all(|d| d.service.writes.borrow().is_empty()));
    assert_eq!(describe(&pair[..1])[0].access, WriteAccess::Writable);
}

#[test]
fn duplicate_ids_remain_ambiguous_even_with_distinct_preferences() {
    let pair = [fake("hid:1:2:3", "1-2-0"), fake("hid:1:2:3", "1-2-1")];
    assert!(describe(&pair).iter().all(|k| k.ambiguous));
    for target in [Target::Id(&pair[0].id), Target::All] {
        assert!(update(&pair, target, Action::Set(true)).is_err());
    }
    assert!(pair.iter().all(|d| d.service.writes.borrow().is_empty()));
}

#[test]
fn no_fallback_when_the_system_cannot_identify_a_preference() {
    let mut pair = devices();
    pair[1].service.key = None;
    let rows = describe(&pair);
    assert_eq!(rows[0].configured, Some(false));
    assert_eq!(rows[0].access, WriteAccess::Writable);
    assert_eq!(rows[1].configured, None);
    assert_eq!(rows[1].access, WriteAccess::ReadOnly(MISSING_KEY.into()));
    assert!(update(&pair, Target::All, Action::Set(true)).is_err());
    assert!(pair.iter().all(|d| d.service.writes.borrow().is_empty()));
    assert_eq!(describe(&pair[1..])[0], rows[1]);
    assert_eq!(pair[1].service.syncs.get(), 0);
}

#[test]
fn inventory_synchronizes_once_and_never_reports_stale_preferences() {
    let pair = devices();
    let first = &pair[0].service;
    let second = &pair[1].service;
    first.saved.replace(Some(swapped()));
    second.live.replace(Some(swapped()));
    let rows = describe(&pair);
    assert_eq!(rows[0].configured, Some(true));
    assert_eq!(rows[1].configured, Some(false));
    assert_eq!(first.syncs.get() + second.syncs.get(), 1);

    first.fail_sync.set(Some(2));
    let rows = describe(&pair);
    assert_eq!(first.syncs.get() + second.syncs.get(), 2);
    assert_eq!(rows[0].mapping, Mapping::Normal);
    assert_eq!(rows[1].mapping, Mapping::Swapped);
    for row in rows {
        assert_eq!(row.configured, None);
        assert_eq!(
            row.access,
            WriteAccess::ReadOnly("preferences sync failed".into())
        );
    }
    assert_eq!(describe(&pair)[0].access, WriteAccess::Writable);
}

#[test]
fn writes_refresh_preferences_and_roll_back_if_sync_fails() {
    // Fail at transaction preflight, just before writing, or at final readback.
    for step in 1..=3 {
        let pair = devices();
        let first = &pair[0].service;
        assert_eq!(describe(&pair)[0].access, WriteAccess::Writable);
        first.fail_sync.set(Some(first.syncs.get() + step));
        let err = update(&pair, Target::All, Action::Set(true)).unwrap_err();
        assert!(err.to_string().contains("preferences sync failed"));
        for d in &pair {
            assert_eq!(d.read(Layer::Live).unwrap(), Some(KeyMap::default()));
            assert_eq!(d.read(Layer::Saved).unwrap(), None);
            if step == 1 {
                assert!(d.service.writes.borrow().is_empty());
            }
        }
    }
}

#[test]
fn a_missing_live_map_cannot_be_inferred_from_saved_or_pass_clear_verification() {
    let pair = devices();
    let second = &pair[1].service;
    second.live.replace(None);
    second.saved.replace(Some(swapped()));
    let rows = describe(&pair);
    assert_eq!(rows[1].configured, Some(true));
    assert!(matches!(rows[1].mapping, Mapping::Unknown(_)));
    for action in [Action::Switch, Action::Set(true), Action::Set(false)] {
        assert!(update(&pair, Target::All, action).is_err());
    }
    assert!(pair.iter().all(|d| d.service.writes.borrow().is_empty()));

    second.live.replace(Some(swapped()));
    let mut clear = Change::prepare(&pair[1], Layer::Live).unwrap();
    clear.resolve(false).unwrap();
    assert_eq!(clear.after, Some(KeyMap::default()));
    second.live.replace(None);
    assert!(clear.check(&clear.after).is_err());
    assert!(clear.rollback().is_err());
    assert!(second.writes.borrow().is_empty());
}

#[test]
fn preflight_protects_both_layers_before_the_first_write() {
    for layer in [Layer::Live, Layer::Saved] {
        let pair = devices();
        pair[1].service.unreadable.set(Some(layer));
        if layer == Layer::Saved {
            let rows = describe(&pair);
            assert_eq!(rows[0].access, WriteAccess::Writable);
            assert_eq!(rows[1].mapping, Mapping::Normal);
            assert_eq!(rows[1].configured, None);
            assert!(
                matches!(&rows[1].access, WriteAccess::ReadOnly(e) if e.contains("unavailable"))
            );
        }
        assert!(update(&pair, Target::All, Action::Set(true)).is_err());
        pair[1].service.unreadable.set(None);
        pair[1].service.map(layer).replace(Some(KeyMap::custom()));
        if layer == Layer::Saved {
            let rows = describe(&pair);
            assert_eq!(rows[1].mapping, Mapping::Normal);
            assert_eq!(rows[1].configured, None);
            assert!(matches!(&rows[1].access, WriteAccess::ReadOnly(e) if e.contains("custom")));
        }
        for action in [Action::Switch, Action::Set(true), Action::Set(false)] {
            assert!(update(&pair, Target::All, action).is_err());
        }
        assert!(pair.iter().all(|d| d.service.writes.borrow().is_empty()));
    }
}

#[test]
fn failed_native_write_or_readback_rolls_back_both_layers() {
    for layer in [Layer::Live, Layer::Saved] {
        for reject in [true, false] {
            let pair = devices();
            let second = &pair[1].service;
            if reject {
                second.reject.set(Some(layer));
            } else {
                second.ignore.set(Some(layer));
            }
            let err = update(&pair, Target::All, Action::Set(true)).unwrap_err();
            assert!(err.to_string().contains(if reject {
                "write denied"
            } else {
                "verification"
            }));
            for device in pair {
                assert_eq!(device.read(Layer::Live).unwrap(), Some(KeyMap::default()));
                assert_eq!(device.read(Layer::Saved).unwrap(), None);
            }
        }
    }
}

#[test]
fn turning_off_an_already_normal_map_preserves_absent_and_empty_preferences() {
    for saved in [None, Some(KeyMap::default())] {
        let device = fake("hid:1:2:3", "1-2-0");
        device.service.saved.replace(saved.clone());
        update(
            std::slice::from_ref(&device),
            Target::Only,
            Action::Set(false),
        )
        .unwrap();
        assert!(device.service.writes.borrow().is_empty());
        assert_eq!(device.read(Layer::Saved).unwrap(), saved);
        assert_eq!(device.read(Layer::Live).unwrap(), Some(KeyMap::default()));
    }
}

#[test]
fn rollback_preserves_concurrent_edits_and_original_empty_arrays() {
    let device = fake("hid:1:2:3", "1-2-0");
    device.service.saved.replace(Some(KeyMap::default()));
    let mut change = Change::prepare(&device, Layer::Saved).unwrap();
    change.resolve(true).unwrap();
    device.service.saved.replace(change.after.clone());
    device.service.fail_sync.set(Some(1));
    assert!(change.rollback().is_err());
    assert!(device.service.writes.borrow().is_empty());
    change.rollback().unwrap();
    assert_eq!(device.read(Layer::Saved).unwrap(), Some(KeyMap::default()));
    device.service.saved.replace(Some(KeyMap::custom()));
    assert!(change.rollback().is_err());
    assert_eq!(device.read(Layer::Saved).unwrap(), Some(KeyMap::custom()));
}

#[test]
fn native_maps_keep_their_own_unrelated_assignments() {
    let pair = devices();
    let live = KeyMap::unrelated(0x7_0000_00e4);
    let saved = KeyMap::unrelated(0x7_0000_00e3);
    pair[0].service.live.replace(Some(live.clone()));
    pair[0].service.saved.replace(Some(saved.clone()));
    for enabled in [true, false] {
        assert_eq!(
            update(&pair, Target::All, Action::Switch).unwrap(),
            ApplyResult::Applied(enabled)
        );
        assert_eq!(
            pair[0].read(Layer::Live).unwrap(),
            Some(live.changed(enabled).unwrap())
        );
        assert_eq!(
            pair[0].read(Layer::Saved).unwrap(),
            Some(saved.changed(enabled).unwrap())
        );
        for row in describe(&pair) {
            assert_eq!(row.mapping.swapped(), Some(enabled));
            assert_eq!(row.configured, Some(enabled));
        }
    }
    assert_eq!(pair[1].read(Layer::Saved).unwrap(), None);
}
