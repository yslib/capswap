//! Windows Scancode Map (REG_BINARY). Each little-endian DWORD stores
//! the destination WORD first, followed by the physical source WORD.
use crate::model::{ApplyResult, Mapping};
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
    Ok((Mapping::from_pair([CAPS, LEFT_CTRL], [caps, ctrl]), entries))
}

/// Rebuild a validated map after the transaction has approved a change.
/// Preserve the raw bytes and order of all unrelated sources.
fn encode(entries: &[[u8; 4]], enabled: bool) -> Option<Vec<u8>> {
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
        return None;
    }
    bytes.extend_from_slice(&[0; 4]);
    let count = ((bytes.len() - HEADER) / 4) as u32;
    bytes[8..HEADER].copy_from_slice(&count.to_le_bytes());
    Some(bytes)
}

pub(super) fn mapping(value: Option<&[u8]>) -> io::Result<Mapping> {
    parse(value).map(|(mapping, _)| mapping)
}

// Dropping an uncommitted edit discards its writes.
pub(super) trait Edit {
    fn read(&self) -> io::Result<Option<Vec<u8>>>;
    fn replace(&mut self, value: Option<&[u8]>) -> io::Result<()>;
    fn commit(self) -> io::Result<()>;
}

pub(super) fn update(
    mut edit: impl Edit,
    resolve: impl FnOnce(Mapping) -> io::Result<bool>,
) -> io::Result<ApplyResult> {
    let old = edit.read()?;
    let (mapping, entries) = parse(old.as_deref())?;
    let current = mapping.checked_swapped()?;
    let enabled = resolve(mapping)?;
    if current == enabled {
        return Ok(ApplyResult::AlreadySaved(enabled));
    }
    let next = encode(entries, enabled);
    edit.replace(next.as_deref())?;
    if edit.read()? != next {
        return Err(io::Error::other("Scancode Map failed verification"));
    }
    edit.commit()?;
    Ok(ApplyResult::RestartRequired(enabled))
}
