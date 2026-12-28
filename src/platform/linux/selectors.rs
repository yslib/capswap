//! Translate a freshly discovered keyboard to native udev matches. None of
//! the CLI's selector text, device labels or USB serial strings enter a rule.
use super::discovery::{Keyboard, Node, Scan, fingerprint, usb_root};
use super::evdev::scancodes;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

/// Plain USB preferences belong to a model at a physical slot, even if a
/// replacement advertises a different serial. Receiver children retain uniq.
pub(super) fn key(keyboard: &Keyboard) -> &str {
    keyboard
        .id
        .split_once(":serial:")
        .map_or(&keyboard.id, |(id, _)| id)
}

/// Used only to distinguish a new attachment from an old one in the tray.
/// The kernel can reuse eventN, but inputN and the HID instance can change.
pub(super) fn instance(keyboard: &Keyboard) -> String {
    let mut identity = String::new();
    for node in &keyboard.nodes {
        identity.push_str(&node.instance.to_string_lossy());
        identity.push('\0');
    }
    fingerprint(&identity)
}

pub(super) fn render(keyboard: &Keyboard) -> io::Result<String> {
    render_with(keyboard, Path::new("/run/udev/data"))
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "no unambiguous udev keyboard selector",
    )
}

// udev interprets globs, alternatives, substitutions and string escapes.
// Validate before interpolation even for properties that usually look numeric.
fn literal(value: &str) -> io::Result<&str> {
    if value.is_empty()
        || value.len() > 255
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:_/-".contains(&b))
    {
        return Err(invalid());
    }
    Ok(value)
}

fn attr(dir: &Path, name: &str) -> io::Result<String> {
    let text = fs::read_to_string(dir.join(name))?;
    literal(text.trim_end_matches('\n')).map(str::to_owned)
}

fn property<'a>(data: &'a str, key: &str) -> Option<&'a str> {
    data.lines().find_map(|line| line.strip_prefix(key))
}

