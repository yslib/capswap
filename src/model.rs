//! Keyboard state and the operations shared by the CLI, tray and platform helpers.
use std::io;

#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(dead_code, reason = "stub backends cannot report a live mapping")]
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
    /// Identifies this attachment, even if its preference ID is reused.
    pub instance: String,
    pub name: String,
    /// An optional system setting. Never infer a live value from this field.
    pub configured: Option<bool>,
    pub mapping: Mapping,
    pub ambiguous: bool,
    /// Only the backend knows whether a saved change is awaiting a reboot.
    /// A generic disagreement between saved and live values is insufficient.
    pub restart_required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApplyResult {
    #[allow(dead_code, reason = "stub backends cannot apply changes")]
    Applied(bool),
    #[allow(dead_code, reason = "reserved for platforms with deferred activation")]
    RestartRequired(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Set(bool),
    Switch,
}

/// Only these operations may be delegated. Administrative commands and
/// application lifecycle requests are deliberately outside this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation<'a> {
    List(Option<&'a str>),
    Update(Action, &'a str),
    /// A one-shot change to all connected keyboards. Does not link processes.
    All(Action),
}

impl<'a> Operation<'a> {
    pub fn parse(args: &'a [String]) -> Option<Self> {
        let command = args.first()?.as_str();
        let selector = args.get(1).map(String::as_str);
        if args.len() > 2 {
            return None;
        }
        let valid = |s: &str| !s.is_empty() && !s.starts_with('-');
        match (command, selector) {
            ("list", None) | ("status", None) => Some(Self::List(None)),
            ("status", Some(id)) if valid(id) => Some(Self::List(Some(id))),
            ("on" | "off" | "switch", _) => {
                let action = match command {
                    "switch" => Action::Switch,
                    _ => Action::Set(command == "on"),
                };
                match selector {
                    Some("--all") => Some(Self::All(action)),
                    Some(id) if !valid(id) => None,
                    _ => Some(Self::Update(action, selector.unwrap_or_default())),
                }
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code, reason = "available modes depend on the platform backend")]
pub(crate) enum LinkingCapability {
    IndependentOnly,
    LinkedOnly,
    Switchable,
}

pub(crate) trait Backend {
    fn keyboards(&self) -> io::Result<Vec<Keyboard>>;
    fn update(&self, id: &str, action: Action) -> io::Result<ApplyResult>;

    fn link_capability(&self) -> LinkingCapability {
        LinkingCapability::IndependentOnly
    }

    fn update_all(&self, _action: Action) -> io::Result<ApplyResult> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "batch updates are not available",
        ))
    }

    /// Platform-specific aliases are in addition to exact device IDs.
    fn matches(&self, id: &str, selector: &str) -> bool {
        id == selector
    }

    fn warning(&self) -> Option<&'static str> {
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
    Blocking,
    Background,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Dispatch {
    Local,
    #[allow(dead_code, reason = "only platforms with an external helper delegate")]
    Delegated,
}

#[allow(dead_code, reason = "only platforms with a reader stream live results")]
pub(crate) enum Verification {
    Local,
    Waiting,
    Live(Vec<Keyboard>),
}

/// A delegated operation must never be executed a second time locally.
/// Background requests must not wait for user authorization on the UI thread.
pub(crate) trait Authorization {
    fn delegate(&mut self, operation: Operation<'_>, mode: Mode) -> io::Result<Dispatch>;

    fn panel_opened(&mut self) {}
    fn verify(&mut self) -> io::Result<()>;
    fn verification(&mut self) -> io::Result<Verification>;
    fn pending(&mut self) -> io::Result<bool>;
}

// Never silently pick the first device when no selector or an alias matches several.
pub(crate) fn select<T>(mut candidates: impl Iterator<Item = T>) -> io::Result<T> {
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
        let ids = ["a", "b", "b"];
        let pick = |key| select(ids.into_iter().filter(|id| *id == key));
        assert_eq!(pick("a").unwrap(), "a");
        assert!(pick("b").is_err());
        assert!(pick("missing").is_err());
        assert!(select(ids.iter()).is_err());
        assert_eq!(*select(ids[..1].iter()).unwrap(), "a");
    }
}
