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
    /// Both pairs are in physical Caps Lock, left Ctrl order. Backends supply
    /// their native codes and expand missing entries to identity mappings.
    pub fn from_pair<K: Eq>([caps, ctrl]: [K; 2], [caps_dst, ctrl_dst]: [K; 2]) -> Self {
        if caps_dst == caps && ctrl_dst == ctrl {
            Self::Normal
        } else if caps_dst == ctrl && ctrl_dst == caps {
            Self::Swapped
        } else {
            Self::Custom
        }
    }

    /// Explicit sets must protect unrelated assignments just like toggles.
    pub fn checked_swapped(&self) -> io::Result<bool> {
        self.swapped()
            .ok_or_else(|| io::Error::other("refusing to overwrite a custom key mapping"))
    }

    pub fn swapped(&self) -> Option<bool> {
        match self {
            Self::Normal => Some(false),
            Self::Swapped => Some(true),
            Self::Custom | Self::Unknown(_) | Self::Mixed => None,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Normal => state_label(false),
            Self::Swapped => state_label(true),
            Self::Custom => "custom",
            Self::Unknown(_) => "unknown",
            Self::Mixed => "mixed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "available access modes depend on the native backend"
)]
pub(crate) enum WriteAccess {
    Writable,
    /// The backend edits a next-boot setting without observing a live map.
    OnRestart,
    ReadOnly(String),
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
    /// Additional native restrictions, independent of the observed mapping.
    /// A writable snapshot never replaces preflight inside the transaction.
    pub access: WriteAccess,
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
    #[allow(dead_code, reason = "only used by deferred settings")]
    AlreadySaved(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Set(bool),
    Switch,
}

pub(crate) fn state_label(enabled: bool) -> &'static str {
    if enabled { "on" } else { "off" }
}

impl Action {
    pub fn parse(verb: &str) -> Option<Self> {
        [Self::Set(true), Self::Set(false), Self::Switch]
            .into_iter()
            .find(|action| action.verb() == verb)
    }

    pub fn verb(self) -> &'static str {
        match self {
            Self::Set(enabled) => state_label(enabled),
            Self::Switch => "switch",
        }
    }

    /// Resolve the requested value inside the backend's write transaction.
    /// Explicit sets don't consume the iterator. Preflight still belongs to the backend.
    pub fn resolve(
        self,
        mappings: impl IntoIterator<Item = io::Result<Mapping>>,
    ) -> io::Result<bool> {
        if let Self::Set(value) = self {
            return Ok(value);
        }
        let mut target = None;
        for mapping in mappings {
            let next = !mapping?.swapped().ok_or_else(|| {
                io::Error::other("cannot toggle an inconsistent or custom keymap")
            })?;
            if target
                .replace(next)
                .is_some_and(|previous| previous != next)
            {
                return Err(io::Error::other(
                    "keyboards differ, use 'on --all' or 'off --all'",
                ));
            }
        }
        target.ok_or_else(|| io::Error::other("no keyboards connected"))
    }
}

/// An omitted selector must never widen to a batch, even after delegation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target<'a> {
    Only,
    Id(&'a str),
    All,
}

impl Target<'_> {
    /// Select from the inventory the backend has just acquired for this write.
    pub fn select<T>(self, devices: &[T], matches: impl Fn(&T, &str) -> bool) -> io::Result<&[T]> {
        if devices.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no keyboards connected",
            ));
        }
        match self {
            Self::Only => select_unique(devices.iter()).map(std::slice::from_ref),
            Self::Id(id) => {
                select_unique(devices.iter().filter(|k| matches(k, id))).map(std::slice::from_ref)
            }
            Self::All => Ok(devices),
        }
    }
}

