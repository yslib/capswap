//! Only non-mutating invocations. No root or input device required.
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_capswap"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn usage_is_available_without_a_desktop() {
    let help = run(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("capswap list"));
    assert!(String::from_utf8_lossy(&help.stdout).contains("capswap access grant USER"));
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
        &["off", "--all"],
        &["__apply"],
        &["access", "grant"],
        &["access", "revoke", "target", "extra"],
    ] {
        let out = run(args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("invalid arguments"));
    }
}

#[cfg(not(feature = "tray"))]
#[test]
fn cli_only_build_never_tries_to_load_gtk() {
    let out = run(&[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("tray unavailable"));
}
