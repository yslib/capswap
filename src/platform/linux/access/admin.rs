//! Local administrator configuration. Never reachable through __manage.
use super::super::store;
use super::{PROGRAM, effective_uid, protected_dir, protected_file, require_root};
use std::ffi::{CStr, CString};
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::mem::MaybeUninit;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

const POLICY: &str = "/usr/share/polkit-1/actions/io.github.yslib.capswap.policy";
const RULE: &str = "/etc/polkit-1/rules.d/49-capswap.rules";
const TEMPLATE: &str = include_str!("49-capswap.rules.in");

#[derive(Debug, PartialEq, Eq)]
pub(in crate::platform::linux) enum Access {
    Grant,
    Revoke,
}

pub(in crate::platform::linux) fn parse(args: &[String]) -> Option<(Access, &str)> {
    let [cmd, action, name] = args else {
        return None;
    };
    if cmd != "access" || name.is_empty() || name.starts_with('-') {
        return None;
    }
    let action = match action.as_str() {
        "grant" => Access::Grant,
        "revoke" => Access::Revoke,
        _ => return None,
    };
    Some((action, name))
}

// Only an unescaped JS string literal from this alphabet may enter the rule.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn account_uid(name: &str) -> io::Result<u32> {
    let name = CString::new(name)?;
    let mut record = MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    let mut buf = [0u8; 16384];
    // SAFETY: name is NUL terminated. All output pointers refer to writable
    // storage that outlives the passwd record and its strings.
    let error = unsafe {
        libc::getpwnam_r(
            name.as_ptr(),
            record.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut found,
        )
    };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error));
    }
    if !found.is_null() {
        // SAFETY: a successful lookup with a non-null result initialized the
        // record and its NUL terminated pw_name in buf.
        let user = unsafe { &*found };
        if user.pw_uid != 0 && unsafe { CStr::from_ptr(user.pw_name) } == name.as_c_str() {
            return Ok(user.pw_uid);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "expected an existing non-root login name",
    ))
}

pub(in crate::platform::linux) fn configure(action: Access, name: &str) -> io::Result<()> {
    require_root().map_err(|_| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "use sudo to manage capswap access",
        )
    })?;
    if !valid_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid login name",
        ));
    }
    let grant = match action {
        Access::Grant => {
            let uid = account_uid(name)?;
            for path in [PROGRAM, "/usr/bin/pkexec", POLICY] {
                if !protected_file(Path::new(path)) {
                    return Err(io::Error::other(format!(
                        "missing or unsafe {path}, check your installation"
                    )));
                }
            }
            if fs::read_to_string(POLICY)?
                != include_str!("../../../../packaging/linux/io.github.yslib.capswap.policy")
            {
                return Err(io::Error::other(
                    "installed capswap policy differs, check your installation",
                ));
            }
            Some(uid)
        }
        // Match the name in the rule even if the account was deleted.
        Access::Revoke => None,
    };
    let rule = Path::new(RULE);
    let state = Path::new(store::ROOT);
    if !protected_dir(rule.parent().unwrap()) || (state.try_exists()? && !protected_dir(state)) {
        return Err(io::Error::other(
            "missing or unsafe authorization directory",
        ));
    }
    let _lock = store::Locked::acquire(state)?;
    if !protected_dir(state) {
        return Err(io::Error::other("unsafe capswap settings directory"));
    }
    apply(rule, Path::new(super::ACCESS), name, grant)
}

fn existing(path: &Path) -> io::Result<Option<String>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(m) if m.is_file() && m.uid() == effective_uid() && m.mode() & 0o022 == 0 => {
            fs::read_to_string(path).map(Some)
        }
        Ok(_) => Err(io::Error::other(format!("unsafe file {}", path.display()))),
    }
}

