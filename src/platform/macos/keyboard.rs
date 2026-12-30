//! Selection, attachment IDs and live-state checks independent of IOKit handles.
use super::super::{fingerprint, usable_serial};
use super::keymap::KeyMap;
use crate::model::Mapping;
use std::io;

pub(super) const MODIFIERS: &str = "HIDKeyboardModifierMappingPairs";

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

pub(super) fn live_map(modifiers: Option<KeyMap>, user_map: Option<KeyMap>) -> io::Result<KeyMap> {
    // A null modifier property cannot prove that the live table is empty.
    // This applies to verification after clearing the last pair as well.
    let modifiers =
        modifiers.ok_or_else(|| io::Error::other(format!("cannot read {MODIFIERS}")))?;
    // UserKeyMapping is optional (TN2450) and applied after the modifier table.
    if user_map.is_some_and(|map| map.mapping() != Mapping::Normal) {
        return Err(io::Error::other(
            "conflicting UserKeyMapping for Caps Lock or Left Ctrl",
        ));
    }
    Ok(modifiers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_map_requires_modifiers_but_user_mapping_is_optional() {
        let empty = KeyMap::default();
        for user in [None, Some(empty.clone())] {
            let err = live_map(None, user.clone()).unwrap_err();
            assert!(err.to_string().contains(MODIFIERS));
            let map = live_map(Some(empty.clone()), user).unwrap();
            assert_eq!(map.mapping(), Mapping::Normal);
        }
        let swapped = empty.changed(true).unwrap();
        assert_eq!(live_map(Some(swapped.clone()), None).unwrap(), swapped);
        for conflict in [swapped, KeyMap::custom()] {
            assert!(live_map(Some(empty.clone()), Some(conflict)).is_err());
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
