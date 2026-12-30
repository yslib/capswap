//! Round-trip the complete native array, including unrecognized dictionary fields.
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
            let src = usage(SRC)?;
            let dst = usage(DST)?;
            if pairs.iter().any(|p: &Pair| p.src == src) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "duplicate HID source key",
                ));
            }
            pairs.push(Pair { src, dst, raw });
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
