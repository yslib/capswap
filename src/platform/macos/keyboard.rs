//! Selection, attachment IDs and live-state checks independent of IOKit handles.
use super::super::{fingerprint, usable_serial};
use super::keymap::KeyMap;
use crate::model::Mapping;
use std::io;

pub(super) const MODIFIERS: &str = "HIDKeyboardModifierMappingPairs";
pub(super) const USER_MAP: &str = "UserKeyMapping";

pub(super) fn label(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// A consumer-control interface can also conform to the keyboard usage
// (e.g. HHKB-Hybrid). Only touch the primary keyboard service.
pub(super) fn primary_keyboard(page: Option<i64>, usage: Option<i64>) -> bool {
    (page, usage) == (Some(1), Some(6))
}

pub(super) fn identifier(
    built_in: bool,
    vendor: Option<i64>,
    product: Option<i64>,
    location: Option<i64>,
    serial: Option<&str>,
    registry: i64,
) -> String {
    let (Some(vendor), Some(product)) = (vendor.filter(|&v| v > 0), product) else {
        // A missing model makes the ID transient, but does not erase Built-In.
        let prefix = if built_in { "builtin:" } else { "" };
        return format!("{prefix}session:{registry:x}");
    };
    let model = format!("{vendor:04x}:{product:04x}");
    if built_in {
        return format!("builtin:{model}");
    }
    if let Some(location) = location.filter(|&n| n != 0) {
        return format!("hid:{model}:{location:08x}");
    }
    if let Some(serial) = serial.map(str::trim).filter(|s| usable_serial(s)) {
        return format!("hid:{model}:serial:{}", fingerprint(serial));
    }
    format!("session:{registry:x}")
}

pub(super) fn live_map(
    modifiers: Option<KeyMap>,
    user_map: Option<KeyMap>,
    filter: impl FnOnce() -> io::Result<(KeyMap, KeyMap)>,
) -> io::Result<KeyMap> {
    // The HID filter applies UserKeyMapping last. A conflict in either
    // observation vetoes the change, even if the other source is empty.
    let check = |map: &KeyMap| {
        if map.mapping() != Mapping::Normal {
            return Err(io::Error::other(format!(
                "conflicting {USER_MAP} for Caps Lock or Left Ctrl"
            )));
        }
        Ok(())
    };
    if let Some(user) = user_map {
        check(&user)?;
    }
    if let Some(map) = modifiers {
        return Ok(map);
    }

    // A null property alone says nothing about the active map. Require an
    // explicit table from this service's keyboard filter, including on clear.
    let (modifiers, user) =
        filter().map_err(|e| io::Error::new(e.kind(), format!("cannot read {MODIFIERS} ({e})")))?;
    check(&user)?;
    modifiers.into_modifier_map()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_arrays_take_priority_and_preserve_every_dictionary() {
        for map in [
            KeyMap::default(),
            KeyMap::default().changed(true).unwrap(),
            KeyMap::unrelated(0x7_0000_00e4),
        ] {
            for user in [None, Some(KeyMap::default())] {
                let live = live_map(Some(map.clone()), user, || panic!("unnecessary fallback"));
                assert_eq!(live.unwrap(), map);
            }
        }
    }

    #[test]
    fn missing_property_needs_a_positive_filter_read_even_for_off() {
        for map in [KeyMap::default(), KeyMap::default().changed(true).unwrap()] {
            let live = live_map(None, None, || Ok((map.clone(), KeyMap::default())));
            assert_eq!(live.unwrap(), map);
        }
        let error = live_map(None, None, || Err(io::Error::other("no filter"))).unwrap_err();
        assert!(error.to_string().contains(MODIFIERS));
        assert!(error.to_string().contains("no filter"));
        // Filter records omit the original dictionaries of unrelated remaps.
        let other = KeyMap::unrelated(0x7_0000_00e4);
        assert!(live_map(None, None, || Ok((other, KeyMap::default()))).is_err());
    }

    #[test]
    fn either_user_mapping_can_block_the_filter_fallback() {
        for conflict in [KeyMap::default().changed(true).unwrap(), KeyMap::custom()] {
            for map in [None, Some(KeyMap::default())] {
                let err = live_map(map, Some(conflict.clone()), || {
                    panic!("already in conflict")
                });
                assert!(err.unwrap_err().to_string().contains(USER_MAP));
            }
            let err = live_map(None, None, || Ok((KeyMap::default(), conflict)));
            assert!(err.unwrap_err().to_string().contains(USER_MAP));
        }
    }

    #[test]
    fn internal_alias_survives_missing_model_information() {
        for (vendor, product) in [
            (None, Some(1)),
            (Some(0), Some(1)),
            (Some(1), None),
            (None, None),
        ] {
            let id = |built_in| identifier(built_in, vendor, product, Some(1), None, 42);
            assert_eq!(id(true), "builtin:session:2a");
            assert!(super::super::matches(&id(true), "internal"));
            assert_eq!(id(false), "session:2a");
            assert!(!super::super::matches(&id(false), "internal"));
        }
    }

    #[test]
    fn composite_keyboard_excludes_the_media_service() {
        assert!(primary_keyboard(Some(1), Some(6)));
        assert!(!primary_keyboard(Some(12), Some(1)));
        assert!(!primary_keyboard(None, Some(6)));
    }

    #[test]
    fn physical_slots_survive_reconnection_but_unidentified_services_do_not() {
        let id = |port, reg| identifier(false, Some(1278), Some(33), Some(port), None, reg);
        assert_eq!(id(0x120000, 10), "hid:04fe:0021:00120000");
        assert_eq!(id(1, 10), id(1, 11));
        assert_ne!(id(1, 10), id(2, 10));
        assert_ne!(id(0, 10), id(0, 11));
        let serial = |n| identifier(false, Some(1), Some(2), None, Some(n), 10);
        assert_ne!(serial("first"), serial("second"));
        assert!(!serial("first").contains("first"));
        assert_eq!(serial(" "), "session:a");
        assert_eq!(serial("00:00:00"), "session:a");
        assert_eq!(serial("Unknown"), "session:a");
        assert_eq!(label("ABC\t Keyboard\n\u{1b}"), "ABC Keyboard");
    }
}
