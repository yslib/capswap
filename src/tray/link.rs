//! Linking is a tray-session constraint. Only newly observed instances follow it.
use super::Row;
use std::time::{Duration, Instant};

// Allow a few one-second polls for the OS to restore a newly attached keyboard.
// After that, treat changes as external edits even if the saved value differs.
const RESTORE_WINDOW: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Session {
    pub choosing: bool,
    pub expanded: bool,
    pub target: Option<bool>,
    pending: Option<(bool, Vec<Attachment>)>,
    seen: Vec<Attachment>,
}

struct Attachment {
    id: String,
    instance: String,
    restore_until: Option<Instant>,
}

impl Attachment {
    fn new(row: &Row) -> Self {
        Self {
            id: row.id.clone(),
            instance: row.instance.clone(),
            restore_until: None,
        }
    }

    fn matches(&self, row: &Row) -> bool {
        self.id == row.id && self.instance == row.instance
    }
}

impl Session {
    pub fn start(&mut self, target: bool, rows: &[Row]) {
        self.choosing = false;
        self.target = Some(target);
        self.seen = rows.iter().map(Attachment::new).collect();
    }

    pub fn submitted(&mut self, target: bool, rows: &[Row]) {
        // Record the attachments at submission. Devices arriving while the
        // helper runs must still be eligible once the batch finishes.
        self.pending = Some((target, rows.iter().map(Attachment::new).collect()));
    }

    pub fn finish_pending(&mut self, success: bool) {
        if let Some((target, seen)) = self.pending.take()
            && success
        {
            self.target = Some(target);
            self.seen = seen;
        }
    }

    /// Dispatch at most one write per poll. Mark it consumed before attempting
    /// it, so failures and stale readbacks never start a retry loop.
    pub fn arrival<'a>(&mut self, rows: &'a [Row], now: Instant) -> Option<(&'a str, bool)> {
        let target = self.target?;
        self.seen.retain(|a| rows.iter().any(|row| a.matches(row)));
        for row in rows.iter().filter(|row| row.editable()) {
            if let Some(attachment) = self.seen.iter_mut().find(|a| a.matches(row)) {
                let Some(until) = attachment.restore_until else {
                    continue;
                };
                if now >= until || row.configured != Some(!target) {
                    attachment.restore_until = None;
                    continue;
                }
                if row.checked != Some(target) {
                    attachment.restore_until = None;
                    return Some((&row.id, target));
                }
            } else {
                let mut attachment = Attachment::new(row);
                if row.checked == Some(target) && row.configured == Some(!target) {
                    attachment.restore_until = Some(now + RESTORE_WINDOW);
                }
                self.seen.push(attachment);
                if row.checked != Some(target) {
                    return Some((&row.id, target));
                }
            }
        }
        None
    }
}

pub(super) fn common(rows: &[Row]) -> Option<bool> {
    let first = rows.first()?.checked?;
    rows.iter()
        .all(|row| row.checked == Some(first))
        .then_some(first)
}

#[derive(PartialEq, Eq, Debug)]
pub(super) struct Group {
    pub checked: Option<bool>,
    pub detail: String,
    pub read_only: bool,
    pub retry: Option<bool>,
    pub expanded: bool,
    pub show_details_button: bool,
}

impl Group {
    /// The group switch always reflects unanimous readback. An unknown or
    /// mixed result has no switch, even when the target itself is known.
    pub fn new(rows: &[Row], target: Option<bool>, expanded: bool) -> Self {
        // A single native setting has no physical detail rows to expand.
        // Show its diagnostic on the group itself, even without a live value.
        if let (None, [row]) = (target, rows) {
            return Self {
                checked: row.checked,
                detail: if row.detail.is_empty() {
                    "System-wide setting".into()
                } else {
                    row.detail.clone()
                },
                read_only: row.read_only,
                retry: None,
                expanded: false,
                show_details_button: false,
            };
        }
        let checked = common(rows);
        let blocked = rows.iter().find(|r| r.read_only);
        let divergent = target.filter(|&value| !rows.is_empty() && Some(value) != checked);
        let detail = if let Some(row) = blocked {
            row.detail.clone()
        } else if let Some(value) = divergent {
            let confirmed = rows.iter().filter(|r| r.checked == Some(value)).count();
            format!(
                "Target {} · {confirmed}/{} confirmed",
                state(value),
                rows.len()
            )
        } else {
            match target {
                Some(value) if rows.is_empty() => {
                    format!("Target {} · Waiting for a keyboard", state(value))
                }
                Some(_) => "New keyboards follow while Capswap is running".into(),
                None => "System-wide setting".into(),
            }
        };
        Self {
            checked,
            detail,
            read_only: blocked.is_some(),
            retry: divergent.filter(|_| rows.iter().all(Row::editable)),
            expanded: expanded || divergent.is_some() || checked.is_none(),
            show_details_button: target.is_some() && divergent.is_none() && checked.is_some(),
        }
    }
}

pub(super) fn state(enabled: bool) -> &'static str {
    if enabled { "on" } else { "off" }
}