/// Only these operations may be delegated. Administrative commands and
/// application lifecycle requests are deliberately outside this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation<'a> {
    List(Option<&'a str>),
    Update(Action, Target<'a>),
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
            _ => {
                let action = Action::parse(command)?;
                let target = match selector {
                    None => Target::Only,
                    Some("--all") => Target::All,
                    Some(id) if valid(id) => Target::Id(id),
                    Some(_) => return None,
                };
                Some(Self::Update(action, target))
            }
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
    fn update(&self, target: Target<'_>, action: Action) -> io::Result<ApplyResult>;

    /// Also used by CLI help. This must not require access to the keyboard.
    fn link_capability(&self) -> LinkingCapability {
        LinkingCapability::IndependentOnly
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
    /// A helper completed without inheriting the caller's output stream.
    #[allow(dead_code, reason = "only used by helpers with separate output")]
    Updated(ApplyResult),
    #[allow(dead_code, reason = "only platforms with an external helper delegate")]
    Delegated,
}

#[allow(dead_code, reason = "only platforms with a reader stream live results")]
pub(crate) enum Verification {
    Local { can_verify: bool },
    Waiting,
    Live(Vec<Keyboard>),
}

/// A delegated operation must never be executed a second time locally.
/// Background requests must not wait for user authorization on the UI thread.
pub(crate) trait Authorization {
    fn delegate(&mut self, operation: Operation<'_>, mode: Mode) -> io::Result<Dispatch>;

    fn panel_opened(&mut self) {}

    fn verify(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn verification(&mut self) -> io::Result<Verification> {
        Ok(Verification::Local { can_verify: false })
    }

    fn pending(&mut self) -> io::Result<bool> {
        Ok(false)
    }
}

// Never silently pick the first device when no selector or an alias matches several.
pub(crate) fn select_unique<T>(mut candidates: impl Iterator<Item = T>) -> io::Result<T> {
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
    fn only_identity_and_a_complete_swap_can_be_replaced() {
        let keys = [11, 22];
        for (actual, expected) in [(keys, false), ([22, 11], true)] {
            assert_eq!(
                Mapping::from_pair(keys, actual).checked_swapped().unwrap(),
                expected
            );
        }
        for actual in [[11, 11], [22, 22], [0, 22], [11, 33]] {
            let mapping = Mapping::from_pair(keys, actual);
            assert_eq!(mapping, Mapping::Custom);
            assert!(mapping.checked_swapped().is_err());
        }
    }

    #[test]
    fn update_verbs_round_trip_without_accepting_selectors() {
        for action in [Action::Set(false), Action::Set(true), Action::Switch] {
            assert_eq!(Action::parse(action.verb()), Some(action));
        }
        for arg in ["", "list", "status", "switch --all", "on system"] {
            assert_eq!(Action::parse(arg), None);
        }
    }

    #[test]
    fn explicit_values_do_not_depend_on_a_live_read() {
        for value in [true, false] {
            let never = std::iter::once_with(|| panic!("unexpected read"));
            assert_eq!(Action::Set(value).resolve(never).unwrap(), value);
        }
    }

    #[test]
    fn switching_requires_one_consistent_live_value() {
        use Mapping::{Custom, Mixed, Normal, Swapped};
        let toggle = Action::Switch;
        assert!(toggle.resolve([Ok(Normal), Ok(Normal)]).unwrap());
        assert!(!toggle.resolve([Ok(Swapped), Ok(Swapped)]).unwrap());
        for other in [
            Swapped,
            Custom,
            Mixed,
            Mapping::Unknown("no permission".into()),
        ] {
            assert!(toggle.resolve([Ok(Normal), Ok(other)]).is_err());
        }
        assert!(toggle.resolve([]).is_err());
        let denied = io::ErrorKind::PermissionDenied;
        assert_eq!(
            toggle.resolve([Err(denied.into())]).unwrap_err().kind(),
            denied
        );
    }

    #[test]
    fn selectors_never_pick_an_arbitrary_device() {
        let ids = ["a", "b", "b"];
        let pick = |key| select_unique(ids.into_iter().filter(|id| *id == key));
        assert_eq!(pick("a").unwrap(), "a");
        assert!(pick("b").is_err());
        assert!(pick("missing").is_err());
        assert!(select_unique(ids.iter()).is_err());
        assert_eq!(*select_unique(ids[..1].iter()).unwrap(), "a");
    }
}
