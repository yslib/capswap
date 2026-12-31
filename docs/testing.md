# Acceptance checks

## Windows

Run `cargo test --locked platform::windows` on any host for the [binary map tests](../src/platform/windows/scancode.rs) and [simulated edits](../src/platform/windows/tests.rs). These tests leave the machine registry untouched. For a native trial, use an ordinary PowerShell session from the repository root.

```powershell
cargo build --release --locked
$exe = '.\target\release\capswap.exe'
& $exe list
& $exe status system
reg.exe query 'HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layout' /v 'Scancode Map'
```

Expect a single `system` row with LIVE `unknown`. Record SAVED and the registry output, including an absent value (SAVED off). Stop if the map is unreadable or custom. Run the following trial only where a change for **all keyboards and users** is appropriate.

1. Run `& $exe tray`. Check the saved setting and the action for the next restart. There should be no live switch or mode selector. Cancel a UAC prompt and verify that the original setting remains. Quit the tray.
2. Run `& $exe switch` and approve the prompt. Expect one result indicating a restart is required. Check `& $exe status` and repeat the registry query. SAVED should have flipped once and unrelated entries should be intact. Repeat the new value explicitly with `& $exe on` or `& $exe off`. Expect `already saved` without a prompt.
3. Choose **Restart** in Windows. Before starting Capswap, test both keys and Right Ctrl on each keyboard. With the swap on, Caps Lock should work in a Ctrl shortcut and Left Ctrl should toggle Caps Lock. LIVE should still read `unknown`.
4. From the repository root, run `.\target\release\capswap.exe off` if the original SAVED was off, or `.\target\release\capswap.exe on` if it was on. Recheck the saved mapping, restart again and confirm the original key behavior.

## macOS

Build with `cargo build --release --locked` and run `cargo xtask check`. The [backend tests](../src/platform/macos/tests.rs) use simulated services and in-memory preferences. These tests and the [HID checks](../src/platform/macos/keyboard.rs) also run on Linux and Windows with `cargo test --locked platform::macos`. On a Mac the [native property tests](../src/platform/macos/keymap/property.rs) additionally round-trip Core Foundation dictionaries. None changes a real keyboard.

For read-only checks, compare `./target/release/capswap list` with the **Services** section of `hidutil list --matching keyboard`. A composite keyboard with a separate media interface should appear once. Check individual IDs with `./target/release/capswap status ID`. Record `hidutil property --matching keyboard --get HIDKeyboardModifierMappingPairs` for comparison. A null result in `hidutil` alone cannot determine LIVE because different clients can see different properties. Check for conflicts with `hidutil property --matching keyboard --get UserKeyMapping`. Compare SAVED with the corresponding `com.apple.keyboard.modifiermapping.*` entry in `defaults -currentHost read -g`.

Check a keyboard with untouched Modifier Keys settings, then repeat after resetting the last mapping. Check both a USB receiver and a standalone keyboard if available. An explicit empty table, including one from the device's keyboard filter, should show LIVE off. Check that a known swap on one device leaves the other unchanged. If both sources fail, expect LIVE unknown and a diagnostic explaining what was unavailable. Keep the two rows and stderr from `./target/release/capswap list` for diagnosis. A missing `UserKeyMapping` alone should allow a known LIVE value. A missing saved entry under a resolved preference key should show SAVED off. Check `status internal` against the built-in device on a laptop.

For a reversible trial, pick a writable keyboard with both SAVED and LIVE off and no other modifier remaps. Record its original mapping first. Keep a second input method available and release both keys.

1. Run `./target/release/capswap on ID`. Check SAVED and LIVE, then try a Ctrl shortcut with Caps Lock. Left Ctrl should toggle Caps Lock. Check that Right Ctrl, unrelated mappings and the other keyboard are unchanged.
2. Quit Capswap completely. Reconnect the keyboard and log out and back in. Check the physical keys before restarting any Capswap process. Compare both columns, the HID properties, and the native preference again. No login item or Capswap preferences file should be required.
3. Run `./target/release/capswap off ID`. Verify the original HID assignments and native preference. When the swap was the only assignment, expect the preference key to disappear. If neither the property nor the keyboard filter confirms the clear, expect an unconfirmed change. Recheck the keys and both layers before proceeding.

For the tray, check these cases when hardware permits.

- Connect two devices with distinct IDs sharing one preference. Compare each LIVE reading with the disabled switch. Check the read-only reason in `list`. Both individual and batch changes should be blocked. Disconnect one and confirm the other becomes editable if its mappings are valid.
- Start **Linked** with two swapped keyboards. Unplug the external one, turn the group off, then reconnect it. When the system restores the saved swap within three seconds, expect a single request to turn it off. After the window, changing the mapping externally should offer **Reapply to all** without repeated writes. Restore the original settings.
- With multiple keyboards, check opening, closing and toggling during refresh. Note any noticeable pause and the number of attached devices. Domain synchronization still runs on the tray thread.

