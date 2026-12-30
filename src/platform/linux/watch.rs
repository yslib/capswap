//! Optional, read-only live status for desktops without evdev read access.
//! The authorized process accepts no input. Its only output is a bounded
//! snapshot of keyboard identities and keymaps. A closed pipe ends the loop.
use super::System;
use crate::model::{Backend, Keyboard, Mapping, WriteAccess};
use std::io::{self, BufRead, BufReader, Write};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

// Measured before querying devices, on the same boot clock in both processes.
// Even a delayed pipe read or suspend/resume cannot make an old result fresh.
fn boot_time() -> io::Result<Duration> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: time is valid writable storage for the synchronous clock query.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Duration::new(time.tv_sec as u64, time.tv_nsec as u32))
}

pub(crate) fn watch() -> io::Result<()> {
    loop {
        let start = boot_time()?.as_nanos();
        let keyboards = System.keyboards()?;
        writeln!(io::stdout().lock(), "{start}:{}", encode(&keyboards))?;
        thread::sleep(Duration::from_millis(750));
    }
}

// One newline-terminated record per snapshot. Names come from USB devices
// and must never be able to inject delimiters or extra rows.
fn encode(devices: &[Keyboard]) -> String {
    devices
        .iter()
        .map(|k| {
            let clean = |s: &str| s.replace(['\t', '\n', '\r', '|'], " ");
            let reason = match &k.mapping {
                Mapping::Unknown(error) => clean(error),
                _ => String::new(),
            };
            let mut row = format!(
                "{} {} {} {} {}|{}|{}",
                k.id,
                k.mapping.label(),
                match k.configured {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "unknown",
                },
                k.ambiguous,
                clean(&k.name),
                reason,
                clean(&k.instance),
            );
            if let WriteAccess::ReadOnly(reason) = &k.access {
                row.push('|');
                row.push_str(&clean(reason));
            }
            row
        })
        .collect::<Vec<_>>()
        .join("\t")
}

fn decode(line: &str) -> io::Result<Vec<Keyboard>> {
    fn invalid() -> io::Error {
        io::Error::other("invalid keyboard snapshot")
    }
    if line.is_empty() {
        return Ok(Vec::new());
    }
    line.split('\t')
        .map(|item| {
            // Older installed helpers sent names without a diagnostic suffix.
            let (item, reason) = item.split_once('|').unwrap_or((item, ""));
            let (reason, instance) = reason.split_once('|').unwrap_or((reason, ""));
            // Legacy helpers and writable keyboards omit the access suffix.
            let (instance, access) = match instance.split_once('|') {
                Some((instance, reason)) => (instance, WriteAccess::ReadOnly(reason.into())),
                None => (instance, WriteAccess::Writable),
            };
            let mut fields = item.splitn(5, ' ');
            let id = fields.next().ok_or_else(invalid)?.to_owned();
            let mapping = match fields.next() {
                Some("on") => Mapping::Swapped,
                Some("off") => Mapping::Normal,
                Some("custom") => Mapping::Custom,
                Some("mixed") => Mapping::Mixed,
                Some("unknown") => Mapping::Unknown(if reason.is_empty() {
                    "Cannot read keyboard mapping".into()
                } else {
                    reason.to_owned()
                }),
                _ => return Err(invalid()),
            };
            let configured = match fields.next() {
                Some("true") => Some(true),
                Some("false") => Some(false),
                Some("unknown") => None,
                _ => return Err(invalid()),
            };
            let ambiguous = fields
                .next()
                .ok_or_else(invalid)?
                .parse()
                .map_err(|_| invalid())?;
            let name = fields.next().ok_or_else(invalid)?.to_owned();
            Ok(Keyboard {
                instance: if instance.is_empty() {
                    id.clone()
                } else {
                    instance.into()
                },
                id,
                name,
                configured,
                mapping,
                ambiguous,
                access,
                restart_required: false,
            })
        })
        .collect()
}

type Report = io::Result<Option<(Duration, Vec<Keyboard>)>>;

fn report(line: &str) -> Report {
    let (time, rows) = line
        .split_once(':')
        .ok_or_else(|| io::Error::other("missing snapshot timestamp"))?;
    let nanos = time
        .parse()
        .map_err(|_| io::Error::other("invalid snapshot timestamp"))?;
    Ok(Some((Duration::from_nanos(nanos), decode(rows)?)))
}

