//! Change the kernel's scancode map without grabbing or reading input events.

use super::discovery::{Node, Scan};
use crate::model::Mapping;
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};

// Always in physical Caps Lock, left Ctrl order. These are Linux KEY_* codes.
type Pair = [u32; 2];
const NORMAL: Pair = [58, 29];
const SWAPPED: Pair = [29, 58];

pub(super) fn scancodes(scan: &Scan) -> Pair {
    match scan {
        Scan::AtTranslated => [0x3a, 0x1d],
        Scan::AtRaw => [0x58, 0x14],
        Scan::Hid => [0x70039, 0x700e0],
    }
}

fn mapping(keys: Pair) -> Mapping {
    match keys {
        NORMAL => Mapping::Normal,
        SWAPPED => Mapping::Swapped,
        _ => Mapping::Custom,
    }
}

trait Keymap {
    fn read(&self) -> Result<Pair>;
    fn held(&self) -> Result<bool>;
    fn write(&mut self, key: usize, code: u32) -> Result<()>;
}

struct Device {
    file: File,
    scans: Pair,
}

fn valid_event(name: &str) -> bool {
    name.strip_prefix("event")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

impl Device {
    fn open(node: &Node, writable: bool) -> Result<Self> {
        if !valid_event(&node.event) {
            return Err(Error::new(ErrorKind::InvalidInput, "invalid evdev name"));
        }
        let file = File::options()
            .read(true)
            .write(writable)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(format!("/dev/input/{}", node.event))?;
        let meta = file.metadata()?;
        let actual = (libc::major(meta.rdev()), libc::minor(meta.rdev()));
        let current = std::fs::canonicalize(format!("/sys/class/input/{}", node.event))?;
        if !meta.file_type().is_char_device() || actual != node.dev || current != node.instance {
            return Err(Error::other("evdev node changed during discovery"));
        }
        Ok(Self {
            file,
            scans: scancodes(&node.scan),
        })
    }

    fn keycode(&self, key: usize, new: Option<u32>) -> Result<u32> {
        let request = match new {
            None => libc::_IOR::<Pair>(b'E' as u32, 0x04),
            Some(_) => libc::_IOW::<Pair>(b'E' as u32, 0x04),
        };
        let mut arg = [self.scans[key], new.unwrap_or_default()];
        // SAFETY: EVIOCGKEYCODE and EVIOCSKEYCODE both take unsigned int[2].
        // The descriptor and mutable buffer live through this synchronous call.
        if unsafe { libc::ioctl(self.file.as_raw_fd(), request, arg.as_mut_ptr()) } < 0 {
            let err = Error::last_os_error();
            let op = if new.is_some() {
                "EVIOCSKEYCODE"
            } else {
                "EVIOCGKEYCODE"
            };
            return Err(Error::new(
                err.kind(),
                format!("{op} {:#x} · {err}", self.scans[key]),
            ));
        }
        Ok(arg[1])
    }
}

impl Keymap for Device {
    fn read(&self) -> Result<Pair> {
        Ok([self.keycode(0, None)?, self.keycode(1, None)?])
    }

    fn held(&self) -> Result<bool> {
        // The first two native words cover both codes even on 32-bit Linux.
        let mut bits = [0usize; 2];
        let request = libc::_IOR::<[usize; 2]>(b'E' as u32, 0x18);
        // SAFETY: EVIOCGKEY's encoded output size exactly matches bits.
        let len = unsafe { libc::ioctl(self.file.as_raw_fd(), request, bits.as_mut_ptr()) };
        if len < 0 {
            return Err(Error::last_os_error());
        }
        if len < 8 {
            return Err(Error::other("incomplete evdev key state"));
        }
        Ok(NORMAL
            .into_iter()
            .any(|code| bits[(code / usize::BITS) as usize] & (1 << (code % usize::BITS)) != 0))
    }

    fn write(&mut self, key: usize, code: u32) -> Result<()> {
        self.keycode(key, Some(code)).map(|_| ())
    }
}

pub(crate) fn inspect(nodes: &[Node]) -> Result<Mapping> {
    let mut combined = None;
    for node in nodes {
        let keys = Device::open(node, false)
            .and_then(|device| device.read())
            .map_err(|e| Error::new(e.kind(), format!("/dev/input/{} · {e}", node.event)))?;
        let current = mapping(keys);
        combined = Some(match combined {
            Some(previous) if previous != current => Mapping::Mixed,
            _ => current,
        });
    }
    combined.ok_or_else(|| Error::new(ErrorKind::NotFound, "no keyboard nodes"))
}

pub(super) fn change<'a>(
    nodes: impl Iterator<Item = &'a Node>,
    enabled: bool,
    persist: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut devices = nodes
        .map(|node| Device::open(node, true))
        .collect::<Result<Vec<_>>>()?;
    apply(&mut devices, enabled, persist)
}

