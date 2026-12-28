//! File primitives shared by the udev and polkit adapters. No application database.
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

// Neither an installed tool nor any ancestor may be user-controlled.
pub(super) fn protected_dir(path: &Path) -> bool {
    path.ancestors().all(|part| {
        part.symlink_metadata()
            .is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.is_dir())
    })
}

pub(super) fn protected_file(path: &Path) -> bool {
    path.parent().is_some_and(protected_dir)
        && path
            .symlink_metadata()
            .is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.is_file())
}

/// Lock the directory inode so atomic file replacements cannot invalidate the lock.
pub(super) fn lock_dir(dir: &Path) -> io::Result<File> {
    if !dir.parent().is_some_and(protected_dir) {
        return Err(io::Error::other(format!(
            "unsafe parent of {}",
            dir.display()
        )));
    }
    match fs::DirBuilder::new().mode(0o755).create(dir) {
        Ok(()) => fs::set_permissions(dir, Permissions::from_mode(0o755))?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    if !protected_dir(dir) {
        return Err(io::Error::other(format!(
            "unsafe directory {}",
            dir.display()
        )));
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    file.lock()?;
    Ok(file)
}

pub(super) fn existing(path: &Path, owner: u32) -> io::Result<Option<String>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(m) if m.is_file() && m.uid() == owner && m.mode() & 0o022 == 0 => {
            fs::read_to_string(path).map(Some)
        }
        Ok(_) => Err(io::Error::other(format!("unsafe file {}", path.display()))),
    }
}

// Temporary files have no .rules extension. Polkit and udev see only complete rules.
pub(super) fn replace(path: &Path, text: Option<&str>) -> io::Result<()> {
    let Some(text) = text else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    };
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.set_permissions(Permissions::from_mode(0o644))?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
