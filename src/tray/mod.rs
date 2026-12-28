//! The presenter translates verified live state and user intent for the tray.
mod slint_view;

use crate::app::{Application, Snapshot};
use crate::model::{Action, Authorization, Backend, Keyboard, Mapping, Mode, Operation};
use std::io;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    id: String,
    label: String,
    detail: String,
    /// None renders as plain text. Never draw an unchecked switch for an
    /// unreadable, partially applied or unrelated mapping.
    checked: Option<bool>,
    restart_required: bool,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Panel {
    rows: Vec<Row>,
    notice: String,
    offer_verification: bool,
}

enum Event {
    Open,
    Refresh,
    Toggle(String),
    Verify,
}

struct Presenter<B, A> {
    app: Application<B, A>,
    panel: Panel,
    error: Option<(Instant, String)>,
}

fn rows(devices: &[Keyboard]) -> Vec<Row> {
    devices
        .iter()
        .map(|keyboard| {
            let duplicate = devices.iter().filter(|d| d.name == keyboard.name).count() > 1;
            let checked = match keyboard.mapping {
                _ if keyboard.ambiguous => None,
                Mapping::Normal => Some(false),
                Mapping::Swapped => Some(true),
                _ => None,
            };
            let note = match &keyboard.mapping {
                _ if keyboard.ambiguous => "ambiguous ID",
                Mapping::Custom => "custom mapping",
                Mapping::Mixed => "mixed",
                Mapping::Unknown(reason) => reason.as_str(),
                _ if keyboard.restart_required => "",
                _ if checked != Some(keyboard.configured) => "differs from saved",
                _ => "",
            };
            let mut detail = match (duplicate, note.is_empty()) {
                (true, false) => format!("{} · {note}", keyboard.id),
                (true, true) => keyboard.id.clone(),
                (false, _) => note.to_owned(),
            };
            if keyboard.restart_required {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push_str(if keyboard.configured {
                    "Restart required to turn on"
                } else {
                    "Restart required to turn off"
                });
            }
            Row {
                id: keyboard.id.clone(),
                label: keyboard.name.clone(),
                detail,
                checked,
                restart_required: keyboard.restart_required,
            }
        })
        .collect()
}

impl<B: Backend, A: Authorization> Presenter<B, A> {
    fn new(app: Application<B, A>) -> Self {
        Self {
            app,
            panel: Panel::default(),
            error: None,
        }
    }

    fn refresh(&mut self) -> io::Result<Panel> {
        Ok(match self.app.snapshot()? {
            Snapshot::Applying => Panel::notice("Waiting for the keyboard change…"),
            Snapshot::Verifying => Panel::notice("Verifying live keyboard state…"),
            Snapshot::Ready { devices, .. } if devices.is_empty() => {
                Panel::notice("No keyboards detected")
            }
            Snapshot::Ready {
                devices,
                offer_verification,
            } => Panel {
                rows: rows(&devices),
                notice: self.app.warning().unwrap_or_default().to_owned(),
                offer_verification,
            },
        })
    }

    fn respond(&mut self, event: Event) -> io::Result<()> {
        match event {
            Event::Open => self.app.panel_opened(),
            Event::Verify if self.panel.offer_verification => self.app.verify()?,
            Event::Toggle(id) => {
                if let Some(row) = self.panel.rows.iter().find(|row| row.id == id)
                    && !row.restart_required
                    && let Some(value) = row.checked
                {
                    let op = Operation::Update(Action::Set(!value), &row.id);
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
) -> io::Result<()> {
    slint_view::run(Presenter::new(app))
}

#[cfg(test)]
mod tests;
