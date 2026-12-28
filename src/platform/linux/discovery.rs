//! Read-only input discovery. Group by live physical parent, never by preference ID:
//! two different keyboards may claim the same serial number.
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub(crate) struct Keyboard {
    pub id: String,
    pub name: String,
    pub nodes: Vec<Node>,
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub event: String,
    // The kernel can reuse an event number after a disconnect.
    pub instance: PathBuf,
    pub scan: Scan,
    pub dev: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scan {
    AtTranslated,
    AtRaw,
    Hid,
}

pub(crate) fn discover() -> io::Result<Vec<Keyboard>> {
    enumerate(Path::new("/sys/class/input"))
}

fn enumerate(class: &Path) -> io::Result<Vec<Keyboard>> {
    let mut groups = BTreeMap::new();
    for entry in fs::read_dir(class)? {
        let entry = entry?;
        // Nodes may disappear mid-scan. Never fill in guessed IDs for missing metadata.
        let Some((parent, id, name, node)) = inspect(&entry.path()) else {
            continue;
        };
        let keyboard = groups.entry(parent).or_insert_with(|| Keyboard {
            id,
            name: name.clone(),
            nodes: Vec::new(),
        });
        // Extra interfaces often append " Keyboard" to the product name.
        if (name.len(), &name) < (keyboard.name.len(), &keyboard.name) {
            keyboard.name = name;
        }
        keyboard.nodes.push(node);
    }

    let mut keyboards: Vec<_> = groups.into_values().collect();
    for keyboard in &mut keyboards {
        keyboard.nodes.sort_by_key(|node| node.dev);
    }
    keyboards.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(keyboards)
}

fn attr(path: &Path, key: &str) -> Option<String> {
    let value = fs::read_to_string(path.join(key)).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

// sysfs prints the highest machine word first.
fn bit(bitmap: &str, index: usize) -> bool {
    let width = usize::BITS as usize;
    bitmap
        .split_whitespace()
        .rev()
        .nth(index / width)
        .and_then(|word| usize::from_str_radix(word, 16).ok())
        .is_some_and(|word| word & (1 << (index % width)) != 0)
}

fn inspect(event: &Path) -> Option<(PathBuf, String, String, Node)> {
    let filename = event.file_name()?.to_str()?;
    filename.strip_prefix("event")?.parse::<u32>().ok()?;
    let instance = event.canonicalize().ok()?;
    let input = instance.join("device");
    let keys = attr(&input, "capabilities/key")?;
    // A mouse may advertise a complete keyboard for its macro buttons.
    let rel = attr(&input, "capabilities/rel")?;
    // Keep a full keyboard visible even if another remapper has removed
    // one of the target keycodes (or a previous operation was interrupted).
    let full_keyboard = [16, 28, 30, 44, 57].iter().all(|&k| bit(&keys, k));
    if !(full_keyboard || (bit(&keys, 29) && bit(&keys, 58))) || (bit(&rel, 0) && bit(&rel, 1)) {
        return None;
    }

    // keyd/uinput lacks a hardware parent. Bluetooth UHID does have one,
    // even when its device path starts with /sys/devices/virtual.
    let hardware = input.join("device").canonicalize().ok()?;
    let name = attr(&input, "name")?
        .replace(char::is_control, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let (parent, id, scan) = match attr(&input, "id/bustype")?.as_str() {
        "0011" => {
            let port = hardware
                .file_name()?
                .to_str()?
                .strip_prefix("serio")?
                .parse::<u32>()
                .ok()?;
            let scan = match name.as_str() {
                "AT Translated Set 2 keyboard" => Scan::AtTranslated,
                "AT Raw Set 2 keyboard" => Scan::AtRaw,
                _ => return None,
            };
            (hardware, format!("i8042:serio{port}"), scan)
        }
        "0003" => {
            let (parent, id) = usb_identity(&hardware, &input)?;
            (parent, id, Scan::Hid)
        }
        "0005" => {
            let uniq = serial(&input, "uniq")?;
            (
                hardware,
                format!("bt:{}", fingerprint(&uniq.to_ascii_lowercase())),
                Scan::Hid,
            )
        }
        _ => return None,
    };

    let dev = attr(&instance, "dev")?;
    let (major, minor) = dev.split_once(':')?;
    let node = Node {
        event: filename.to_owned(),
        instance,
        scan,
        dev: (major.parse().ok()?, minor.parse().ok()?),
    };
    Some((parent, id, name, node))
}

// FNV-1a keeps identifiers compact and stable across Rust releases. It is not
// authentication. Ambiguity must be checked against all connected devices.
pub(super) fn fingerprint(value: &str) -> String {
    let hash = value.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

fn serial(path: &Path, key: &str) -> Option<String> {
    attr(path, key).filter(|s| {
        !matches!(
            s.to_ascii_lowercase().as_str(),
            "noserial" | "unknown" | "none"
        ) && s.chars().any(|c| !matches!(c, '0' | ':' | '-'))
    })
}

fn product(path: &Path) -> Option<String> {
    let vendor = u16::from_str_radix(&attr(path, "idVendor")?, 16).ok()?;
    let model = u16::from_str_radix(&attr(path, "idProduct")?, 16).ok()?;
    Some(format!("{vendor:04x}:{model:04x}"))
}

pub(super) fn usb_root(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| {
        p.file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("usb")?.parse::<u32>().ok())
            .is_some()
    })
}

fn usb_identity(hid: &Path, input: &Path) -> Option<(PathBuf, String)> {
    let usb = hid.ancestors().find(|p| p.join("idVendor").is_file())?;
    let model = product(usb)?;

    // Include the physical port even for keyboards with a serial: duplicate
    // vendor serials must be independent when plugged in at the same time.
    let root = usb_root(usb)?;
    let controller = root.parent()?.to_str()?;
    let ports = attr(usb, "devpath")?;
    if !ports.split('.').all(|s| s.parse::<u32>().is_ok()) {
        return None;
    }
    let bus = attr(root, "bcdUSB")
        .or_else(|| attr(root, "version"))
        .unwrap_or_default();
    let route = fingerprint(&format!("{controller}/{bus}"));
    let mut id = format!("usb:{model}:port:{route}:{}", ports.replace('.', ":"));

    // Receivers may expose a distinct HID child per paired device.
    if attr(hid.parent()?, "uevent").is_some_and(|s| s.lines().any(|l| l.starts_with("HID_ID="))) {
        let uniq = serial(input, "uniq")?;
        id.push_str(&format!(":child:{}", fingerprint(&uniq)));
        return Some((hid.to_owned(), id));
    }
    if let Some(serial) = serial(usb, "serial") {
        id.push_str(&format!(":serial:{}", fingerprint(&serial)));
    }
    Some((usb.to_owned(), id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn same_serial_different_ports_and_composite_interfaces() {
        let root = std::env::temp_dir().join(format!("capswap-usb-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let class = root.join("input");
        fs::create_dir(&class).unwrap();
        for (i, port) in [(1, "1.2"), (2, "1.2"), (3, "2.2")] {
            let usb = root.join("usb3").join(port);
            let hardware = usb.join(format!("interface{i}/hid"));
            fs::create_dir_all(&hardware).unwrap();
            fs::write(usb.join("idVendor"), "04fe").unwrap();
            fs::write(usb.join("idProduct"), "0021").unwrap();
            fs::write(usb.join("devpath"), port).unwrap();
            fs::write(usb.join("serial"), "same").unwrap();
            let event = class.join(format!("event{i}"));
            let input = event.join("device");
            fs::create_dir_all(input.join("id")).unwrap();
            fs::create_dir_all(input.join("capabilities")).unwrap();
            fs::write(event.join("dev"), format!("13:{i}")).unwrap();
            fs::write(input.join("id/bustype"), "0003").unwrap();
            fs::write(input.join("name"), "Test keyboard").unwrap();
            fs::write(
                input.join("capabilities/key"),
                if usize::BITS == 64 {
                    "ffffffffffffffff"
                } else {
                    "ffffffff ffffffff"
                },
            )
            .unwrap();
            fs::write(input.join("capabilities/rel"), "0").unwrap();
            symlink(&hardware, input.join("device")).unwrap();
        }
        // A custom mapping removed both target codes from the capabilities.
        let key_path = class.join("event3/device/capabilities/key");
        let bits = [16, 28, 30, 44, 57]
            .iter()
            .fold(0u64, |mask, n| mask | 1u64 << n);
        let bitmap = if usize::BITS == 64 {
            format!("{bits:x}")
        } else {
            format!("{:x} {:x}", bits >> 32, bits as u32)
        };
        fs::write(key_path, bitmap).unwrap();
        let keyboards = enumerate(&class).unwrap();
        assert_eq!(keyboards.len(), 2);
        assert_ne!(keyboards[0].id, keyboards[1].id);
        assert_eq!(keyboards[0].nodes.len(), 2);
        fs::remove_dir_all(class.join("event3")).unwrap();
        let remaining = enumerate(&class).unwrap();
        assert_eq!(remaining[0].id, keyboards[0].id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bit_positions_follow_sysfs_order() {
        assert!(bit("1 0", usize::BITS as usize));
        assert!(!bit("1 0", 0));
        assert!(bit("20000000", 29));
    }
}