## Linux checks without changing the system

Linux development builds require Rust 1.95+, a native toolchain, pkg-config and Fontconfig development files. Run the build and tests as a regular user.

`cargo xtask check` covers formatting, Clippy, workspace tests and the staged package layout. When `udevadm` is available, it also verifies generated udev rule syntax. With a local grant, the checkout can delegate queries to the installed helper. The privileged status command in step 2 reads directly from the checkout binary.

1. Run `cargo xtask check` and `cargo build --locked --release` at the repository root. The following checks use the checkout binary without installing it.
2. Run `./target/release/capswap list` and `sudo ./target/release/capswap status`. Check one row per physical keyboard, distinct IDs for two identical USB devices, and no virtual keyd keyboard.
3. Launch `./target/release/capswap tray` as a normal user. Check for the double-arrow icon. Click it to open the Slint switch panel. Close and reopen it. If needed, use **Verify keyboard state…**. Cancelling authorization must never check a switch. Compare switches with the LIVE column of the privileged status command.
4. Unplug and reconnect the external keyboard or switch the KVM. Only the matching row should disappear or return. No writes are required for these checks.
5. Run `./target/release/capswap` without arguments. Start the desktop tray host after capswap and restart it while capswap is running. Confirm the icon appears both times. Close and reopen the window twice with the same keyboard inventory. Check that the compact size, readings and link mode survive reopening. On a tiling Wayland desktop, check that the panel still floats if it floated on first open. Then use **Quit**. Repeat on X11 and Wayland where available.
6. With the tray stopped, run `env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS ./target/release/capswap --help` and check the CLI runs without a desktop session. Try a read-only query from a VT.

## Two USB keyboards without extra hardware

On x86_64 Arch Linux, run `bash tests/linux-vm.sh` as a regular user. This optional test needs `qemu-system-x86`, `mkinitcpio-busybox`, `cpio` and the stock kernel image for the running kernel in `/usr/lib/modules/$(uname -r)/vmlinuz`. It uses KVM when available and can fall back to software emulation.

The script builds the checkout and boots a temporary RAM filesystem twice, once for translated AT scan codes and once for raw AT scan codes. Both guests run systemd-udevd with one AT keyboard and two USB keyboards with the same model and serial. The guest has no host disks, USB passthrough, network or keyd. It exercises evdev writes, ambiguous selection, mixed-state refusal, independent settings, driver reconnection, udev rule application and batch rollback. The last error about the missing udev reload command is deliberate. Look for `CAPSWAP_VM_PASSED` on both runs and exit status 0. Real KVM switches, firmware, login and desktop authorization still need hardware checks.

## Platform boundaries

The [system adapter tests](../src/platform/system_wide.rs) and [presenter tests](../src/tray/tests.rs) run on Linux too. They exercise one native transaction for all supported selectors, refusal of custom mappings, unavailable live reads without a verification provider, and deferred activation across a simulated restart.

With the corresponding Rust targets installed, check both non-Linux builds from a Linux checkout.

```sh
cargo check --locked --workspace --all-targets --target x86_64-pc-windows-gnu
cargo check --locked --workspace --all-targets --target aarch64-apple-darwin
```

These checks cover compilation only. Run `cargo test --locked --workspace` on each target with a native toolchain. The frontend tests exercise missing privileges, stale device identities, delayed readback and changes awaiting a restart without modifying any keyboard. Check that `capswap --help` only advertises supported platform commands.

## Arch package inspection

