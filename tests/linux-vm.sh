#!/usr/bin/env bash
# Optional Arch x86_64 smoke test. Only the disposable guest runs as root.
set -euo pipefail
umask 022
if (( EUID == 0 )); then
    echo "Run this test as a regular user." >&2
    exit 1
fi
cd "$(dirname "$0")/.."
kernel=/usr/lib/modules/$(uname -r)/vmlinuz
test -r "$kernel" || { echo "Missing $kernel" >&2; exit 1; }
cargo build --locked --release
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
root=$work/root
mkdir -p "$root"/{dev,proc,sys,run,tmp,etc/udev/rules.d,usr/{bin,lib/systemd}}
ln -s usr/bin "$root/bin"
ln -s usr/lib "$root/lib64"
cp /usr/lib/initcpio/busybox /usr/bin/{mount,udevadm} target/release/capswap "$root/usr/bin/"
for applet in sh awk sleep poweroff mv; do
    ln -s busybox "$root/usr/bin/$applet"
done
ln -s ../../bin/udevadm "$root/usr/lib/systemd/systemd-udevd"
cp --parents /usr/lib/udev/{rules.d/60-{input-id,persistent-input,evdev}.rules,hwdb.bin} "$root/"
# Include the dynamic loader and shared libraries, without copying host /etc.
ldd "$root"/usr/bin/{busybox,mount,udevadm,capswap} /usr/lib/libkmod.so.2 |
    awk '$3 ~ /^\/usr\/lib\// { print $3 }' | sort -u |
    xargs cp -L --parents -t "$root"
cp -L /usr/lib/{ld-linux-x86-64.so.2,libkmod.so.2} "$root/usr/lib/"

cat > "$root/init" <<'GUEST'
#!/bin/sh
set -eu
export PATH=/usr/bin
trap 'echo "Guest failed"; poweroff -f' EXIT
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
mount -t tmpfs tmpfs /run
/usr/lib/systemd/systemd-udevd --daemon
# With software emulation the daemon can return before creating its socket.
until [ -S /run/udev/control ]; do sleep 0.1; done
udevadm control --ping --timeout=5
# USB probing can still be in progress when PID 1 starts.
until [ "$(capswap list | awk '/^usb:/ {n++} END {print n+0}')" = 2 ]; do sleep 0.1; done
udevadm trigger --subsystem-match=input --action=add --settle

check() {
    actual=$(capswap list)
    echo "$actual"
    states=$(echo "$actual" | awk 'NR > 1 {print $2 "/" $3}')
    [ "$states" = "$(printf '%s\n' "$@")" ]
}
reject() {
    expected=$1
    shift
    if error=$(capswap "$@" 2>&1); then echo "Unexpected success: $*"; exit 1; fi
    echo "$error"
    case "$error" in *"$expected"*) ;; *) exit 1 ;; esac
}

check off/off off/off off/off
usb=$(capswap list | awk '/^usb:.*:1:serial:/ {print $1}')
reject 'ambiguous keyboard' on
capswap on internal
capswap on "$usb"
reject 'keyboards differ' switch --all
check on/on on/on off/off

# Recreate both swapped devices with no capswap process running. Only udev
# can restore the mapping. The other, identical USB keyboard stays normal.
echo 0 > /sys/bus/usb/devices/1-1/authorized
printf serio0 > /sys/bus/serio/drivers/atkbd/unbind
udevadm settle
check off/off
printf serio0 > /sys/bus/serio/drivers/atkbd/bind
echo 1 > /sys/bus/usb/devices/1-1/authorized
udevadm settle
check on/on on/on off/off
capswap on --all
check on/on on/on on/on
capswap switch --all
check off/off off/off off/off

# Force publication to fail after the keycodes have been written.
mv /usr/bin/udevadm /tmp/udevadm
reject 'cannot reload udev rules' on --all
check off/off off/off off/off
echo CAPSWAP_VM_PASSED
poweroff -f
GUEST
chmod +x "$root/init"
(cd "$root"; find . -print0 | cpio --quiet --null -o -H newc --owner=0:0) > "$work/initramfs"
for direct in 0 1; do
    timeout 45s qemu-system-x86_64 -nodefaults -no-reboot -display none -serial stdio -nic none \
        -machine accel=kvm:tcg -m 512M -kernel "$kernel" -initrd "$work/initramfs" \
        -append "console=ttyS0 quiet panic=-1 i8042.direct=$direct" -device qemu-xhci,id=xhci \
        -device usb-kbd,bus=xhci.0,port=1,serial=same -device usb-kbd,bus=xhci.0,port=2,serial=same |
        tee "$work/console"
    grep -q '^CAPSWAP_VM_PASSED' "$work/console"
done