fn apply(
    devices: &mut [impl Keymap],
    enabled: bool,
    persist: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if devices.is_empty() {
        return Err(Error::new(ErrorKind::NotFound, "no keyboard nodes"));
    }
    let target = if enabled { SWAPPED } else { NORMAL };
    let mut before = Vec::with_capacity(devices.len());
    for device in devices.iter() {
        let pair = device.read()?;
        if pair != NORMAL && pair != SWAPPED {
            return Err(Error::other("refusing to overwrite a custom key mapping"));
        }
        if pair != target && device.held()? {
            return Err(Error::new(
                ErrorKind::WouldBlock,
                "release Caps Lock and left Ctrl first",
            ));
        }
        before.push(pair);
    }

    // evdev updates one key at a time. Journal each successful ioctl, including
    // the first half of a swap, and persist only after all devices read back.
    let mut undo = Vec::with_capacity(2 * devices.len());
    let result = (|| {
        for (i, device) in devices.iter_mut().enumerate() {
            if before[i] == target {
                continue;
            }
            for (key, code) in target.into_iter().enumerate() {
                device.write(key, code)?;
                undo.push((i, key));
            }
        }
        for device in devices.iter() {
            if device.read()? != target {
                return Err(Error::other("evdev mapping verification failed"));
            }
        }
        persist()
    })();
    if let Err(error) = result {
        let mut failed = false;
        for (i, key) in undo.into_iter().rev() {
            failed |= devices[i].write(key, before[i][key]).is_err();
        }
        if failed {
            return Err(Error::other(format!(
                "{error}. Keyboard rollback was incomplete"
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        keys: Pair,
        busy: bool,
        writes: usize,
        fail_on: usize,
        ignore_on: usize,
    }

    impl Fake {
        fn new(keys: Pair) -> Self {
            Self {
                keys,
                busy: false,
                writes: 0,
                fail_on: 0,
                ignore_on: 0,
            }
        }
    }

    impl Keymap for Fake {
        fn read(&self) -> Result<Pair> {
            Ok(self.keys)
        }
        fn held(&self) -> Result<bool> {
            Ok(self.busy)
        }

        fn write(&mut self, key: usize, code: u32) -> Result<()> {
            self.writes += 1;
            if self.writes == self.fail_on {
                return Err(Error::other("simulated write failure"));
            }
            if self.writes != self.ignore_on {
                self.keys[key] = code;
            }
            Ok(())
        }
    }

    #[test]
    fn event_names_are_single_numbered_components() {
        assert!(valid_event("event12"));
        for name in ["event", "event-1", "event0/../event1", "/dev/input/event3"] {
            assert!(!valid_event(name));
        }
    }

    #[test]
    fn preflight_rejects_custom_and_held_keys_before_writing_any_node() {
        let mut busy = Fake::new(NORMAL);
        busy.busy = true;
        for invalid in [Fake::new([1, 29]), busy] {
            let mut devices = [Fake::new(NORMAL), invalid];
            assert!(apply(&mut devices, true, || unreachable!()).is_err());
            assert!(devices.iter().all(|d| d.writes == 0));
        }
    }

    #[test]
    fn failed_second_write_or_bad_readback_undoes_both_nodes() {
        for ignored in [false, true] {
            let mut devices = [Fake::new(NORMAL), Fake::new(NORMAL)];
            if ignored {
                devices[1].ignore_on = 2;
            } else {
                devices[1].fail_on = 2;
            }
            assert!(apply(&mut devices, true, || unreachable!()).is_err());
            assert!(devices.iter().all(|d| d.keys == NORMAL));
        }
    }

    #[test]
    fn persistence_failure_restores_distinct_baselines() {
        let mut devices = [Fake::new(NORMAL), Fake::new(SWAPPED)];
        assert!(apply(&mut devices, false, || Err(Error::other("disk full"))).is_err());
        assert_eq!(devices[0].writes, 0);
        assert_eq!(devices[1].keys, SWAPPED);
    }

    #[test]
    fn idempotent_changes_still_persist() {
        let mut devices = [Fake::new(NORMAL)];
        let mut persisted = Vec::new();
        for enabled in [true, true, false] {
            apply(&mut devices, enabled, || {
                persisted.push(enabled);
                Ok(())
            })
            .unwrap();
            assert_eq!(devices[0].keys, if enabled { SWAPPED } else { NORMAL });
        }
        assert_eq!(persisted, [true, true, false]);
        assert_eq!(devices[0].writes, 4);
    }
}
