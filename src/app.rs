//! Operations shared by both frontends. Only an authorized local execution
//! reaches the backend. In particular, a delegated switch is never replayed.
use crate::model::{
    ApplyResult, Authorization, Backend, Dispatch, Keyboard, LinkingCapability, Mapping, Mode,
    Operation, Verification, select_unique,
};
use std::io;

pub(crate) enum Response {
    Delegated,
    Listed(Vec<Keyboard>),
    Updated(ApplyResult),
}

pub(crate) enum Snapshot {
    Verifying,
    Ready {
        devices: Vec<Keyboard>,
        offer_verification: bool,
    },
}

pub(crate) struct Application<B, A> {
    backend: B,
    authorization: A,
}

impl<B: Backend, A: Authorization> Application<B, A> {
    pub fn new(backend: B, authorization: A) -> Self {
        Self {
            backend,
            authorization,
        }
    }

    pub fn execute(&mut self, op: Operation<'_>, mode: Mode) -> io::Result<Response> {
        match self.authorization.delegate(op, mode)? {
            Dispatch::Delegated => Ok(Response::Delegated),
            Dispatch::Updated(result) => Ok(Response::Updated(result)),
            Dispatch::Local => self.local(op),
        }
    }

    /// Also used by a restricted helper after it validates the request.
    pub fn local(&self, op: Operation<'_>) -> io::Result<Response> {
        match op {
            Operation::List(selector) => {
                let mut devices = self.backend.keyboards()?;
                if let Some(selector) = selector {
                    let device = select_unique(
                        devices
                            .into_iter()
                            .filter(|k| self.backend.matches(&k.id, selector)),
                    )?;
                    devices = vec![device];
                }
                Ok(Response::Listed(devices))
            }
            Operation::Update(action, target) => {
                self.backend.update(target, action).map(Response::Updated)
            }
        }
    }

    pub fn link_capability(&self) -> LinkingCapability {
        self.backend.link_capability()
    }

    pub fn warning(&self) -> Option<&'static str> {
        self.backend.warning()
    }

    pub fn panel_opened(&mut self) {
        self.authorization.panel_opened();
    }

    pub fn verify(&mut self) -> io::Result<()> {
        self.authorization.verify()
    }

    /// Finish the write separately so that a later read error cannot undo it.
    pub fn pending(&mut self) -> io::Result<bool> {
        self.authorization.pending()
    }

    /// The tray must finish any pending write before requesting a fresh snapshot.
    pub fn snapshot(&mut self) -> io::Result<Snapshot> {
        let (devices, can_verify) = match self.authorization.verification()? {
            Verification::Waiting => return Ok(Snapshot::Verifying),
            Verification::Local { can_verify } => (self.backend.keyboards()?, can_verify),
            Verification::Live(devices) => (devices, false),
        };
        let offer_verification = can_verify
            && devices
                .iter()
                .any(|k| matches!(k.mapping, Mapping::Unknown(_)));
        Ok(Snapshot::Ready {
            devices,
            offer_verification,
        })
    }

    #[cfg(test)]
    pub fn authorization_mut(&mut self) -> &mut A {
        &mut self.authorization
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Target, WriteAccess};
    use std::cell::Cell;

    #[derive(Default)]
    struct System {
        writes: Cell<u32>,
    }

    impl Backend for System {
        fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
            Ok(["first", "second"]
                .map(|id| Keyboard {
                    id: id.into(),
                    instance: id.into(),
                    name: "Keyboard".into(),
                    configured: Some(false),
                    mapping: Mapping::Normal,
                    ambiguous: false,
                    access: WriteAccess::Writable,
                    restart_required: false,
                })
                .into())
        }

        fn update(&self, target: Target<'_>, action: Action) -> io::Result<ApplyResult> {
            assert_eq!((target, action), (Target::Id("second"), Action::Switch));
            self.writes.set(self.writes.get() + 1);
            Ok(ApplyResult::RestartRequired(true))
        }
    }

    struct Gate(Option<Dispatch>);

    impl Authorization for Gate {
        fn delegate(&mut self, _: Operation<'_>, mode: Mode) -> io::Result<Dispatch> {
            assert_eq!(mode, Mode::Blocking);
            self.0.ok_or(io::ErrorKind::PermissionDenied.into())
        }
    }

    #[test]
    fn only_a_local_decision_runs_the_switch() {
        let mut app = Application::new(System::default(), Gate(None));
        let op = Operation::Update(Action::Switch, Target::Id("second"));
        assert!(app.execute(op, Mode::Blocking).is_err());
        app.authorization = Gate(Some(Dispatch::Delegated));
        assert!(matches!(
            app.execute(op, Mode::Blocking),
            Ok(Response::Delegated)
        ));
        assert_eq!(app.backend.writes.get(), 0);

        app.authorization = Gate(Some(Dispatch::Updated(ApplyResult::RestartRequired(false))));
        assert!(matches!(
            app.execute(op, Mode::Blocking),
            Ok(Response::Updated(ApplyResult::RestartRequired(false)))
        ));
        assert_eq!(app.backend.writes.get(), 0);

        app.authorization = Gate(Some(Dispatch::Local));
        assert!(matches!(
            app.execute(op, Mode::Blocking),
            Ok(Response::Updated(ApplyResult::RestartRequired(true)))
        ));
        assert_eq!(app.backend.writes.get(), 1);
    }

    #[test]
    fn a_restricted_read_selects_by_id_without_delegating_again() {
        let app = Application::new(System::default(), Gate(None));
        let Response::Listed(devices) = app.local(Operation::List(Some("second"))).unwrap() else {
            panic!("expected a keyboard listing");
        };
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "second");
        assert!(app.local(Operation::List(Some("missing"))).is_err());
    }
}
