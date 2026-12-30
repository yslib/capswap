//! Round-trip the complete native array, including unrecognized dictionary fields.
use super::super::keyboard::{MODIFIERS, USER_MAP};
use super::{KeyMap, Pair};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, Type};
use std::io;

const SRC: &str = "HIDKeyboardModifierMappingSrc";
const DST: &str = "HIDKeyboardModifierMappingDst";

pub(super) fn dictionary(src: i64, dst: i64) -> CFRetained<CFType> {
    let raw = CFDictionary::<CFString, CFNumber>::from_slices(
        &[&CFString::from_str(SRC), &CFString::from_str(DST)],
        &[&CFNumber::new_i64(src), &CFNumber::new_i64(dst)],
    );
    CFType::retain(&raw)
}

fn malformed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid HID key mapping")
}

impl KeyMap {
    pub fn parse(value: &CFType) -> io::Result<Self> {
        Self::parse_pairs(value, SRC, DST)
    }

    // IOHIDKeyboardFilter::serialize exposes the current tables as Src/Dst
    // pairs. A service can have multiple filters. Never take an arbitrary one.
    pub fn filter_maps(value: &CFType) -> io::Result<(Self, Self)> {
        let mut maps = None;
        let mut visit = |record: &CFType| -> io::Result<()> {
            let Some(dict) = record.downcast_ref::<CFDictionary>() else {
                return Ok(());
            };
            // SAFETY: Filter records are Core Foundation property lists.
            let dict = unsafe { dict.cast_unchecked::<CFType, CFType>() };
            let get = |key| dict.get(&CFString::from_str(key));
            if !get("Class").is_some_and(|name| {
                name.downcast_ref::<CFString>()
                    .is_some_and(|s| s.to_string() == "IOHIDKeyboardFilter")
            }) {
                return Ok(());
            }
            if maps.is_some() {
                return Err(io::Error::other("multiple keyboard filters"));
            }
            let table = |key| {
                let array =
                    get(key).ok_or_else(|| io::Error::other(format!("missing filter {key}")))?;
                Self::parse_pairs(&array, "Src", "Dst")
            };
            maps = Some((table(MODIFIERS)?, table(USER_MAP)?));
            Ok(())
        };
        if let Some(array) = value.downcast_ref::<CFArray>() {
            // SAFETY: Entries in the property list are CF objects.
            let array = unsafe { array.cast_unchecked::<CFType>() };
            for record in array.iter() {
                visit(&record)?;
            }
        } else {
            visit(value)?;
        }
        maps.ok_or_else(|| io::Error::other("no keyboard filter for this service"))
    }

