//! Linking is a tray-session constraint. Device preferences and pre-link
//! values never enter this state. Only newly observed instances follow it.
use super::Row;

#[derive(Default)]
pub(super) struct Session {
    pub choosing: bool,
    pub expanded: bool,
    pub target: Option<bool>,
    /// Commit a requested target only after the helper has exited successfully.
    pub pending: Option<bool>,
    seen: Vec<(String, String)>,
}

fn identity(row: &Row) -> (String, String) {
    (row.id.clone(), row.instance.clone())
}

impl Session {
    pub fn start(&mut self, target: bool, rows: &[Row]) {
        self.choosing = false;
        self.target = Some(target);
        self.seen = rows.iter().map(identity).collect();
    }

    pub fn submitted(&mut self, target: bool, rows: &[Row]) {
        // A stale first readback from an existing keyboard is not a hotplug.
        self.pending = Some(target);
        self.seen = rows.iter().map(identity).collect();
    }

    /// A poll can contain several arrivals. Dispatch at most one write per
    /// poll and consume it before launching the helper, even if it fails.
    pub fn arrival<'a>(&mut self, rows: &'a [Row]) -> Option<(&'a str, bool)> {
        let target = self.target?;
        self.seen.retain(|(id, instance)| {
            rows.iter()
                .any(|row| row.id == *id && row.instance == *instance)
        });
        for row in rows {
            if !row.editable()
                || self
                    .seen
                    .iter()
                    .any(|(id, instance)| row.id == *id && row.instance == *instance)
            {
                continue;
            }
            self.seen.push(identity(row));
            if row.checked != Some(target) {
                return Some((&row.id, target));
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
    pub restart_required: bool,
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
                restart_required: row.restart_required,
                retry: None,
                expanded: false,
                show_details_button: false,
            };
        }
        let checked = common(rows);
        let restart = rows.iter().find(|r| r.restart_required);
        let divergent = target.filter(|&value| !rows.is_empty() && Some(value) != checked);
        let detail = if let Some(row) = restart {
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
            restart_required: restart.is_some(),
            retry: divergent.filter(|_| rows.iter().all(Row::editable)),
            expanded: expanded || divergent.is_some() || checked.is_none(),
            show_details_button: target.is_some() && divergent.is_none() && checked.is_some(),
        }
    }
}

pub(super) fn state(enabled: bool) -> &'static str {
    if enabled { "on" } else { "off" }
}