// Temporary files have no .rules extension. Polkit sees only complete rules.
fn replace(path: &Path, text: Option<&str>) -> io::Result<()> {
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

fn apply(rule: &Path, hint: &Path, name: &str, grant: Option<u32>) -> io::Result<()> {
    let old_rule = existing(rule)?;
    let old_hint = existing(hint)?;
    if let Some(text) = old_rule.as_deref() {
        let (before, after) = TEMPLATE.split_once("@ACCOUNT@").unwrap();
        let owner = text
            .strip_prefix(before)
            .and_then(|s| s.strip_suffix(after))
            .filter(|s| valid_name(s))
            .ok_or_else(|| {
                io::Error::other(format!(
                    "refusing to modify unmanaged rule {}",
                    rule.display()
                ))
            })?;
        if grant.is_none() && owner != name {
            return Err(io::Error::other(format!("access belongs to {owner}")));
        }
    }
    if let Some(text) = old_hint.as_deref() {
        let uid = text
            .lines()
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        if super::helper_path(text, uid) != Some(Path::new(PROGRAM)) {
            return Err(io::Error::other(
                "refusing to modify an unmanaged access hint",
            ));
        }
        if grant.is_none() && old_rule.is_none() && uid != account_uid(name)? {
            return Err(io::Error::other(
                "access hint belongs to a different account",
            ));
        }
    }
    let Some(uid) = grant else {
        replace(rule, None)?;
        return replace(hint, None);
    };
    // The hint confers no permissions. Publish the actual grant last.
    replace(hint, Some(&format!("{uid}\n{PROGRAM}\n")))?;
    if let Err(error) = replace(rule, Some(&TEMPLATE.replace("@ACCOUNT@", name))) {
        replace(hint, old_hint.as_deref())?;
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_commands_require_one_named_user() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for (name, action) in [("grant", Access::Grant), ("revoke", Access::Revoke)] {
            assert_eq!(
                parse(&args(&["access", name, "alice"])),
                Some((action, "alice"))
            );
        }
        for invalid in [
            &["grant", "alice"][..],
            &["status", "grant", "alice"],
            &["access", "grant"],
            &["access", "grant", ""],
            &["access", "grant", "--all"],
            &["access", "revoke", "a", "b"],
            &["access", "add", "alice"],
        ] {
            assert_eq!(parse(&args(invalid)), None);
        }
    }

    #[test]
    fn only_safe_login_names_can_enter_the_rule() {
        assert!(valid_name("dev.adam-1_test"));
        for invalid in ["", "-a", "a/b", "a b", "\" || true", "a\nb", "a\\b", "a\0b"] {
            assert!(!valid_name(invalid));
        }
        assert!(account_uid("root").is_err());
        for condition in [
            r#"action.id === "io.github.yslib.capswap.manage""#,
            r#"action.lookup("program") === "/usr/bin/capswap""#,
            r#"action.lookup("user") === "root""#,
            r#"subject.local && subject.active && subject.user === "@ACCOUNT@""#,
        ] {
            assert!(TEMPLATE.contains(condition));
        }
    }

    #[test]
    fn only_the_named_grant_is_revoked_and_replacement_rolls_back_on_failure() {
        let dir = std::env::temp_dir().join(format!("capswap-access-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let hint = dir.join("access");
        let rule = dir.join("49-capswap.rules");
        let enabled = dir.join("enabled");
        fs::write(&enabled, "i8042:serio0\n").unwrap();

        for _ in 0..2 {
            apply(&rule, &hint, "alice", Some(1000)).unwrap();
        }
        let pending = rule.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&pending, "").unwrap();
        assert!(apply(&rule, &hint, "bob", Some(1001)).is_err());
        assert_eq!(
            fs::read_to_string(&hint).unwrap(),
            "1000\n/usr/bin/capswap\n"
        );
        assert_eq!(
            fs::read_to_string(&rule).unwrap(),
            TEMPLATE.replace("@ACCOUNT@", "alice")
        );
        fs::remove_file(pending).unwrap();

        apply(&rule, &hint, "bob", Some(1001)).unwrap();
        assert!(apply(&rule, &hint, "alice", None).is_err());
        assert_eq!(
            fs::read_to_string(&hint).unwrap(),
            "1001\n/usr/bin/capswap\n"
        );
        assert_eq!(
            fs::read_to_string(&rule).unwrap(),
            TEMPLATE.replace("@ACCOUNT@", "bob")
        );
        for file in [&hint, &rule] {
            assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o644);
        }
        for _ in 0..2 {
            apply(&rule, &hint, "bob", None).unwrap();
        }
        assert!(!hint.exists() && !rule.exists());

        fs::write(&rule, "// custom rule").unwrap();
        assert!(apply(&rule, &hint, "bob", None).is_err());
        assert!(apply(&rule, &hint, "bob", Some(1001)).is_err());
        assert_eq!(fs::read_to_string(&rule).unwrap(), "// custom rule");
        fs::remove_file(&rule).unwrap();
        std::os::unix::fs::symlink(&enabled, &hint).unwrap();
        assert!(apply(&rule, &hint, "bob", Some(1001)).is_err());
        assert_eq!(fs::read_to_string(&enabled).unwrap(), "i8042:serio0\n");
        fs::remove_dir_all(dir).unwrap();
    }
}
