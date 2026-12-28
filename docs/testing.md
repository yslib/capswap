# Linux acceptance checks

## Without changing the system

1. Run `cargo xtask check`. Stage into a new directory with `cargo xtask stage --destdir target/stage`. This writes no live system files. Run `cargo build --locked --release` for the checkout commands below.
2. Run `./target/release/capswap list` and `sudo ./target/release/capswap status`. Check one row per physical keyboard, distinct IDs for two identical USB devices, and no virtual keyd keyboard.
3. Launch `./target/release/capswap tray` as a normal user. Check for the double-arrow icon. Click it to open the Slint switch panel. Close and reopen it. If needed, use **Verify keyboard state…**. Cancelling authorization must never check a switch. Compare switches with the LIVE column of the privileged status command.
4. Unplug and reconnect the external keyboard or switch the KVM. Only the matching row should disappear or return. No writes are required for these checks.
5. Run `capswap` without arguments in place of `capswap tray`. Start the desktop tray host after capswap and restart it while capswap is running. Confirm the icon appears both times. Close and reopen the window, then use **Quit**. Repeat on X11 and Wayland where available.
6. With the tray stopped, run `env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS ./target/release/capswap --help` and check the CLI runs without a desktop session. Try a read-only query from a VT.

## Platform boundaries

Run `cargo test --locked --workspace` on each target with a native toolchain. The frontend tests exercise missing privileges, stale device identities, delayed readback and changes awaiting a restart without modifying any keyboard. Check that `capswap --help` only advertises supported platform commands. On the placeholder platforms, `capswap status` should fail explicitly and opening the tray should show the backend error with no switches.

## Arch package inspection

Build as a normal user with `cargo xtask package`. Use the exact artifact path from the output.

1. Run `pacman -Qip FILE` and `bsdtar -tvf FILE`. Expect one root-owned executable at `usr/bin/capswap`, the two licenses, polkit action, desktop file and icon. The package should contain no udev rules, `etc/`, local usernames, authorization grants or install script.
2. Check that desktop and policy paths match `/usr/bin/capswap` and have no build paths. Verify the action requires `__manage` as its first argument. Check the package conflicts with the retired `capswap-cli` package.
3. Extract `usr/bin/capswap` from the package into a temporary directory. Check the extracted file with `readelf -d usr/bin/capswap` for `RELR`, `RELRSZ` and `RELRENT`. Run `usr/bin/capswap --version` there. Compare its byte size with the generic staged binary from the same toolchain.
4. For upgrades from 0.1.0-4 or earlier, quit the old tray and record the old SAVED column. Check that pacman retires `/usr/lib/udev/rules.d/90-capswap.rules`. An old `/etc/capswap/enabled` should remain untouched. Expect SAVED off until native rules exist, even if LIVE remains on. Reissue `capswap on ID` for each desired swap and confirm both columns. Verify the local authorization grant still works.
5. Upgrade again with native rules in place. Check that the rule contents, live maps and local grant survive. Restart the tray and verify it starts in independent mode.

## Check authorization without changing mappings

1. Install the package as described in the README and quit old tray instances. Test the **installed** executable in an active local session. Check that `command -v capswap` resolves to `/usr/bin/capswap`.
2. Without a local grant, run `capswap list` as your normal user. There should be no prompt. If device access is restricted, the tray should offer **Verify keyboard state…**. Cancel the dialog and check that it is not reopened automatically.
3. After `sudo capswap access grant "$USER"`, launch `capswap tray` and run `capswap status internal` without sudo. Expect no prompts. Compare the live state against `sudo capswap status internal`. An unreadable mapping should show the failing event node and reason. Compare a checkout launch against the installed program. Both should use the same installed helper.
4. Inspect the action with `pkaction --verbose --action-id io.github.yslib.capswap.manage`. The path must point to the installed executable and the first argument must be `__manage`. A request from an inactive or remote session must not receive passwordless access.
5. In the reversible trial below, use `capswap switch internal` once and toggle back via the tray. Both changes should be prompt-free with the user grant. Run `sudo capswap access revoke "$USER"` and restart the tray. Confirm new changes require authentication again.

## If a switch is missing

Quit old tray instances before updating. Run `command -v capswap`, `capswap status` and `sudo /usr/bin/capswap status`. The last command bypasses polkit for a direct read. These queries do not change mappings.

- If only the direct read works, check the active local login, the installed path in `/etc/capswap/access` and the polkit action. Without an explicit grant, protected devices require manual verification in the tray.
- If both report `unknown`, capture stderr along with the table. A device-open error identifies the event node. A failed keymap query also includes the ioctl name and scan code. The whole keyboard stays unavailable if one of its keyboard interfaces cannot be read.
- If both work but the panel differs, quit the tray, run the installed `capswap tray` from a terminal and inspect its diagnostics. A running reader cannot pick up a replacement binary.

## Reversible hardware trial

Do this when ready to test on actual hardware. Keep an alternate input method available. A keyd or XKB swap can cancel a kernel swap. For an isolated trial with a running keyd service, temporarily pause it with `sudo systemctl stop keyd` and restore it with `sudo systemctl start keyd` after the trial. This does not change its enabled state or configuration. Skip this step if it was not running. capswap never runs either command.

1. Record initial keymaps. Start with both pairs normal and release both keys before switching.
2. Run `sudo ./target/release/capswap on internal`. Verify LIVE and SAVED both read on. Physical Caps Lock should act as Ctrl in a shortcut. Left Ctrl should toggle Caps Lock. Right Ctrl and the external keyboard should keep their behavior.
3. Toggle back using the tray. Verify the CLI and tray agree. Repeat with two same-model keyboards on different ports. Check that a change on one leaves the other alone.
4. For boot and hotplug tests, enable only the target keyboard. Check `/etc/udev/rules.d/90-capswap-*.rules` for the matching properties, both scan codes and the keyboard builtin. There should be no command launching capswap. Quit the tray and reconnect both keyboards in reverse order on the same ports. Check SAVED and LIVE. Reboot and test at the ordinary login screen and a VT, allowing for other remappers started during boot.
5. Restore each keyboard that started normal with `sudo capswap off ID` or the same command using the checkout binary. Verify LIVE off before resuming any previous remapper. Inspect udev errors with `journalctl -b -u systemd-udevd` if the native mapping failed.

## Linking with two keyboards

1. Record both original mappings. Set one keyboard on and the other off. Check that `capswap switch --all` refuses the mixed group and both readings stay unchanged.
2. Choose **Linked**, then **Cancel**. Verify independent switches and unchanged native rules. Repeat and choose **All on**. Expect one authorization at most and one group switch. Expand the details and check both readings against `capswap status`.
3. Select **Independent**. Both switches should still be on. Compare the rule contents and timestamps before and after unlinking. Relink while both agree and confirm that this also leaves the rules alone.
4. Disconnect one keyboard, turn the group off, close the panel and reconnect. Confirm that the arrival follows the target with the tray running. With a local grant this needs no prompt. After a denial or an external change, check for a discrepancy and no repeated prompts. Use **Reapply to all** once both devices are verified.
5. Quit and restart the tray. Check that the mode is independent and the mappings have stayed as last applied. Try `capswap on --all` and `capswap off --all` from a separate terminal. Neither command should enable tray linking. Restore the recorded mappings individually.
