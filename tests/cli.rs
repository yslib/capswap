//! Only non-mutating invocations. No root or input device required.
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_capswap"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn usage_is_available_without_a_desktop() {
    let help = run(&["--help"]);
    assert!(help.status.success());
    let usage = String::from_utf8_lossy(&help.stdout);
    assert!(usage.contains("capswap list"));
    assert_eq!(
        usage.contains("capswap access grant USER"),
        cfg!(target_os = "linux")
    );
    assert!(!usage.contains("capswap restore"));
    if cfg!(windows) {
        assert!(usage.contains("Scancode Map"));
        assert!(usage.contains("system-wide"));
        assert!(usage.contains("Restart Windows"));
        assert!(!usage.contains("__windows-update"));
    }
    if cfg!(target_os = "macos") {
        assert!(usage.contains("Modifier Keys"));
        assert!(usage.contains("exactly one connected keyboard"));
        assert!(!usage.contains("not implemented"));
    }
    if !cfg!(target_os = "linux") {
        assert!(!usage.contains("sudo"));
        assert!(!usage.contains("polkit"));
    }
    let version = run(&["--version"]);
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        concat!("capswap ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn reject_malformed_invocations_before_backend_access() {
    for args in [
        &["set", "wrong"][..],
        &["switch", "kbd", "extra"],
        &["off", "--all", "internal"],
        &["off", "--invalid"],
        &["status", "--all"],
        &["restore"],
        &["restore", "internal"],
        &["restore", "--all"],
        &["__apply"],
        &["__apply", "event7"],
        &["__windows-update"],
        &["__windows-update", "on", "extra"],
        &["access", "grant"],
        &["access", "grant", ""],
        &["access", "grant", "--all"],
        &["access", "revoke", "target", "extra"],
        &["access", "add", "alice"],
    ] {
        let out = run(args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("invalid arguments"));
    }
}