// Keep one snapshot. An authorization dialog must never create a backlog of
// pre-change readings that could be displayed after a successful write.
pub(super) struct Watch {
    latest: Arc<Mutex<Report>>,
    after: Duration,
}

impl Watch {
    #[cfg(test)]
    pub(super) fn with_snapshot(rows: &str) -> Self {
        let line = format!("{}:{rows}", boot_time().unwrap().as_nanos());
        Self {
            latest: Arc::new(Mutex::new(report(&line))),
            after: Duration::ZERO,
        }
    }

    pub fn start(helper: Option<&std::path::Path>) -> io::Result<Self> {
        let mut child = super::access::pkexec(helper)?
            .arg("watch")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let pipe = child.stdout.take().expect("stdout configured as a pipe");
        let latest = Arc::new(Mutex::new(Ok(None)));
        let receiver = Arc::downgrade(&latest);
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines() {
                let Some(slot) = receiver.upgrade() else {
                    break;
                };
                *slot.lock().unwrap() = line.and_then(|line| report(&line));
            }
            let status = child.wait().ok().and_then(|s| s.code());
            if let Some(slot) = receiver.upgrade() {
                let reason = match status {
                    Some(126) => "Authorization cancelled",
                    Some(127) => {
                        "Keyboard access denied by polkit. Check your login session and installation."
                    }
                    _ => "Live verification stopped. Try verifying again.",
                };
                *slot.lock().unwrap() = Err(io::Error::other(reason));
            }
        });
        Ok(Self {
            latest,
            after: Duration::ZERO,
        })
    }

    pub fn poll(&self) -> io::Result<Option<Vec<Keyboard>>> {
        let slot = self.latest.lock().unwrap();
        match &*slot {
            Ok(Some((at, rows)))
                if *at > self.after
                    && boot_time()?.saturating_sub(*at) < Duration::from_secs(2) =>
            {
                Ok(Some(rows.clone()))
            }
            Ok(_) => Ok(None),
            Err(e) => Err(io::Error::other(e.to_string())),
        }
    }

    pub fn invalidate(&mut self) -> io::Result<()> {
        self.after = boot_time()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_round_trip_and_untrusted_names() {
        let mut row = Keyboard {
            id: "usb:a".into(),
            instance: "input37".into(),
            name: "Foo\nBar\tKeyboard".into(),
            mapping: Mapping::Swapped,
            configured: Some(false),
            ambiguous: false,
            access: WriteAccess::Writable,
            restart_required: false,
        };
        let output = encode(&[row.clone(), row.clone()]);
        row.name = "Foo Bar Keyboard".into();
        assert_eq!(decode(&output).unwrap(), [row.clone(), row.clone()]);
        row.access = WriteAccess::ReadOnly("cannot\tedit|native\nsetting".into());
        let snapshot = encode(std::slice::from_ref(&row));
        row.access = WriteAccess::ReadOnly("cannot edit native setting".into());
        assert_eq!(decode(&snapshot).unwrap(), [row]);
        let row = Keyboard {
            id: "usb:2".into(),
            instance: "input39".into(),
            name: "HHKB".into(),
            configured: None,
            mapping: Mapping::Unknown("event7 · Permission denied".into()),
            ambiguous: false,
            access: WriteAccess::Writable,
            restart_required: false,
        };
        let snapshot = encode(std::slice::from_ref(&row));
        assert_eq!(decode(&snapshot).unwrap(), [row]);
        assert!(decode("").unwrap().is_empty());
        assert!(decode("short").is_err());
    }

    #[test]
    fn expired_or_disconnected_stream_never_reports_old_values() {
        let mut watch = Watch {
            latest: Arc::new(Mutex::new(report("0:"))),
            after: Duration::ZERO,
        };
        assert!(watch.poll().unwrap().is_none());
        let old = format!("{}:a on true false one", boot_time().unwrap().as_nanos());
        *watch.latest.lock().unwrap() = report(&old);
        assert!(watch.poll().unwrap().is_some());
        watch.invalidate().unwrap();
        // A result from before the write can arrive *after* invalidation.
        *watch.latest.lock().unwrap() = report(&old);
        assert!(watch.poll().unwrap().is_none());
        *watch.latest.lock().unwrap() = Err(io::Error::other("closed"));
        watch.invalidate().unwrap();
        assert!(watch.poll().is_err());
    }
}