Run `cargo xtask package` as a regular user on x86_64 Arch Linux. Set `pkg` to the path on the final `Built` line, as shown in the [installation instructions](usage.md#install-on-arch-linux).

1. Inspect the package with `pacman -Qip "$pkg"` and `bsdtar -tvf "$pkg"`. Expect one root-owned executable at `usr/bin/capswap`, two licenses, a polkit action, a desktop file and an icon. Check that the package contains no udev rules, `etc/` files, local usernames, authorization grants or install script.
2. Verify that the desktop launcher and polkit action use `/usr/bin/capswap` and contain no build paths. The action must match `__manage` as the first argument.
3. Extract `usr/bin/capswap` into a temporary directory. From that directory, run `readelf -d usr/bin/capswap` and check for `RELR`, `RELRSZ` and `RELRENT`. Run `usr/bin/capswap --version`.
4. To test an upgrade or reinstall, quit the tray and record `sudo /usr/bin/capswap status` and any existing native rules and local grant. Run `sudo pacman -U "$pkg"` and verify the installed release with `pacman -Q capswap`. Check that the rules, grant and live mappings are unchanged. Restart the tray and confirm it opens in independent mode.

## Check authorization without changing mappings

1. Quit the tray and [install the package](usage.md#install-on-arch-linux). Test the **installed** executable in an active local session. Check that `command -v capswap` resolves to `/usr/bin/capswap`.
2. Without a local grant, run `capswap list` as your normal user. There should be no prompt. If device access is restricted, the tray should offer **Verify keyboard state…**. Cancel the dialog and check that it is not reopened automatically.
3. After `sudo capswap access grant "$USER"`, launch `capswap tray` and run `capswap status internal` without sudo. Expect no prompts. Compare the live state against `sudo capswap status internal`. An unreadable mapping should show the failing event node and reason. Compare a checkout launch against the installed program. Both should use the same installed helper.
4. Inspect the action with `pkaction --verbose --action-id io.github.yslib.capswap.manage`. The path must point to the installed executable and the first argument must be `__manage`. A request from an inactive or remote session must not receive passwordless access.
5. In the reversible trial below, use `capswap switch internal` once and toggle back via the tray. Both changes should be prompt-free with the user grant. Run `sudo capswap access revoke "$USER"` and restart the tray. Confirm new changes require authentication again.

## If a switch is missing

Run `command -v capswap`, `capswap status` and `sudo /usr/bin/capswap status`. The last command bypasses polkit for a direct read. These queries do not change mappings.

- If only the direct read works, check the active local login, the installed path in `/etc/capswap/access` and the polkit action. Without an explicit grant, protected devices require manual verification in the tray.
- If both report `unknown`, capture stderr along with the table. A device-open error identifies the event node. A failed keymap query also includes the ioctl name and scan code. The whole keyboard stays unavailable if one of its keyboard interfaces cannot be read.
- If both work but the panel differs, quit the tray, run the installed `capswap tray` from a terminal and inspect its diagnostics. A running reader cannot pick up a replacement binary.

## Reversible hardware trial

Do this when ready to test on actual hardware. Keep an alternate input method available. A keyd or XKB swap can cancel a kernel swap. For an isolated trial with a running keyd service, temporarily pause it with `sudo systemctl stop keyd` and restore it with `sudo systemctl start keyd` after the trial. This does not change its enabled state or configuration. Skip this step if it was not running. capswap never runs either command.

1. Record initial keymaps. Start with both pairs normal and release both keys before switching.
2. Run `sudo capswap on internal`. Verify LIVE and SAVED both read on. Physical Caps Lock should act as Ctrl in a shortcut. Left Ctrl should toggle Caps Lock. Right Ctrl and the external keyboard should keep their behavior.
3. Toggle back using the tray. Verify the CLI and tray agree. Repeat with two same-model keyboards on different ports. Check that a change on one leaves the other alone.
4. For boot and hotplug tests, enable only the target keyboard. Check `/etc/udev/rules.d/90-capswap-*.rules` for the matching properties, both scan codes and the keyboard builtin. There should be no command launching capswap. Quit the tray and reconnect both keyboards in reverse order on the same ports. Check SAVED and LIVE. Reboot and test at the ordinary login screen and a VT, allowing for other remappers started during boot.
5. Restore each keyboard that started normal with `sudo capswap off ID`. Verify LIVE off before resuming any previous remapper. Inspect udev errors with `journalctl -b -u systemd-udevd` if the native mapping failed.

## Linking with two keyboards

1. Record both original mappings. Set one keyboard on and the other off. Check that `capswap switch --all` refuses the mixed group and both readings stay unchanged.
2. Choose **Linked**, then **Cancel**. Verify independent switches and unchanged native rules. Repeat and choose **All on**. Expect one authorization at most and one group switch. Expand the details and check both readings against `capswap status`.
3. Select **Independent**. Both switches should still be on. Compare the rule contents and timestamps before and after unlinking. Relink while both agree and confirm that this also leaves the rules alone.
4. Disconnect one keyboard, turn the group off, close the panel and reconnect. Confirm that the arrival follows the target with the tray running. With a local grant this needs no prompt. After a denial or an external change, check for a discrepancy and no repeated prompts. Use **Reapply to all** once both devices are verified.
5. Quit and restart the tray. Check that the mode is independent and the mappings have stayed as last applied. Try `capswap on --all` and `capswap off --all` from a separate terminal. Neither command should enable tray linking. Restore the recorded mappings individually.
