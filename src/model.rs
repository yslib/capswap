//! UI-independent keyboard state and operations. Only the backend knows device paths.
use std::io;

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(target_os = "linux"),
    allow(
        dead_code,
        reason = "only the Linux backend produces device state so far"
    )
)]
pub(crate) enum Mapping {
    Normal,
    Swapped,
    /// At least one key already has a different assignment.
    Custom,
    /// No permission, unavailable device, or unsupported keymap.
    Unknown(String),
    /// One keyboard exposes multiple interfaces with different mappings.
    Mixed,
}

impl Mapping {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Normal => "off",
            Self::Swapped => "on",
            Self::Custom => "custom",
            Self::Unknown(_) => "unknown",
            Self::Mixed => "mixed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Keyboard {
    pub id: String,
    pub name: String,
    pub configured: bool,
    pub mapping: Mapping,
    pub ambiguous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Set(bool),
    Switch,
}

#[cfg_attr(
    not(target_os = "linux"),
    allow(
        dead_code,
        reason = "only the Linux backend produces device state so far"
    )
)]
pub(crate) enum Verification {
    Local,
    Waiting,
    Live(Vec<Keyboard>),
}

/// Privilege prompts must not block the GUI thread.
pub(crate) trait Authorization {
    /// A deliberate panel open can retry automatic access after a session
    /// becomes active. Timer refreshes must never trigger a retry loop.
    fn panel_opened(&mut self) {}
    fn start(&mut self, id: &str, enabled: bool) -> io::Result<()>;
    fn verify(&mut self) -> io::Result<()>;
    fn verification(&mut self) -> io::Result<Verification>;
    fn pending(&mut self) -> io::Result<bool>;
}

pub(crate) trait Backend {
    fn keyboards(&self) -> io::Result<Vec<Keyboard>>;
    fn update(&self, id: &str, action: Action) -> io::Result<bool>;

    fn warning(&self) -> Option<&'static str> {
        None
    }
}

// An absent selector is convenient with a single keyboard but must never
// silently select whichever device happened to be enumerated first.
pub(crate) fn select<'a, T: 'a>(
    devices: &'a [T],
    selector: &str,
    id: impl Fn(&T) -> &str,
) -> io::Result<&'a T> {
    let mut candidates = devices.iter().filter(|device| {
        let key = id(device);
        selector.is_empty()
            || selector == key
            || (selector == "internal" && key.starts_with("i8042:"))
    });
    let device = candidates.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no matching keyboard, run 'capswap list'",
        )
    })?;
    if candidates.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ambiguous keyboard, select a unique ID from 'capswap list'",
        ));
    }
    Ok(device)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_never_pick_an_arbitrary_device() {
        let ids = ["i8042:serio0", "usb:a", "usb:a"];
        let pick = |s| select(&ids, s, |i| *i);
        assert_eq!(*pick("internal").unwrap(), ids[0]);
        assert!(pick("usb:a").is_err());
        assert!(pick("").is_err());
        assert!(pick("usb").is_err());
        assert_eq!(*select(&ids[..1], "", |i| *i).unwrap(), ids[0]);
    }
}