    fn parse_pairs(value: &CFType, src_key: &str, dst_key: &str) -> io::Result<Self> {
        let array = value.downcast_ref::<CFArray>().ok_or_else(malformed)?;
        // SAFETY: IOKit property lists contain CF objects. Check the actual types below.
        let array = unsafe { array.cast_unchecked::<CFType>() };
        let mut pairs = Vec::new();
        for raw in array.iter() {
            let dict = raw.downcast_ref::<CFDictionary>().ok_or_else(malformed)?;
            // SAFETY: As above, keys and values in a property list are CF objects.
            let dict = unsafe { dict.cast_unchecked::<CFType, CFType>() };
            let usage = |key| {
                let value = dict.get(&CFString::from_str(key)).ok_or_else(malformed)?;
                let number = value.downcast_ref::<CFNumber>().ok_or_else(malformed)?;
                if number.is_float_type() {
                    return Err(malformed());
                }
                number.as_i64().ok_or_else(malformed)
            };
            let src = usage(src_key)?;
            let dst = usage(dst_key)?;
            if pairs.iter().any(|p: &Pair| p.src == src) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "duplicate HID source key",
                ));
            }
            pairs.push(if src_key == SRC {
                Pair { src, dst, raw }
            } else {
                // The filter's Src/Dst dictionaries are not valid write payloads.
                Pair::new(src, dst)
            });
        }
        Ok(Self(pairs))
    }

    pub fn property(&self) -> CFRetained<CFArray<CFType>> {
        let entries: Vec<_> = self.0.iter().map(|pair| &*pair.raw).collect();
        CFArray::from_objects(&entries)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CAPS, LEFT_CTRL};
    use super::*;
    use crate::model::Mapping;

    #[test]
    fn swap_round_trips_native_dictionaries_and_preserves_other_assignments() {
        let right_ctrl = 0x7_0000_00e4;
        let extra = CFDictionary::<CFString, CFNumber>::from_slices(
            &[
                &CFString::from_str(SRC),
                &CFString::from_str(DST),
                &CFString::from_str("Extra"),
            ],
            &[
                &CFNumber::new_i64(right_ctrl),
                &CFNumber::new_i64(0x7_0000_00e3),
                &CFNumber::new_i32(1),
            ],
        );
        let property = CFArray::<CFType>::from_objects(&[&extra]);
        let off = KeyMap::parse(&property).unwrap();
        assert_eq!(off.mapping(), Mapping::Normal);
        let on = off.changed(true).unwrap();
        let readback = KeyMap::parse(&on.property()).unwrap();
        assert_eq!(readback.mapping(), Mapping::Swapped);
        assert_eq!(
            readback
                .0
                .iter()
                .map(|p| (p.src, p.dst))
                .collect::<Vec<_>>(),
            [
                (right_ctrl, 0x7_0000_00e3),
                (0x7_0000_0039, 0x7_0000_00e0),
                (0x7_0000_00e0, 0x7_0000_0039)
            ]
        );
        assert_eq!(readback.changed(true).unwrap(), on);
        assert_eq!(readback.changed(false).unwrap().property(), property);
    }

    #[test]
    fn keyboard_filter_is_selected_by_class_and_rebuilds_native_pair_keys() {
        let pair = |src, dst| {
            CFDictionary::<CFString, CFNumber>::from_slices(
                &[&CFString::from_str("Src"), &CFString::from_str("Dst")],
                &[&CFNumber::new_i64(src), &CFNumber::new_i64(dst)],
            )
        };
        let swap =
            CFArray::<CFType>::from_objects(&[&pair(LEFT_CTRL, CAPS), &pair(CAPS, LEFT_CTRL)]);
        let empty = CFArray::<CFType>::empty();
        let record = |name, modifiers: &CFType, user: &CFType| {
            CFDictionary::<CFString, CFType>::from_slices(
                &[
                    &CFString::from_str("Class"),
                    &CFString::from_str(MODIFIERS),
                    &CFString::from_str(USER_MAP),
                ],
                &[&CFString::from_str(name), modifiers, user],
            )
        };
        let other = record("OtherFilter", &empty, &empty);
        let keyboard = record("IOHIDKeyboardFilter", &swap, &empty);
        let filters = CFArray::<CFType>::from_objects(&[&other, &keyboard]);
        let (map, user) = KeyMap::filter_maps(&filters).unwrap();
        assert!(user.is_empty());
        let map = map.into_modifier_map().unwrap();
        assert_eq!(map, KeyMap::default().changed(true).unwrap());
        assert_eq!(KeyMap::parse(&map.property()).unwrap(), map);
        let (off, user) =
            KeyMap::filter_maps(&record("IOHIDKeyboardFilter", &empty, &swap)).unwrap();
        assert!(off.is_empty());
        assert_eq!(user.mapping(), Mapping::Swapped);

        assert!(KeyMap::filter_maps(&other).is_err());
        let duplicate = CFArray::<CFType>::from_objects(&[&keyboard, &keyboard]);
        assert!(KeyMap::filter_maps(&duplicate).is_err());
        let bad = record("IOHIDKeyboardFilter", &CFNumber::new_i32(0), &empty);
        assert!(KeyMap::filter_maps(&bad).is_err());
        let missing = CFDictionary::<CFString, CFType>::from_slices(
            &[&CFString::from_str("Class"), &CFString::from_str(MODIFIERS)],
            &[&CFString::from_str("IOHIDKeyboardFilter"), &empty],
        );
        assert!(KeyMap::filter_maps(&missing).is_err());
    }

    #[test]
    fn malformed_and_duplicate_entries_are_not_empty_maps() {
        let bad = CFNumber::new_i32(1);
        assert!(KeyMap::parse(&bad).is_err());
        assert!(KeyMap::parse(&CFArray::<CFNumber>::from_objects(&[&bad])).is_err());
        let missing =
            CFDictionary::<CFString, CFNumber>::from_slices(&[&CFString::from_str(SRC)], &[&bad]);
        assert!(KeyMap::parse(&CFArray::<CFType>::from_objects(&[&missing])).is_err());
        let duplicate = KeyMap(vec![Pair::new(CAPS, CAPS), Pair::new(CAPS, LEFT_CTRL)]);
        assert!(KeyMap::parse(&duplicate.property()).is_err());
        assert_eq!(
            KeyMap::parse(&CFArray::<CFType>::empty()).unwrap(),
            KeyMap::default()
        );
    }
}
