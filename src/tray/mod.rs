//! The presenter translates verified live state and user intent for the tray.
mod link;
mod slint_view;

use crate::app::{Application, Response, Snapshot};
use crate::model::{
    Action, Authorization, Backend, Keyboard, LinkingCapability, Mapping, Mode, Operation, Target,
    WriteAccess,
};
use link::{Group, Session};
use std::io;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    id: String,
    instance: String,
    label: String,
    detail: String,
    /// None renders as plain text. Never draw an unchecked switch for an
    /// unreadable, partially applied or unrelated mapping.
    checked: Option<bool>,
    configured: Option<bool>,
    read_only: bool,
}

impl Row {
    fn editable(&self) -> bool {
        self.checked.is_some() && !self.read_only
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Panel {
    rows: Vec<Row>,
    notice: String,
    offer_verification: bool,
    /// Explicit target for a saved-only setting. Never render it as a live switch.
    save_for_restart: Option<bool>,
    switchable: bool,
    can_link: bool,
    choosing: bool,
    group: Option<Group>,
}

enum Event {
    Open,
    Refresh,
    Toggle(String),
    Verify,
    Link,
    Unlink,
    Cancel,
    Choose(bool),
    ToggleAll,
    SaveForRestart,
    Retry,
    Details,
}

struct Presenter<B, A> {
    app: Application<B, A>,
    panel: Panel,
    link: Session,
    error: Option<(Instant, String)>,
}

fn rows(devices: &[Keyboard]) -> Vec<Row> {
    devices
        .iter()
        .map(|keyboard| {
            let duplicate = devices.iter().filter(|d| d.name == keyboard.name).count() > 1;
            let checked = if keyboard.ambiguous {
                None
            } else {
                keyboard.mapping.swapped()
            };
            let mut notes = Vec::new();
            if duplicate {
                notes.push(keyboard.id.as_str());
            }
            match &keyboard.mapping {
                _ if keyboard.ambiguous => notes.push("ambiguous ID"),
                Mapping::Custom => notes.push("custom mapping"),
                Mapping::Mixed => notes.push("mixed"),
                Mapping::Unknown(reason) => {
                    if keyboard.access == WriteAccess::OnRestart
                        && let Some(on) = keyboard.configured
                    {
                        notes.push(if on {
                            "Saved on for next restart"
                        } else {
                            "Saved off for next restart"
                        });
                    }
                    notes.push(reason);
                }
                _ if !keyboard.restart_required
                    && keyboard.configured.is_some()
                    && checked != keyboard.configured =>
                {
                    notes.push("differs from saved");
                }
                _ => {}
            }
            if let WriteAccess::ReadOnly(reason) = &keyboard.access {
                notes.push(reason);
            }
            if keyboard.restart_required {
                notes.push(match keyboard.configured {
                    Some(true) => "Restart required to turn on",
                    Some(false) => "Restart required to turn off",
                    None => "Restart required",
                });
            }
            Row {
                id: keyboard.id.clone(),
                instance: keyboard.instance.clone(),
                label: keyboard.name.clone(),
                detail: notes.join(" · "),
                checked,
                configured: keyboard.configured,
                read_only: keyboard.restart_required || keyboard.access != WriteAccess::Writable,
            }
        })
        .collect()
}

impl<B: Backend, A: Authorization> Presenter<B, A> {
    fn new(app: Application<B, A>) -> Self {
        Self {
            app,
            panel: Panel::default(),
            link: Session::default(),
            error: None,
        }
    }

    fn refresh(&mut self) -> io::Result<Panel> {
        match self.app.pending() {
            Ok(true) => return Ok(Panel::notice("Waiting for the keyboard change…")),
            Ok(false) => self.link.finish_pending(true),
            Err(error) => {
                self.link.finish_pending(false);
                return Err(error);
            }
        }
        let (devices, offer_verification) = match self.app.snapshot()? {
            Snapshot::Verifying => return Ok(Panel::notice("Verifying live keyboard state…")),
            Snapshot::Ready {
                devices,
                offer_verification,
            } => (devices, offer_verification),
        };
        let rows = rows(&devices);
        let capability = self.app.link_capability();
        let save_for_restart = match devices.as_slice() {
            [device]
                if capability == LinkingCapability::LinkedOnly
                    && device.access == WriteAccess::OnRestart
                    && matches!(device.mapping, Mapping::Unknown(_))
                    && !device.ambiguous
                    && !device.restart_required =>
            {
                device.configured.map(|on| !on)
            }
            _ => None,
        };
        let switchable = capability == LinkingCapability::Switchable;
        let can_link = switchable && rows.iter().all(Row::editable);
        if !can_link || rows != self.panel.rows {
            // Never apply an unanswered choice to a different inventory.
            self.link.choosing = false;
        }
        if let Some((id, target)) = self.link.arrival(&rows, Instant::now()) {
            self.app.execute(
                Operation::Update(Action::Set(target), Target::Id(id)),
                Mode::Background,
            )?;
            return Ok(Panel::notice("Applying the linked setting…"));
        }
        let group = (self.link.target.is_some() || capability == LinkingCapability::LinkedOnly)
            .then(|| Group::new(&rows, self.link.target, self.link.expanded));
        let notice = if rows.is_empty() && group.is_none() && !self.link.choosing {
            "No keyboards detected"
        } else {
            self.app.warning().unwrap_or_default()
        };
        Ok(Panel {
            rows,
            notice: notice.to_owned(),
            offer_verification,
            save_for_restart,
            switchable,
            can_link,
            choosing: self.link.choosing,
            group,
        })
    }

    fn set_all(&mut self, target: bool) -> io::Result<()> {
        self.link.choosing = false;
        if self.panel.rows.is_empty() {
            self.link.start(target, &[]);
            return Ok(());
        }
        let response = self.app.execute(
            Operation::Update(Action::Set(target), Target::All),
            Mode::Background,
        )?;
        if self.panel.switchable {
            match response {
                Response::Delegated => self.link.submitted(target, &self.panel.rows),
                Response::Updated(_) => self.link.start(target, &self.panel.rows),
                Response::Listed(_) => unreachable!("update cannot return a listing"),
            }
        }
        Ok(())
    }

    fn respond(&mut self, event: Event) -> io::Result<()> {
        let panel = &self.panel;
        match event {
            Event::Open => self.app.panel_opened(),
            Event::Verify if panel.offer_verification => self.app.verify()?,
            Event::Unlink if panel.switchable => self.link = Session::default(),
            Event::Link if panel.can_link && panel.group.is_none() => {
                if let Some(target) = link::common(&panel.rows) {
                    self.link.start(target, &panel.rows);
                } else {
                    self.link.choosing = true;
                }
            }
            Event::Cancel => self.link.choosing = false,
            Event::Choose(target) if panel.choosing => self.set_all(target)?,
            Event::SaveForRestart => {
                if let Some(target) = panel.save_for_restart {
                    self.set_all(target)?;
                }
            }
            Event::Details if panel.group.is_some() => self.link.expanded = !self.link.expanded,
            Event::Retry => {
                if let Some(target) = panel.group.as_ref().and_then(|g| g.retry) {
                    self.set_all(target)?;
                }
            }
            Event::ToggleAll => {
                if let Some(group) = &panel.group
                    && !group.read_only
                    && let Some(value) = group.checked
                {
                    self.set_all(!value)?;
                }
            }
            Event::Toggle(id) if panel.group.is_none() && !panel.choosing => {
                if let Some(row) = panel.rows.iter().find(|row| row.id == id)
                    && row.editable()
                    && let Some(value) = row.checked
                {
                    let op = Operation::Update(Action::Set(!value), Target::Id(&row.id));
                    self.app.execute(op, Mode::Background)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Resolve the event against the last displayed snapshot, then read back.
    fn step(&mut self, event: Event) -> bool {
        let now = Instant::now();
        if !matches!(event, Event::Refresh) {
            self.error = self.respond(event).err().map(|e| (now, e.to_string()));
        }
        let mut panel = self.refresh().unwrap_or_else(|e| {
            self.error = Some((now, e.to_string()));
            Panel::default()
        });
        if let Some((time, message)) = &self.error
            && (panel.offer_verification || now.duration_since(*time) < Duration::from_secs(12))
        {
            panel.notice.clone_from(message);
        }
        if panel == self.panel {
            return false;
        }
        self.panel = panel;
        true
    }
}

impl Panel {
    fn notice(text: &str) -> Self {
        Self {
            notice: text.to_owned(),
            ..Self::default()
        }
    }
}

pub(crate) fn run(
    app: Application<impl Backend + 'static, impl Authorization + 'static>,
    tray_created: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    slint_view::run(Presenter::new(app), tray_created)
}

#[cfg(test)]
mod tests;
