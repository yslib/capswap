//! Shared rules for physical keyboards. Each backend still chooses the
//! hardware properties that identify a device and its current attachment.
pub(super) fn label(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// FNV-1a keeps identifiers compact and stable across Rust releases. It is not
// authentication. Ambiguity must be checked against all connected devices.
pub(super) fn fingerprint(value: &str) -> String {
    let hash = value.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

pub(super) fn usable_serial(s: &str) -> bool {
    !matches!(
        s.to_ascii_lowercase().as_str(),
        "noserial" | "unknown" | "none"
    ) && s.chars().any(|c| !matches!(c, '0' | ':' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_are_single_line_labels() {
        assert_eq!(label("ABC\t Keyboard\n\u{1b}"), "ABC Keyboard");
        assert_eq!(label(" 内置\u{0}键盘  "), "内置 键盘");
    }
}
