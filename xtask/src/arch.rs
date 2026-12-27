//! Feed a private, checksummed Linux payload to the distribution's makepkg.
use crate::{linux, root, run};
use std::{fs, io, path::Path, process::Command};

const RECIPE: &str = include_str!("../../packaging/arch/PKGBUILD.in");

pub fn package(cli_only: bool) -> io::Result<()> {
    if linux::TARGET != "x86_64-unknown-linux-gnu" {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Arch packaging requires native x86_64 GNU/Linux",
        ));
    }
    let dist = root().join("target/dist");
    fs::create_dir_all(&dist)?;
    let work = dist.join(format!(
        ".{}-{}",
        linux::package_name(cli_only),
        std::process::id()
    ));
    fs::create_dir(&work)?;
    let result = build(&work, &dist, cli_only);
    let cleanup = fs::remove_dir_all(&work);
    result.and(cleanup)
}

fn build(work: &Path, dist: &Path, cli_only: bool) -> io::Result<()> {
    linux::stage(&work.join("stage"), cli_only)?;
    run(Command::new("bsdtar").current_dir(work).args([
        "-cf",
        "payload.tar",
        "-C",
        "stage",
        "usr",
    ]))?;
    let checksum = Command::new("sha256sum")
        .current_dir(work)
        .arg("payload.tar")
        .output()?;
    let output = String::from_utf8_lossy(&checksum.stdout);
    let digest = output.split_whitespace().next().unwrap_or_default();
    if !checksum.status.success()
        || digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(io::Error::other("cannot checksum the Arch payload"));
    }

    let name = linux::package_name(cli_only);
    let recipe = RECIPE
        .replace("@PACKAGE@", name)
        .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
        .replace("@SHA256@", digest);
    fs::write(work.join("PKGBUILD"), recipe)?;

    // Keep the build and outputs under our private directory, even with
    // makepkg.conf overrides. No -s or -i, so this never installs anything.
    run(Command::new("makepkg")
        .current_dir(work)
        .env("PKGDEST", work)
        .env("SRCDEST", work)
        .env("BUILDDIR", work)
        .env("PKGEXT", ".pkg.tar.zst")
        .arg("--nosign"))?;
    let package = fs::read_dir(work)?
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .as_encoded_bytes()
                .ends_with(b".pkg.tar.zst")
        })
        .ok_or_else(|| io::Error::other("makepkg produced no .pkg.tar.zst"))?;
    let output = dist.join(package.file_name());
    fs::rename(package.path(), &output)?;
    println!("Built {}", output.display());
    Ok(())
}
