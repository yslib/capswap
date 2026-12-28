//! The presenter translates verified live state and user intent for the tray.
mod slint_view;

use crate::model::{Authorization, Backend, Keyboard, Mapping, Verification};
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

/// Last displayed snapshot and any transient error.
#[derive(Default)]
struct Session {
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
                _ if checked != Some(keyboard.configured) => "differs from saved",
                _ => "",
            };
            let detail = match (duplicate, note.is_empty()) {
                (true, false) => format!("{} · {note}", keyboard.id),
                (true, true) => keyboard.id.clone(),
                (false, _) => note.to_owned(),
            };
            Row {
                id: keyboard.id.clone(),
                label: keyboard.name.clone(),
                detail,
                checked,
            }
        })
        .collect()
}

struct Presenter<B, A> {
    system: B,
    authorization: A,
}

impl<B: Backend, A: Authorization> Presenter<B, A> {
    fn refresh(&mut self) -> io::Result<Panel> {
        if self.authorization.pending()? {
            return Ok(Panel::notice("Waiting for the keyboard change…"));
        }
        let (devices, local) = match self.authorization.verification()? {
            Verification::Local => (self.system.keyboards()?, true),
            Verification::Waiting => return Ok(Panel::notice("Verifying live keyboard state…")),
            Verification::Live(devices) => (devices, false),
        };
        if devices.is_empty() {
            return Ok(Panel::notice("No keyboards detected"));
        }
        Ok(Panel {
            rows: rows(&devices),
            notice: self.system.warning().unwrap_or_default().to_owned(),
            offer_verification: local
                && devices
                    .iter()
                    .any(|k| matches!(k.mapping, Mapping::Unknown(_))),
        })
    }

    fn respond(&mut self, panel: &Panel, event: Event) -> io::Result<()> {
        match event {
            Event::Open => {
                self.authorization.panel_opened();
                Ok(())
            }
            Event::Verify if panel.offer_verification => self.authorization.verify(),
            Event::Toggle(id) => {
                if let Some(row) = panel.rows.iter().find(|row| row.id == id)
                    && let Some(value) = row.checked
                {
                    self.authorization.start(&row.id, !value)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Apply one event to the last displayed snapshot, then read back the result.
    /// Only a changed snapshot requires a redraw.
    fn step(&mut self, session: &mut Session, event: Event) -> bool {
        let now = Instant::now();
        if !matches!(event, Event::Refresh) {
            session.error = self
                .respond(&session.panel, event)
                .err()
                .map(|e| (now, e.to_string()));
        }
        let mut panel = self.refresh().unwrap_or_else(|e| {
            session.error = Some((now, e.to_string()));
            Panel::default()
        });
        if let Some((time, message)) = &session.error
            && (panel.offer_verification || now.duration_since(*time) < Duration::from_secs(12))
        {
            panel.notice.clone_from(message);
        }
        if panel == session.panel {
            return false;
        }
        session.panel = panel;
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
    system: impl Backend + 'static,
    authorization: impl Authorization + 'static,
) -> io::Result<()> {
    slint_view::run(Presenter {
        system,
        authorization,
    })
}

#[cfg(test)]
mod tests;
