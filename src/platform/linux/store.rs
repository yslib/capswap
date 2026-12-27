//! A sorted set of enabled keyboard IDs. Writers and udev callbacks lock the
//! directory, not the state file, so replacing the file preserves the lock.
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

pub(super) type Enabled = BTreeSet<String>;
pub(super) const ROOT: &str = "/etc/capswap";
const FILE: &str = "enabled";

pub(super) fn read(dir: &Path) -> io::Result<Enabled> {
    let text = match fs::read_to_string(dir.join(FILE)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Enabled::new()),
        other => other?,
    };
    let mut ids = Enabled::new();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        if !line
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid capswap state file",
            ));
        }
        ids.insert(line.to_owned());
    }
    Ok(ids)
}

pub(super) struct Locked<'a> {
    dir: &'a Path,
    lock: File,
}

impl<'a> Locked<'a> {
    pub fn acquire(dir: &'a Path) -> io::Result<Self> {
        match fs::create_dir(dir) {
            Ok(()) => fs::set_permissions(dir, Permissions::from_mode(0o755))?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let lock = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(dir)?;
        lock.lock()?;
        Ok(Self { dir, lock })
    }

    pub fn read(&self) -> io::Result<Enabled> {
        read(self.dir)
    }

    pub fn save(&self, ids: &Enabled) -> io::Result<()> {
        let tmp = self.dir.join(".enabled.new");
        // A crashed writer may leave its staging file behind.
        match fs::remove_file(&tmp) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        for id in ids {
            writeln!(file, "{id}")?;
        }
        file.set_permissions(Permissions::from_mode(0o644))?;
        file.sync_all()?;
        fs::rename(tmp, self.dir.join(FILE))?;
        // After rename the new state is visible. A directory sync failure
        // cannot be treated as a failed commit and rolled back in evdev.
        if let Err(e) = self.lock.sync_all() {
            eprintln!("capswap: state saved, unable to sync directory: {e}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_see_whole_snapshots_and_writers_exclude_each_other() {
        let dir = std::env::temp_dir().join(format!("capswap-lock-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let writer = Locked::acquire(&dir).unwrap();
        assert!(File::open(&dir).unwrap().try_lock().is_err());
        let mut ids = writer.read().unwrap();
        assert!(ids.is_empty());
        ids.insert("i8042:serio0".to_string());
        writer.save(&ids).unwrap();
        fs::write(dir.join(".enabled.new"), "stale").unwrap();
        assert_eq!(read(&dir).unwrap(), ids);
        writer.save(&Enabled::new()).unwrap();
        assert!(read(&dir).unwrap().is_empty());
        fs::write(dir.join(FILE), "a malformed record").unwrap();
        assert!(writer.read().is_err());
        drop(writer);
        fs::remove_dir_all(dir).unwrap();
    }
}
