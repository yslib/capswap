#!/bin/sh
# Run from the source tree. DESTDIR stages files without touching live services.
set -eu
export LC_ALL=C
umask 022

fail() {
    echo "capswap: $*" >&2
    exit 1
}

# Paths inserted into udev, desktop, XML and JS files must need no escaping.
case "$PREFIX/" in
    *[!a-zA-Z0-9_./+-]*|*//*|*/./*|*/../*) fail "invalid PREFIX" ;;
    /*) ;;
    *) fail "use an absolute PREFIX" ;;
esac
if [ -n "$DESTDIR" ]; then
    DESTDIR=$(realpath -m -- "$DESTDIR")
    [ "$DESTDIR" != / ] || fail "DESTDIR must be a staging directory"
elif [ "$(id -u)" != 0 ]; then
    fail "run the installer as root or stage with DESTDIR"
fi
program=$PREFIX/bin/capswap
udev=$DESTDIR/etc/udev/rules.d/90-capswap.rules
desktop=$DESTDIR$PREFIX/share/applications/capswap.desktop
policy=$DESTDIR/usr/share/polkit-1/actions/io.github.yslib.capswap.policy
rule=$DESTDIR/etc/polkit-1/rules.d/49-capswap.rules
access=$DESTDIR/etc/capswap/access

# A policy bound to a replaceable executable would grant arbitrary root access.
check_parents() {
    dir=${1%/*}
    while [ -n "$dir" ]; do
        [ ! -L "$dir" ] || fail "symlink in installation path: $dir"
        if [ -e "$dir" ]; then
            [ -d "$dir" ] || fail "not a directory: $dir"
            mode=$(stat -c '%u:%a' "$dir")
            case "$mode" in
                0:*[2367]?|0:*[2367]) fail "writable by group or others: $dir" ;;
                0:*) ;;
                *) fail "not owned by root: $dir" ;;
            esac
        fi
        dir=${dir%/*}
    done
}

account=
case "$1" in
    install-user|install-cli-user)
        account=${CAPSWAP_USER-${SUDO_USER:-}}
        case "$account" in
            ''|-*|*[!a-zA-Z0-9_.-]*) fail "use sudo or specify CAPSWAP_USER=<login>" ;;
        esac
        uid=$(id -u "$account") || fail "unknown account: $account"
        [ "$uid" != 0 ] && [ "$(id -un "$uid")" = "$account" ] ||
            fail "provide a non-root login name"
        if [ -z "$DESTDIR" ]; then
            [ -x /usr/bin/pkexec ] || fail "install polkit and pkexec first"
            for path in "$program" "$access" "$policy" "$rule"; do
                check_parents "$path"
            done
        fi
        ;;
    install|install-cli|uninstall) ;;
    *) fail "unknown installation target" ;;
esac
if [ "$1" != uninstall ]; then
    [ -f "$BINARY" ] && [ -x "$BINARY" ] || fail "build $BINARY first"
    # A pull can leave an older release binary in place. Stop before
    # withdrawing an existing grant. Never invoke cargo from a sudo install.
    if [ "$BINARY" = target/release/capswap ]; then
        case "$1" in
            install-cli*) build=cli; skip=src/tray ;;
            *) build=build; skip='' ;;
        esac
        newer=$(find src Cargo.toml Cargo.lock -path "$skip" -prune -o \
            -type f -newer "$BINARY" -print -quit)
        [ -z "$newer" ] || fail "$BINARY predates $newer. Run 'make $build' as your user, then install again."
    fi
fi

# Remove the auto-read hint first and withdraw the previous grant before
# replacing a binary, switching users or reverting to standard authorization.
rm -f "$access" "$rule" "$policy"
if [ "$1" = uninstall ]; then
    rm -f "$udev" "$desktop" "$DESTDIR$program"
else
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    render() {
        sed -e "s|/usr/local/bin/capswap|$program|g" \
            -e "s|@PROGRAM@|$program|g" -e "s|@ACCOUNT@|${account:-}|g" \
            "packaging/$1" > "$scratch/file"
        install -DTm644 "$scratch/file" "$2"
    }
    install -DTm755 "$BINARY" "$DESTDIR$program"
    render 90-capswap.rules "$udev"
    case "$1" in
        install|install-user) render capswap.desktop "$desktop" ;;
        *) rm -f "$desktop" ;;
    esac
    if [ -n "${account:-}" ]; then
        render io.github.yslib.capswap.policy.in "$policy"
        render 49-capswap.rules.in "$rule"
        printf '%s\n%s\n' "$uid" "$program" > "$scratch/access"
        install -DTm644 "$scratch/access" "$access"
    fi
fi
if [ -z "$DESTDIR" ]; then udevadm control --reload; fi
