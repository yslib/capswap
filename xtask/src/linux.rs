//! Shared Linux filesystem layout. No service reloads or account-specific files.
use crate::{cargo, root, run};
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub const TARGET: &str = env!("HOST_TARGET");

pub fn package_name(cli_only: bool) -> &'static str {
    if cli_only { "capswap-cli" } else { "capswap" }
}

pub fn stage(dest: &Path, cli_only: bool) -> io::Result<()> {
    let target = root().join("target").join(package_name(cli_only));
    let mut build = cargo();
    build
        .args([
            "build",
            "--locked",
            "--release",
            "--bin",
            "capswap",
            "--target",
            TARGET,
            "--target-dir",
        ])
        .arg(&target);
    if cli_only {
        build.arg("--no-default-features");
    }
    run(&mut build)?;
    let binary = target.join(TARGET).join("release/capswap");
    populate(dest, &binary, cli_only)?;
    println!("Staged {}", dest.display());
    Ok(())
}

fn populate(dest: &Path, binary: &Path, cli_only: bool) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    if !dest.symlink_metadata()?.is_dir() || fs::read_dir(dest)?.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "use an empty staging directory",
        ));
    }
    let usr = dest.join("usr");
    fs::create_dir(&usr)?;
    let install = |source: &Path, path: &str, mode| -> io::Result<()> {
        let output = usr.join(path);
        let parent = output.parent().unwrap();
        fs::create_dir_all(parent)?;
        // The builder's umask must not make installed paths private.
        for dir in parent.ancestors().take_while(|dir| dir.starts_with(&usr)) {
            fs::set_permissions(dir, Permissions::from_mode(0o755))?;
        }
        fs::copy(source, &output)?;
        fs::set_permissions(output, Permissions::from_mode(mode))
    };

    let data = root().join("packaging/linux");
    install(binary, "bin/capswap", 0o755)?;
    install(
        &root().join("LICENSE"),
        &format!("share/licenses/{}/LICENSE", package_name(cli_only)),
        0o644,
    )?;
    install(
        &data.join("90-capswap.rules"),
        "lib/udev/rules.d/90-capswap.rules",
        0o644,
    )?;
    install(
        &data.join("io.github.yslib.capswap.policy"),
        "share/polkit-1/actions/io.github.yslib.capswap.policy",
        0o644,
    )?;
    if !cli_only {
        install(
            &data.join("capswap.desktop"),
            "share/applications/capswap.desktop",
            0o644,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_files_share_a_fixed_helper_path_and_exclude_local_state() {
        for cli_only in [false, true] {
            let dir = std::env::temp_dir()
                .join(format!("capswap-stage-{}-{cli_only}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let binary = std::env::current_exe().unwrap();
            populate(&dir, &binary, cli_only).unwrap();
            let usr = dir.join("usr");
            assert_eq!(
                usr.join("bin/capswap")
                    .metadata()
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o755
            );
            assert!(!dir.join("etc").exists());
            let name = if cli_only { "capswap-cli" } else { "capswap" };
            assert!(usr.join(format!("share/licenses/{name}/LICENSE")).is_file());
            let desktop = usr.join("share/applications/capswap.desktop");
            assert_eq!(desktop.exists(), !cli_only);
            if !cli_only {
                assert!(
                    fs::read_to_string(desktop)
                        .unwrap()
                        .contains("Exec=/usr/bin/capswap tray")
                );
            }
            let udev = fs::read_to_string(usr.join("lib/udev/rules.d/90-capswap.rules")).unwrap();
            assert!(udev.contains("/usr/bin/capswap __apply %k"));
            let xml = fs::read_to_string(
                usr.join("share/polkit-1/actions/io.github.yslib.capswap.policy"),
            )
            .unwrap();
            for required in [
                "exec.path\">/usr/bin/capswap<",
                "exec.argv1\">__manage<",
                "<allow_active>auth_admin</allow_active>",
                "<allow_any>no</allow_any>",
                "<allow_inactive>no</allow_inactive>",
            ] {
                assert!(xml.contains(required));
            }
            assert_eq!(
                populate(&dir, &binary, !cli_only).unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
