#!/bin/sh
# Exercise the installed files without privilege, polkit, or a running udev.
set -eu
cd "$(dirname "$0")/.."
unset MAKEFLAGS MFLAGS MAKEOVERRIDES PREFIX CAPSWAP_USER
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
account=$(id -un)
if [ "$(id -u)" = 0 ]; then account=nobody; fi
uid=$(id -u "$account")
export SUDO_USER="$account" SUDO_UID="$uid"

staged_make() {
    make -s DESTDIR="$stage" BINARY=/bin/true "$@"
}

marker=$stage/etc/capswap/access
enabled=$stage/etc/capswap/enabled
policy=$stage/usr/share/polkit-1/actions/io.github.yslib.capswap.policy
rule=$stage/etc/polkit-1/rules.d/49-capswap.rules
udev=$stage/etc/udev/rules.d/90-capswap.rules
desktop=$stage/usr/local/share/applications/capswap.desktop
mkdir -p "$stage/etc/capswap"
echo i8042:serio0 > "$enabled"

check_revoked() {
    for file in "$marker" "$policy" "$rule"; do test ! -e "$file"; done
    echo i8042:serio0 | cmp - "$enabled"
}

check_grant() {
    binary=$1/bin/capswap
    echo i8042:serio0 | cmp - "$enabled"
    test -x "$stage$binary"
    grep -Fq "$binary __apply" "$udev"
    printf '%s\n%s\n' "$uid" "$binary" | cmp - "$marker"
    grep -Fq 'id="io.github.yslib.capswap.manage"' "$policy"
    grep -Fq "exec.path\">$binary<" "$policy"
    grep -Fq 'exec.argv1">__manage<' "$policy"
    for scope in any inactive active; do
        grep -Fq "<allow_$scope>no</allow_$scope>" "$policy"
    done
    grep -Fq "$account" "$rule"
    if command -v xmllint >/dev/null; then xmllint --nonet --noout "$policy"; fi
    if command -v node >/dev/null; then
        node - "$rule" "$account" "$binary" <<'JS'
const [file, user, program] = process.argv.slice(2);
const polkit = { Result: { YES: "yes" }, addRule(fn) { this.rule = fn; } };
require("vm").runInNewContext(require("fs").readFileSync(file, "utf8"), { polkit });
const id = "io.github.yslib.capswap.manage";
function granted(subject = {}, details = {}, action = id) {
    const fields = { user: "root", program, ...details };
    return polkit.rule({ id: action, lookup: key => fields[key] },
                       { user, active: true, local: true, ...subject }) === "yes";
}
const assert = require("assert");
assert(granted());
assert(!granted({ user: "other-" + user }));
assert(!granted({ local: false }));
assert(!granted({ active: false }));
assert(!granted({}, { user }));
assert(!granted({}, { program: "/tmp/capswap" }));
assert(!granted({}, {}, "org.freedesktop.policykit.exec"));
JS
    fi
}

for invalid in SUDO_USER= CAPSWAP_USER=root CAPSWAP_USER=bad/name PREFIX=/usr/local/../tmp; do
    if staged_make install-user "$invalid" >/dev/null 2>&1; then
        echo "Unexpected install-user success with $invalid" >&2
        exit 1
    fi
    check_revoked
done

staged_make install-user
check_grant /usr/local
grep -Fq 'Exec=/usr/local/bin/capswap tray' "$desktop"
# Updating a checkout without rebuilding must leave an existing grant intact.
(
    project=$stage/checkout
    mkdir -p "$project/src" "$project/target/release"
    cp -R Makefile Cargo.toml Cargo.lock packaging "$project"
    cd "$project"
    cp /bin/true target/release/capswap
    touch -t 200001010000 target/release/capswap
    if make -s install DESTDIR="$stage" >install.log 2>&1; then
        echo "Accepted an outdated release binary" >&2
        exit 1
    fi
    grep -Fq "make build" install.log
)
check_grant /usr/local
staged_make install
check_revoked
test -f "$desktop"
staged_make uninstall
test ! -e "$desktop"

staged_make install-cli-user PREFIX=/usr SUDO_USER= CAPSWAP_USER="$account"
check_grant /usr
test ! -e "$stage/usr/share/applications/capswap.desktop"
staged_make install-cli PREFIX=/usr
check_revoked
staged_make install-cli-user PREFIX=/usr
staged_make uninstall PREFIX=/usr
check_revoked
test ! -e "$udev"
test ! -e "$stage/usr/bin/capswap"
