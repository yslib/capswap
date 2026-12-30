//! The service property is replaced as a whole, including other remappers' keys.
#[cfg(target_os = "macos")]
mod property;

use crate::model::Mapping;
use std::io;

// Apple TN2450: usage page in the high 32 bits, usage in the low 32.
const CAPS: i64 = 0x7_0000_0039;
const LEFT_CTRL: i64 = 0x7_0000_00e0;

#[derive(Clone, Debug, PartialEq)]
struct Pair {
    src: i64,
    dst: i64,
    // Keep the original dictionary, including any additional properties.
    #[cfg(target_os = "macos")]
    raw: objc2_core_foundation::CFRetained<objc2_core_foundation::CFType>,
}

impl Pair {
    fn new(src: i64, dst: i64) -> Self {
        Self {
            src,
            dst,
            #[cfg(target_os = "macos")]
            raw: property::dictionary(src, dst),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct KeyMap(Vec<Pair>);

impl KeyMap {
    #[cfg(test)]
    pub fn custom() -> Self {
        Self(vec![Pair::new(CAPS, 0)])
    }

    #[cfg(test)]
    pub fn unrelated(src: i64) -> Self {
        Self(vec![Pair::new(src, 0x7_0000_00e2)])
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// A filter snapshot has source and destination usages only. Never use
    /// it to reconstruct another remapper's original property dictionaries.
    pub fn into_modifier_map(mut self) -> io::Result<Self> {
        if self.0.iter().any(|p| !matches!(p.src, CAPS | LEFT_CTRL)) {
            return Err(io::Error::other(
                "unrelated modifiers require the original HID table",
            ));
        }
        self.0.sort_by_key(|p| p.src);
        Ok(self)
    }

    pub fn mapping(&self) -> Mapping {
        let dest = |key| self.0.iter().find(|p| p.src == key).map_or(key, |p| p.dst);
        match (dest(CAPS), dest(LEFT_CTRL)) {
            (CAPS, LEFT_CTRL) => Mapping::Normal,
            (LEFT_CTRL, CAPS) => Mapping::Swapped,
            _ => Mapping::Custom,
        }
    }

    pub fn changed(&self, enabled: bool) -> io::Result<Self> {
        let current = self
            .mapping()
            .swapped()
            .ok_or_else(|| io::Error::other("refusing to overwrite a custom key mapping"))?;
        let mut next = self.clone();
        if current != enabled {
            next.0.retain(|p| !matches!(p.src, CAPS | LEFT_CTRL));
            if enabled {
                next.0
                    .extend([Pair::new(CAPS, LEFT_CTRL), Pair::new(LEFT_CTRL, CAPS)]);
            }
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_and_custom_maps_are_never_overwritten() {
        for pair in [
            Pair::new(CAPS, LEFT_CTRL),
            Pair::new(LEFT_CTRL, CAPS),
            Pair::new(CAPS, 0),
        ] {
            let map = KeyMap(vec![pair]);
            assert_eq!(map.mapping(), Mapping::Custom);
            assert!(map.changed(false).is_err());
            assert!(map.changed(true).is_err());
        }
    }
}
