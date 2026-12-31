//! Windows Scancode Map (REG_BINARY). Each little-endian DWORD stores
//! the destination WORD first, followed by the physical source WORD.
use crate::model::Mapping;
use std::collections::BTreeSet;
use std::io;

const CAPS: u16 = 0x003a;
const LEFT_CTRL: u16 = 0x001d;
const HEADER: usize = 12;

fn source([_, _, lo, hi]: [u8; 4]) -> u16 {
    u16::from_le_bytes([lo, hi])
}

fn valid_code(code: u16) -> bool {
    code & 0xff != 0 && matches!(code >> 8, 0 | 0xe0 | 0xe1)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Windows Scancode Map")
}

fn parse(value: Option<&[u8]>) -> io::Result<(Mapping, &[[u8; 4]])> {
    let Some(bytes) = value else {
        return Ok((Mapping::Normal, &[]));
    };
    let (words, tail) = bytes.as_chunks::<4>();
    let [version, flags, count, entries @ .., end] = words else {
        return Err(invalid());
    };
    // The count includes the terminator. Compare with the actual length
    // before trusting any registry-supplied count for iteration or allocation.
    if !tail.is_empty()
        || *version != [0; 4]
        || *flags != [0; 4]
        || *end != [0; 4]
        || u32::from_le_bytes(*count) as usize != entries.len() + 1
    {
        return Err(invalid());
    }

    let (mut caps, mut ctrl) = (CAPS, LEFT_CTRL);
    let mut seen = BTreeSet::new();
    for &entry in entries {
        let src = source(entry);
        let dst = u16::from_le_bytes([entry[0], entry[1]]);
        // A zero destination disables a key. Every source must identify a key.
        if !valid_code(src) || (dst != 0 && !valid_code(dst)) || !seen.insert(src) {
            return Err(invalid());
        }
        match src {
            CAPS => caps = dst,
            LEFT_CTRL => ctrl = dst,
            _ => {}
        }
    }
    let mapping = match (caps, ctrl) {
        (CAPS, LEFT_CTRL) => Mapping::Normal,
        (LEFT_CTRL, CAPS) => Mapping::Swapped,
        _ => Mapping::Custom,
    };
    Ok((mapping, entries))
}

pub(super) fn mapping(value: Option<&[u8]>) -> io::Result<Mapping> {
    parse(value).map(|(mapping, _)| mapping)
}

pub(super) fn changed(value: Option<&[u8]>, enabled: bool) -> io::Result<Option<Vec<u8>>> {
    let (mapping, entries) = parse(value)?;
    let current = mapping
        .swapped()
        .ok_or_else(|| io::Error::other("refusing to overwrite a custom Windows Scancode Map"))?;
    if current == enabled {
        return Ok(value.map(<[u8]>::to_vec));
    }

    let mut bytes = vec![0; HEADER];
    for &entry in entries {
        if !matches!(source(entry), CAPS | LEFT_CTRL) {
            bytes.extend_from_slice(&entry);
        }
    }
    if enabled {
        for (src, dst) in [(LEFT_CTRL, CAPS), (CAPS, LEFT_CTRL)] {
            bytes.extend_from_slice(&dst.to_le_bytes());
            bytes.extend_from_slice(&src.to_le_bytes());
        }
    }
    if bytes.len() == HEADER {
        return Ok(None);
    }
    bytes.extend_from_slice(&[0; 4]);
    let count = ((bytes.len() - HEADER) / 4) as u32;
    bytes[8..HEADER].copy_from_slice(&count.to_le_bytes());
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