fn usb_path(
    node: &Node,
    data: &str,
    marker: &str,
    lines: &mut BTreeSet<String>,
) -> io::Result<String> {
    // A device number (and hence its udev database record) can be reused.
    // Match the USB port chain and interface against the current sysfs path.
    let interface = node
        .instance
        .ancestors()
        .find(|p| p.join("bInterfaceNumber").is_file())
        .ok_or_else(invalid)?;
    let (_, port) = interface
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|s| s.split_once('-'))
        .ok_or_else(invalid)?;
    let exact = property(data, "E:ID_PATH_WITH_USB_REVISION=");
    let path = literal(
        exact
            .or_else(|| property(data, "E:ID_PATH="))
            .ok_or_else(invalid)?,
    )?;
    let (controller, route) = path.rsplit_once("-usb").ok_or_else(invalid)?;
    if controller.is_empty()
        || controller.strip_prefix("pci-").is_some_and(|pci| {
            !interface
                .ancestors()
                .any(|p| p.file_name().is_some_and(|n| n == pci))
        })
    {
        return Err(invalid());
    }
    // Check the root hub too. Both USB 2 and USB 3 devices can have the
    // same PCI ancestor, port suffix and device number at different times.
    let root = usb_root(interface).ok_or_else(invalid)?;
    let product = attr(root, "idProduct")?;
    let revision = match (attr(root, "idVendor")?.as_str(), product.as_str()) {
        ("1d6b", "0001") => 1,
        ("1d6b", "0002") => 2,
        ("1d6b", "0003") => 3,
        _ => return Err(invalid()),
    };
    if exact.is_some() {
        if route != format!("v{revision}-0:{port}") {
            return Err(invalid());
        }
        return Ok(format!(r#"ENV{{ID_PATH_WITH_USB_REVISION}}=="{path}""#));
    }

    // Legacy ID_PATH alone can alias the USB 2 and USB 3 roots of one xHCI
    // controller. Require the matching Linux root hub in a separate match
    // because all parent conditions on a single line must match one parent.
    if route != format!("-0:{port}") {
        return Err(invalid());
    }
    lines.insert(format!(r#"{START}, KERNELS=="usb[0-9]*", ATTRS{{idVendor}}=="1d6b", ATTRS{{idProduct}}=="{product}", ENV{{.CAPSWAP_ROOT_{marker}}}="1""#));
    Ok(format!(
        r#"ENV{{ID_PATH}}=="{path}", ENV{{.CAPSWAP_ROOT_{marker}}}=="1""#
    ))
}

const START: &str =
    r#"ACTION=="add", SUBSYSTEM=="input", KERNEL=="event[0-9]*", ENV{ID_INPUT_KEYBOARD}=="1""#;

fn render_with(keyboard: &Keyboard, db: &Path) -> io::Result<String> {
    let marker = fingerprint(key(keyboard));
    let mut roots = BTreeSet::new();
    let mut mappings = BTreeSet::new();
    for node in &keyboard.nodes {
        let data = fs::read_to_string(db.join(format!("c{}:{}", node.dev.0, node.dev.1)))?;
        if property(&data, "E:ID_INPUT_KEYBOARD=") != Some("1") {
            return Err(invalid());
        }
        let input = node.instance.join("device");
        let bus = attr(&input, "id/bustype")?;
        let mut selector = format!(r#"ATTRS{{id/bustype}}=="{bus}""#);
        match (node.scan, bus.as_str()) {
            (Scan::AtTranslated | Scan::AtRaw, "0011") => {
                let name = if node.scan == Scan::AtTranslated {
                    "AT Translated Set 2 keyboard"
                } else {
                    "AT Raw Set 2 keyboard"
                };
                let phys = attr(&input, "phys")?;
                selector += &format!(r#", ATTRS{{phys}}=="{phys}", ATTRS{{name}}=="{name}""#);
            }
            (Scan::Hid, "0003" | "0005") => {
                if bus == "0003" {
                    let path = usb_path(node, &data, &marker, &mut roots)?;
                    selector += &format!(", {path}");
                }
                let vendor = attr(&input, "id/vendor")?;
                let product = attr(&input, "id/product")?;
                selector += &format!(
                    r#", ATTRS{{id/vendor}}=="{vendor}", ATTRS{{id/product}}=="{product}""#
                );
                if bus == "0005" || keyboard.id.contains(":child:") {
                    let uniq = attr(&input, "uniq")?;
                    selector += &format!(r#", ATTRS{{uniq}}=="{uniq}""#);
                }
            }
            _ => return Err(invalid()),
        }
        let [caps, ctrl] = scancodes(&node.scan);
        mappings.insert(format!(r#"{START}, {selector}, ENV{{KEYBOARD_KEY_{caps:x}}}="leftctrl", ENV{{KEYBOARD_KEY_{ctrl:x}}}="capslock", ENV{{.CAPSWAP_{marker}}}="1""#));
    }
    if mappings.is_empty() {
        return Err(invalid());
    }
    let mut text = String::new();
    for line in roots.into_iter().chain(mappings) {
        text.push_str(&line);
        text.push('\n');
    }
    // IMPORT is a match and runs before ENV assignments on the same line.
    // A per-rule marker keeps this event from also firing another file's import.
    text += &format!("ENV{{.CAPSWAP_{marker}}}==\"1\", IMPORT{{builtin}}=\"keyboard\"\n");
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn verify(text: &str) {
        let result = Command::new("udevadm")
            .args(["verify", "/dev/stdin"])
            .stdin(Stdio::piped())
            .spawn();
        if matches!(&result, Err(e) if e.kind() == io::ErrorKind::NotFound) {
            return;
        }
        let mut child = result.unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn port_and_model_match_all_interfaces_regardless_of_enumeration() {
        let root = std::env::temp_dir().join(format!("capswap-selectors-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let usb = root.join("0000:00:14.0/usb1");
        let mut keyboard = Keyboard {
            id: "usb:04fe:0021:port:1234:3:2:serial:aaaa".into(),
            name: "Never interpolate this".into(),
            nodes: vec![],
        };
        for i in [0, 1] {
            let interface = usb.join(format!("1-3.2/1-3.2:1.{i}"));
            let instance = interface.join(format!("input/input{i}/event{i}"));
            let id = instance.join("device/id");
            fs::create_dir_all(&id).unwrap();
            fs::write(interface.join("bInterfaceNumber"), i.to_string()).unwrap();
            fs::write(id.join("bustype"), "0003\n").unwrap();
            fs::write(id.join("vendor"), "04fe\n").unwrap();
            fs::write(id.join("product"), "0021\n").unwrap();
            fs::write(root.join(format!("c13:{i}")), format!("E:ID_INPUT_KEYBOARD=1\nE:ID_PATH_WITH_USB_REVISION=pci-0000:00:14.0-usbv2-0:3.2:1.{i}\n")).unwrap();
            keyboard.nodes.push(Node {
                event: format!("event{i}"),
                instance,
                dev: (13, i),
                scan: Scan::Hid,
            });
        }
        fs::write(usb.join("idVendor"), "1d6b").unwrap();
        fs::write(usb.join("idProduct"), "0003").unwrap();
        assert!(render_with(&keyboard, &root).is_err());
        fs::write(usb.join("idProduct"), "0002").unwrap();
        let expected = render_with(&keyboard, &root).unwrap();
        assert_eq!(key(&keyboard), "usb:04fe:0021:port:1234:3:2");
        assert_eq!(expected.matches("KEYBOARD_KEY_70039").count(), 2);
        assert_eq!(expected.matches("IMPORT{builtin}").count(), 1);
        assert!(!expected.contains(&keyboard.name));
        assert!(!expected.contains("event0"));
        verify(&expected);
        keyboard.nodes.reverse();
        keyboard.id = keyboard.id.replace("aaaa", "bbbb");
        assert_eq!(render_with(&keyboard, &root).unwrap(), expected);
        let old_instance = instance(&keyboard);
        let n = &mut keyboard.nodes[0];
        n.instance = n.instance.with_file_name("event42");
        assert_ne!(old_instance, instance(&keyboard));
        keyboard.nodes.remove(0);
        fs::write(
            root.join("c13:0"),
            "E:ID_INPUT_KEYBOARD=1\nE:ID_PATH_WITH_USB_REVISION=pci-0000:00:14.0-usbv2-0:3.4:1.0\n",
        )
        .unwrap();
        assert!(render_with(&keyboard, &root).is_err());
        fs::write(
            root.join("c13:0"),
            "E:ID_INPUT_KEYBOARD=1\nE:ID_PATH=pci-0000:00:14.0-usb-0:3.2:1.0\n",
        )
        .unwrap();
        let fallback = render_with(&keyboard, &root).unwrap();
        assert!(fallback.contains("CAPSWAP_ROOT_"));
        verify(&fallback);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn untrusted_values_cannot_inject_rules_or_broaden_matches() {
        for text in [
            "",
            "*",
            "?",
            "[0-9]",
            "a|b",
            "%s",
            "$env{A}",
            "\n",
            "a\\b",
            "abc\", RUN+=\"cmd",
        ] {
            assert!(literal(text).is_err());
        }
        assert!(literal("02:01:02:03:04:05").is_ok());
        assert!(literal("isa0060/serio0/input0").is_ok());
    }
}
