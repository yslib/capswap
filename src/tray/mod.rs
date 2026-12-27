//! State and user intent only. Renderers never see an evdev path or a process.
mod appindicator;

use crate::model::{Authorization, Backend, Keyboard, Mapping, Verification};
use std::io;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    id: String,
    label: String,
    /// None renders as plain text. Never draw an unchecked switch for an
    /// unreadable, partially applied or unrelated mapping.
    checked: Option<bool>,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Menu {
    rows: Vec<Row>,
    notice: String,
    offer_verification: bool,
}

enum Event {
    Refresh,
    Toggle(usize),
    Verify,
    Quit,
}

/// Native and toolkit-based views can each own their own event loop.
trait View {
    fn render(&mut self, menu: &Menu);
    fn wait(&mut self, menu: &Menu) -> Event;
}

fn rows(devices: &[Keyboard]) -> Vec<Row> {
    devices
        .iter()
        .map(|keyboard| {
            let mut label = keyboard.name.clone();
            if devices.iter().filter(|d| d.name == keyboard.name).count() > 1 {
                label.push_str(&format!(" · {}", keyboard.id));
            }
            let checked = match keyboard.mapping {
                _ if keyboard.ambiguous => None,
                Mapping::Normal => Some(false),
                Mapping::Swapped => Some(true),
                _ => None,
            };
            let note = match keyboard.mapping {
                _ if keyboard.ambiguous => "ambiguous ID",
                Mapping::Custom => "custom mapping",
                Mapping::Mixed => "mixed",
                Mapping::Unknown => "unverified",
                _ if checked != Some(keyboard.configured) => "differs from saved",
                _ => "",
            };
            if !note.is_empty() {
                label.push_str(&format!(" ({note})"));
            }
            Row {
                id: keyboard.id.clone(),
                label,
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
    fn refresh(&mut self) -> io::Result<Menu> {
        if self.authorization.pending()? {
            return Ok(Menu::notice("Waiting for the keyboard change…"));
        }
        let (devices, local) = match self.authorization.verification()? {
            Verification::Local => (self.system.keyboards()?, true),
            Verification::Waiting => return Ok(Menu::notice("Verifying live keyboard state…")),
            Verification::Live(devices) => (devices, false),
        };
        if devices.is_empty() {
            return Ok(Menu::notice("No keyboards detected"));
        }
        Ok(Menu {
            rows: rows(&devices),
            notice: self.system.warning().unwrap_or_default().to_owned(),
            offer_verification: local && devices.iter().any(|k| k.mapping == Mapping::Unknown),
        })
    }

    fn respond(&mut self, menu: &Menu, event: Event) -> io::Result<()> {
        match event {
            Event::Verify if menu.offer_verification => self.authorization.verify(),
            Event::Toggle(index) => {
                if let Some(row) = menu.rows.get(index)
                    && let Some(value) = row.checked
                {
                    self.authorization.start(&row.id, !value)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn show(&mut self, view: &mut impl View) {
        let mut previous = None;
        let mut error = None;
        loop {
            let now = Instant::now();
            let mut menu = self.refresh().unwrap_or_else(|e| {
                error = Some((now, e.to_string()));
                Menu::default()
            });
            if let Some((time, message)) = &error
                && now.duration_since(*time) < Duration::from_secs(12)
            {
                menu.notice.clone_from(message);
            }
            if previous.as_ref() != Some(&menu) {
                view.render(&menu);
            }
            let event = view.wait(&menu);
            if matches!(event, Event::Quit) {
                return;
            }
            if !matches!(event, Event::Refresh) {
                error = self
                    .respond(&menu, event)
                    .err()
                    .map(|e| (Instant::now(), e.to_string()));
            }
            previous = Some(menu);
        }
    }
}

impl Menu {
    fn notice(text: &str) -> Self {
        Self {
            notice: text.to_owned(),
            ..Self::default()
        }
    }
}

pub(crate) fn run(system: impl Backend, authorization: impl Authorization) -> io::Result<()> {
    let mut view = appindicator::Tray::new()?;
    Presenter {
        system,
        authorization,
    }
    .show(&mut view);
    Ok(())
}

#[cfg(test)]
mod tests;
