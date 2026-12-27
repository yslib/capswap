# Linux acceptance checks

## Without changing the system

1. Run `make check`. Stage the installer with `make build && make install DESTDIR="$PWD/target/stage"`. No running udev instance is reloaded in staging mode.
2. Run `./target/release/capswap list` and `sudo ./target/release/capswap status`. Check one row per physical keyboard, distinct IDs for two identical USB devices, and no virtual keyd keyboard.
3. Launch `./target/release/capswap tray` as a normal user. Check for a keyboard icon and no Ayatana warning. Click the icon to open the native switch panel. Close and reopen it. If needed, use **Verify keyboard state…**. Cancelling authorization must never check a switch. Compare switches with the LIVE column of the privileged status command.
4. Unplug and reconnect the external keyboard or switch the KVM. Only the matching row should disappear or return. No writes are required for these checks.

## Check authorization without changing mappings

1. Build with `make build`. Quit existing tray instances before changing modes. Test the **installed** executable in an active local session. Check `command -v capswap` against the installation path.
2. With `sudo make install`, run `capswap list` as your normal user. There should be no prompt. If device access is restricted, the tray should offer **Verify keyboard state…**. Cancel the dialog and check that it is not reopened automatically.
3. With `sudo make install-user`, launch `capswap tray` and run `capswap status internal` without sudo. Expect no prompts. Compare the live state against `sudo capswap status internal`. An unreadable mapping should show the failing event node and reason. Compare a checkout launch against the installed program. Both should use the same installed helper.
4. Inspect the action with `pkaction --verbose --action-id io.github.yslib.capswap.manage`. The path must point to the installed executable and the first argument must be `__manage`. A request from an inactive or remote session must not receive passwordless access.
5. In the reversible trial below, use `capswap switch internal` once and toggle back via the tray. Both changes should be prompt-free with the user grant. Reinstall with `sudo make install` to verify that new changes again require authorization. Use the same prefix throughout.

## If a switch is missing

Quit old tray instances before updating. Run `command -v capswap`, `capswap status` and `sudo /usr/local/bin/capswap status` (adjust the prefix if needed). The last command bypasses polkit for a direct read. These queries do not change mappings.

- If only the direct read works, check the active local login, the installed path in `/etc/capswap/access` and the polkit action. Standard installs require manual verification in the tray.
- If both report `unknown`, capture stderr along with the table. A device-open error identifies the event node. A failed keymap query also includes the ioctl name and scan code. The whole keyboard stays unavailable if one of its keyboard interfaces cannot be read.
- If both work but the panel differs, quit the tray, run the installed `capswap tray` from a terminal and inspect its diagnostics. A running reader cannot pick up a replacement binary.

## Reversible hardware trial

Do this when ready to test on actual hardware. Keep an alternate input method available. A keyd or XKB swap can cancel a kernel swap. For an isolated trial with a running keyd service, temporarily pause it with `sudo systemctl stop keyd` and restore it with `sudo systemctl start keyd` after the trial. This does not change its enabled state or configuration. Skip this step if it was not running. capswap never runs either command.

1. Record initial keymaps. Start with both pairs normal and release both keys before switching.
2. Run `sudo ./target/release/capswap on internal`. Verify LIVE and SAVED both read on. Physical Caps Lock should act as Ctrl in a shortcut. Left Ctrl should toggle Caps Lock. Right Ctrl and the external keyboard should keep their behavior.
3. Toggle back using the tray. Verify the CLI and tray agree. Repeat with two same-model keyboards on different ports. Check that a change on one leaves the other alone.
4. For boot and hotplug tests, use either installation mode. Enable only the target keyboard. Quit the tray, reconnect on the same port and check status. Reboot and test at the ordinary login screen and a VT, allowing for any other remapper started during boot.
5. Restore each keyboard that started normal with `sudo capswap off ID` or the same command using the checkout binary. Verify LIVE off before resuming any previous remapper. Inspect udev errors with `journalctl -b -u systemd-udevd` if replay failed.
