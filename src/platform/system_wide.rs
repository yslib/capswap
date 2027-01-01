//! Adapt one native setting to the same operations as a physical inventory.
//! No device discovery, per-attachment preferences or tray session are involved.
use crate::model::{
    Action, ApplyResult, Backend, Keyboard, LinkingCapability, Mapping, Target, WriteAccess,
};
use std::io;

const ID: &str = "system";

/// Apply the same selector check before requesting elevation and before writing.
pub(super) fn validate_target(target: Target<'_>) -> io::Result<()> {
    target
        .select(&[ID], |&id, selector| id == selector)
        .map(|_| ())
}

#[derive(Clone)]
pub(crate) struct State {
    pub configured: Option<bool>,
    pub mapping: Mapping,
    pub access: WriteAccess,
    pub restart_required: bool,
}

pub(crate) trait SystemSetting {
    fn read(&self) -> io::Result<State>;

    /// Resolve against the setting being edited inside the transaction.
    /// For next-boot settings this is the stored map, never a claim about LIVE.
    /// Abort on error and preserve unrelated assignments. Only the native code
    /// knows when the new setting will take effect.
    fn update(&self, resolve: impl FnOnce(Mapping) -> io::Result<bool>) -> io::Result<ApplyResult>;
}

pub(crate) struct SystemWide<S>(pub S);

impl<S: SystemSetting> Backend for SystemWide<S> {
    fn link_capability(&self) -> LinkingCapability {
        LinkingCapability::LinkedOnly
    }

    fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
        let state = self.0.read()?;
        Ok(vec![Keyboard {
            id: ID.into(),
            instance: ID.into(),
            name: "All keyboards".into(),
            configured: state.configured,
            mapping: state.mapping,
            access: state.access,
            restart_required: state.restart_required,
            ambiguous: false,
        }])
    }

    fn update(&self, target: Target<'_>, action: Action) -> io::Result<ApplyResult> {
        // Reject foreign IDs before opening a write transaction.
        validate_target(target)?;
        self.0.update(|current| {
            if current == Mapping::Custom {
                return Err(io::Error::other(
                    "refusing to overwrite a custom key mapping",
                ));
            }
            action.resolve([Ok(current)])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Application, Response};
    use crate::cli::{self, Command};
    use crate::model::Mode;
    use crate::platform::Direct;
    use std::cell::{Cell, RefCell};

    struct Setting {
        live: RefCell<Mapping>,
        transactions: Cell<u32>,
    }

    impl SystemSetting for &Setting {
        fn read(&self) -> io::Result<State> {
            Ok(State {
                configured: self.live.borrow().swapped(),
                mapping: self.live.borrow().clone(),
                access: WriteAccess::Writable,
                restart_required: false,
            })
        }

        fn update(
            &self,
            resolve: impl FnOnce(Mapping) -> io::Result<bool>,
        ) -> io::Result<ApplyResult> {
            self.transactions.set(self.transactions.get() + 1);
            let mut live = self.live.borrow_mut();
            let on = resolve(live.clone())?;
            *live = if on {
                Mapping::Swapped
            } else {
                Mapping::Normal
            };
            Ok(ApplyResult::Applied(on))
        }
    }

    #[test]
    fn all_public_selectors_address_one_setting_exactly_once() {
        let setting = Setting {
            live: RefCell::new(Mapping::Normal),
            transactions: Cell::new(0),
        };
        let mut app = Application::new(SystemWide(&setting), Direct);
        let mut run = |args: &[&str]| -> io::Result<Response> {
            let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
            let Command::Operation(op) = cli::parse(&args)? else {
                panic!("expected operation")
            };
            app.execute(op, Mode::Blocking)
        };

        for args in [&["list"][..], &["status"], &["status", "system"]] {
            let Response::Listed(devices) = run(args).unwrap() else {
                panic!("expected system setting")
            };
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0].id, "system");
        }
        for command in ["status", "switch", "on", "off"] {
            assert_eq!(
                run(&[command, "internal"]).err().unwrap().kind(),
                io::ErrorKind::NotFound
            );
        }
        assert_eq!(setting.transactions.get(), 0);
        for (args, expected) in [
            (&["on"][..], true),
            (&["switch", "system"], false),
            (&["switch", "--all"], true),
        ] {
            let Response::Updated(result) = run(args).unwrap() else {
                panic!("expected update")
            };
            assert_eq!(result, ApplyResult::Applied(expected));
        }
        assert_eq!(setting.transactions.get(), 3);

        setting.live.replace(Mapping::Unknown("unavailable".into()));
        assert!(run(&["switch"]).is_err());
        assert!(matches!(*setting.live.borrow(), Mapping::Unknown(_)));
    }

    #[test]
    fn explicit_sets_and_toggles_preserve_custom_assignments() {
        let setting = Setting {
            live: RefCell::new(Mapping::Custom),
            transactions: Cell::new(0),
        };
        let backend = SystemWide(&setting);
        for action in [Action::Set(true), Action::Set(false), Action::Switch] {
            assert!(backend.update(Target::All, action).is_err());
            assert_eq!(*setting.live.borrow(), Mapping::Custom);
        }
    }
}
