# Capswap user guide

<a href="https://slint.dev/"><img alt="Made with Slint" src="https://raw.githubusercontent.com/slint-ui/slint/v1.19.1/logo/MadeWithSlint-logo-whitebg.png" width="106"></a>

[Windows](#windows) · [macOS](#macos) · [Arch Linux](#install-on-arch-linux) · [Linux authorization](#authorization) · [Tray](#tray) · [Command line](#command-line) · [Uninstall on Linux](#uninstall)

## Windows

**One setting covers all keyboards and users. Changes take effect after you restart Windows.** No service or startup item is needed. Build with Rust 1.95+ and the matching Windows build tools. In PowerShell, run these commands from the repository root.

```powershell
cargo build --release --locked
.\target\release\capswap.exe list
.\target\release\capswap.exe tray
```

The single row `system` shows **SAVED**, the [Windows Scancode Map](https://learn.microsoft.com/en-us/previous-versions/windows/hardware/hid/keyboard-and-mouse-class-drivers#scan-code-mapper-for-keyboards) setting for the next restart. **LIVE** stays `unknown` even after restarting because Capswap cannot query the active map. Record SAVED before you make a change.

In the tray, choose **Turn on after restart** or **Turn off after restart**. From PowerShell, use `.\target\release\capswap.exe on` or `.\target\release\capswap.exe off`. The command `switch` inverts SAVED. Omitting the ID, specifying `system` and passing `--all` all edit the same setting. Reads and requests for the already saved value need no elevation. Allow the administrator prompt for a change, check `status`, then choose **Restart** in Windows when ready. Capswap never initiates a restart.

Capswap preserves unrelated entries and refuses malformed maps or conflicting assignments of either key. To undo your change, set the original SAVED value and restart Windows again. Quitting the tray and deleting the executable leaves the system setting in place.

## macOS

Build on a Mac with the Xcode Command Line Tools and Rust 1.95 or newer. From the repository root, run the following commands as your usual login user.

```sh
cargo build --release --locked
./target/release/capswap list
./target/release/capswap tray
```

Click the double arrow in the menu bar for individual switches or **Linked** mode. To use the CLI examples below, substitute `./target/release/capswap` for `capswap` or put the binary on your PATH. Use the exact ID from `list`, or `internal` for a built-in keyboard. The commands `list` and `status` only read state.

- **SAVED** reads the [macOS Modifier Keys preference](https://support.apple.com/guide/mac-help/change-the-behavior-of-the-modifier-keys-mchlp1011/mac) for the current user and Mac. macOS handles login and reconnection. Capswap has no settings file, login item or restore process.
- **LIVE** reads the active HID modifier mapping. Capswap changes only Caps Lock and Left Control. The System Settings panel can group both Control keys together. An empty modifier array reads as off. When the modifier table is unavailable, Capswap checks the same keyboard’s active filter. If neither source confirms the mapping, LIVE shows `unknown` and changes are blocked. A conflicting `hidutil` swap produces a diagnostic. Capswap leaves that separate mapping untouched.
- **Keyboard IDs** distinguish connected devices. macOS can share one preference across multiple keyboards, including replacements of the same model on different ports. If two connected keyboards share a preference, Capswap shows each live state, marks both keyboards read-only and explains why. If the private macOS preference lookup is unavailable, SAVED shows `unknown` and changes fail without a local fallback.

To remove Capswap, quit the tray and delete the binary. **macOS keeps the modifier preferences.** To undo a swap, run `capswap off ID` first or use **System Settings → Keyboard → Keyboard Shortcuts → Modifier Keys**. Review both Control keys and any other customizations before changing settings there.

## Install on Arch Linux

Build the package as a regular user from the repository root on x86_64 Arch Linux. You need Rust 1.95+, `base-devel`, `fontconfig` and the runtime dependencies listed in the [Arch recipe](../packaging/arch/PKGBUILD.in).

```sh
cargo xtask package
```

Set `pkg` to the path printed on the final `Built` line. If the tray is running, choose **Quit** before installing.

```sh
pkg=./target/dist/capswap-0.1.0-6-x86_64.pkg.tar.zst
pacman -Qip "$pkg"
sudo pacman -U "$pkg"
pacman -Q capswap
capswap list
```

The package includes `/usr/bin/capswap`, a desktop launcher, an icon, the polkit policy and licenses. If `LIVE` shows `unknown`, run `sudo capswap status` for a read-only check.

Use the same commands to **upgrade or reinstall**. Pacman replaces the packaged files and leaves keyboard rules and local authorization under `/etc` in place. Run `capswap tray` to start the updated tray.

### Authorization

By default, Capswap reads locally. If a device is protected, choose **Verify keyboard state…** in the tray to authorize a read-only check. Verification and changes require administrator authentication through a desktop polkit agent in an active local session. In a terminal you can also use `sudo capswap status` and `sudo capswap switch ID`.

To allow passwordless use for **one named account**, run the following once after installing the package.

```sh
sudo capswap access grant "$USER"
```

The CLI and tray can then read and change mappings in that account's active local sessions. Any process running there as the authorized account can request the same limited operations. A new grant replaces the previous account. To revoke the grant, run `sudo capswap access revoke "$USER"` with the authorized name. Quit and restart the tray after changing access to end any already-authorized read stream.

## Use

The per-keyboard controls and commands below apply to Linux and macOS. For the system-wide setting, see [Windows](#windows).

### Tray

The Linux tray waits for a StatusNotifierItem host such as Waybar with its tray module or KDE Plasma. GNOME may need an extension. If your desktop has no tray host, the program keeps waiting without opening a window. Run the tray as a regular user. Optionally add `/usr/bin/capswap tray` to your desktop's login startup list. Boot and hotplug persistence work with the tray closed and need no capswap service.

```sh
capswap tray
```

Click the double-arrow icon to open the switch panel. Closing the panel keeps the tray running. **Quit** stops the tray and any status reader.

- **Independent** starts with one switch per verified keyboard. Clicking **Linked** uses their common live state, or asks for **All on**, **All off** or **Cancel** when they differ. Verify unknown states first.
- **Linked** shows one shared switch. New keyboards follow the target while the tray runs, even with the panel closed. A change saves each affected keyboard’s own preference where supported. Linux uses polkit for authorization. Expand the group to check individual readings. If the system restores a saved setting after the initial three-second observation window, use **Reapply to all** to resolve the difference.
- Returning to **Independent** performs no writes. Current mappings stay in effect. Quitting ends the link and the next tray starts independently. There is no saved link setting or copy of earlier mappings.

### Command line

The first two commands inspect your keyboards. The last three change the mapping.

```sh
capswap list
capswap status internal
capswap on internal
capswap switch internal
capswap off internal
```

Use an exact ID from `list`, or `internal` for the built-in keyboard (AT on Linux). Without an ID, a change requires exactly one connected keyboard. `on` and `off` set a specific state. `switch` inverts the **live** state. Use explicit settings in scripts.

To change all currently attached keyboards once, use `capswap on --all` or `capswap off --all`. Use `capswap switch --all` only when every keyboard has the same verified state. On Linux each batch uses one authorization. The CLI does not join or alter a running tray's in-memory link. An external change can leave the group out of sync. Check the readings and choose **Reapply to all** or unlink.

### Reading keyboard status

| Status | Meaning |
| --- | --- |
| SAVED | Saved swap for this keyboard (on), absent (off), or unavailable (unknown) |
| LIVE on / off | Both keycodes were read back as swapped / normal |
| read-only | The last column gives the reason. A verified live switch stays visible and disabled |
| mixed | Interfaces disagree. Inspect them before using an explicit `on` or `off` |
| custom | At least one key has an unrelated mapping. capswap refuses to overwrite it |
| unknown | Read failed. Check the node and error shown in the panel or on stderr |

Only a verified normal or swapped state gets a switch. If a keyboard cannot be read, its row shows the reason. The panel refreshes about once a second and never substitutes the saved preference for a live reading. On Linux a helper authorized for live queries accepts no commands and stops when the tray closes. Each change uses a separate, short-lived helper. Polkit checks every request, including passwordless ones.

**Other Linux remappers.** The LIVE column shows the physical keyboard's kernel mapping. A second swap in keyd or the desktop's XKB settings can cancel it. Capswap warns when it detects a keyd virtual keyboard and leaves other remappers untouched.

## What persists

See [macOS](#macos) for native Modifier Keys preferences. Linux uses systemd-udev with the keyboard builtin and an accessible udev device database. `capswap on ID` creates a root-owned `/etc/udev/rules.d/90-capswap-<fingerprint>.rules` for that keyboard, even when LIVE already reads `on`. `capswap off ID` removes the matching rule. A conflicting or edited file is left alone. No program runs from a rule. Mapping changes are applied and verified immediately through evdev. Device initialization at boot and later connections use the native rules. Firmware and early disk-unlock screens are outside their scope.

- AT keyboards use their physical path and translated/raw type. Ordinary USB rules match the model, controller, full port chain and keyboard interfaces. Serial numbers can still distinguish CLI IDs. A replacement of the same model in the same slot inherits the rule even with a different serial.
- Two identical USB devices on different ports get independent switches. Moving cables can change the slot. A transparent KVM behaves like a hub. A combined input endpoint has only one switch.
- Bluetooth and receiver children require a usable unique identifier. Ambiguous devices, unreliable selectors and unsupported keymaps are rejected. Some HID layouts and I²C keyboards are unsupported.

## Uninstall

See the removal steps above for [Windows](#windows) or [macOS](#macos). On Arch Linux, quit the tray. Use `sudo capswap off ID` for each keyboard you want to restore, including disconnected ones when you reconnect them. Revoke any local grant with `sudo capswap access revoke "$USER"` before removal. Then run `sudo pacman -R capswap`. Pacman leaves the local files under `/etc` alone. **Native rules continue to work even after uninstall.** For devices you cannot reconnect, review and remove only the relevant generated rules, then run `sudo udevadm control --reload`. Reloading rules alone does not reset the current kernel mapping.

## Further reading

[中文设计与开发指南](design.md) · [Architecture](architecture.md) · [Development and testing](testing.md)

The capswap source is [MIT licensed](../LICENSE). The GUI uses Slint under its [royalty-free desktop license](../packaging/LicenseRef-Slint-Royalty-free-2.0.md).
