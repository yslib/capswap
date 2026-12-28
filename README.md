# capswap

<a href="https://slint.dev/"><img alt="Made with Slint" src="https://raw.githubusercontent.com/slint-ui/slint/v1.19.1/logo/MadeWithSlint-logo-whitebg.png" width="106"></a>

Swap **Caps Lock** and **Left Ctrl** on individual Linux keyboards. Right Ctrl keeps its own keycode. A laptop keyboard and an external keyboard can use different layouts at the same time.

One `capswap` executable provides the CLI, Slint tray and privileged operations. Native systemd-udev rules handle startup and hotplug without launching capswap. Run `capswap` or `capswap tray` to start the tray. CLI commands run without a graphical session or a running tray. The Linux kernel performs the remap, so quitting the tray leaves keymaps in place.

The tray and panel are shared across desktop platforms. Only Linux has a keyboard backend. Windows and macOS report that remapping is unavailable.

[中文设计与开发指南](docs/design.md) · [Architecture](docs/architecture.md) · [Linux acceptance checks](docs/testing.md)

## Try it without changing anything

Use Rust 1.95 or newer. Linux builds need a native toolchain, pkg-config and Fontconfig development files. Run these commands from the checkout.

```sh
cargo build --release --locked
./target/release/capswap list
sudo ./target/release/capswap status
./target/release/capswap tray
```

The first two queries are read-only. Opening the tray does not apply a mapping. On desktops where the keyboard devices are protected, choose **Verify keyboard state…** to authorize a read-only helper. Run the tray as your normal user.

**Already using keyd?** The LIVE column and tray switches show the physical keyboard's kernel keymap. keyd, compositor XKB options and application shortcuts can transform those keys again. For example, keyd can swap the two keys while the physical keymap reads `off`. A second swap may cancel the first. capswap warns about a detected keyd virtual keyboard and never edits or stops keyd. See the [test plan](docs/testing.md) for an isolated trial.

## Install on Arch Linux

On x86_64 Arch, build as a normal user with Rust 1.95+, `base-devel` and `fontconfig`. The single package installs `/usr/bin/capswap`, its launcher and icon, polkit policy and license files. It uses Slint's software renderer on Wayland and X11. The [Arch recipe](packaging/arch/PKGBUILD.in) lists the runtime libraries, including the display backends and a TrueType font provider. Have the dependencies installed for makepkg's checks. These commands build and inspect the package without installing it.

```sh
cargo xtask package
pacman -Qip target/dist/capswap-0.1.0-6-x86_64.pkg.tar.zst
```

**Migrating from the old Makefile install** — Quit the tray. Before installing the first package, run `sudo make uninstall` in the old checkout, using the original prefix (default `/usr/local`). If you already updated the checkout, use a separate checkout of the old version, e.g. `git worktree add --detach ../capswap-legacy cb464a4`. Run the old uninstall there. This preserves `/etc/capswap/enabled` and removes the old authorization. The old executable can shadow `/usr/bin/capswap`, the old policy can conflict with pacman and a leftover `90-capswap.rules` could try to start the retired helper. Never run the old uninstall after installing the package.

If you installed the package before removing the Makefile installation, check for [leftover launchers, rules and grants](docs/testing.md#leftovers-after-a-makefile-install).

**Upgrading from 0.1.0-4 or earlier** — Quit the old tray. Note the keyboards with SAVED on, or consult the old `/etc/capswap/enabled` list. Pacman removes the old packaged replay rule. The new backend leaves the legacy list untouched and never reads it. No changes to keyd or your existing polkit grant are needed for this migration.

Install or upgrade with pacman. Use the exact package filename printed by xtask for your version.

```sh
sudo pacman -U ./target/dist/capswap-0.1.0-6-x86_64.pkg.tar.zst
/usr/bin/capswap status
```

If you previously installed `capswap-cli`, allow pacman to remove the conflicting package. Both used the same executable path.

After upgrading, run `/usr/bin/capswap on internal` for a previously swapped built-in AT keyboard, or `/usr/bin/capswap on ID` for each keyboard you want swapped. **Do this even when LIVE already says on.** The explicit command creates the native rule without toggling the keys. Check `capswap status` for SAVED on and LIVE on. Repeat for absent devices when reconnected. The old IDs contain hashes and cannot reliably reconstruct rules for offline devices. Start the new tray after migration.

### Authorization

The default mode reads locally and asks for administrator authentication through polkit for changes or manual verification in an active local session. Run a desktop polkit agent or use `sudo capswap status` and `sudo capswap switch ID`. A normal status query never substitutes a saved value for a protected live reading.

To allow passwordless use for **one named account**, run the following once after installing the package.

```sh
sudo capswap access grant "$USER"
```

The CLI and tray can then read and change mappings in that account's active local sessions. Any process running there as the authorized account can request the same limited operations. A new grant replaces the previous account. The local grant and native rules survive future package upgrades. To revoke the grant, run `sudo capswap access revoke "$USER"` with the authorized name. Quit and restart the tray after changing access or upgrading to end any already-authorized read stream.

The Linux tray waits for a StatusNotifierItem host such as Waybar with its tray module or KDE Plasma. GNOME may need an extension. If your desktop has no tray host, the program keeps waiting without opening a window. Run the tray as a regular user. Optionally add `/usr/bin/capswap tray` to your desktop's login startup list. Boot and hotplug persistence work with the tray closed and need no capswap service.

## Use

```sh
capswap tray
```

Click the double-arrow icon to open the switch panel. Closing the panel keeps the tray running. **Quit** stops the tray and its status reader.

- **Independent** starts with one switch per verified keyboard. Clicking **Linked** uses their common live state, or asks for **All on**, **All off** or **Cancel** when they differ. Verify unknown states first.
- **Linked** shows one shared switch. New keyboards follow the target while the tray runs, even with the panel closed. A change writes each affected keyboard’s own native rule. Normal polkit authorization applies. Expand the group to check individual readings.
- Returning to **Independent** performs no writes. Current mappings stay in effect. Quitting ends the link and the next tray starts independently. There is no saved link setting or copy of earlier mappings.

Run these CLI commands in another terminal. Each of the last three commands changes the mapping.

```sh
capswap list
capswap status internal
capswap on internal
capswap switch internal
capswap off internal
```

Use an exact ID from `list`, or `internal` for the built-in AT keyboard. Without an ID, a change requires exactly one connected keyboard. `on` and `off` set a specific state. `switch` inverts the **live** state. Use explicit settings in scripts.

To change all currently attached keyboards once, use `capswap on --all` or `capswap off --all`. Use `capswap switch --all` only when every keyboard has the same verified state. Each batch uses one authorization. The CLI does not join or alter a running tray's in-memory link. An external change can leave the group out of sync. Check the readings and choose **Reapply to all** or unlink.

| Status | Meaning |
| --- | --- |
| SAVED | Recognized native swap rule for this keyboard (on), absent (off), or unreadable / different (unknown) |
| LIVE on / off | Both keycodes were read back as swapped / normal |
| mixed | Interfaces disagree. Inspect them before using an explicit `on` or `off` |
| custom | At least one key has an unrelated mapping. capswap refuses to overwrite it |
| unknown | Read failed. Check the node and error shown in the panel or on stderr |

Only a verified normal or swapped state gets a switch. If a keyboard cannot be read, its row shows the reason. The panel refreshes about once a second and never substitutes the saved preference for a live reading. A helper authorized for live queries accepts no commands and stops when the tray closes. Each change uses a separate, short-lived helper. Polkit checks every request, including passwordless ones.

## What persists

Linux uses systemd-udev with the keyboard builtin and an accessible udev device database. On creates a root-owned `/etc/udev/rules.d/90-capswap-<fingerprint>.rules` per keyboard. Off removes that exact generated rule. A conflicting or edited file is left alone. No program runs from a rule. Mapping changes are applied and verified immediately through evdev. Device initialization at boot and later connections use the native rules. Firmware and early disk-unlock screens are outside their scope.

- AT keyboards use their physical path and translated/raw type. Ordinary USB rules match the model, controller, full port chain and keyboard interfaces. Serial numbers can still distinguish CLI IDs. A replacement of the same model in the same slot inherits the rule even with a different serial.
- Two identical USB devices on different ports get independent switches. Moving cables can change the slot. A transparent KVM behaves like a hub. A combined input endpoint has only one switch.
- Bluetooth and receiver children require a usable unique identifier. Ambiguous devices, unreliable selectors and unsupported keymaps are rejected. Some HID layouts and I²C keyboards are unsupported.

## Uninstall

Quit the tray. Use `sudo capswap off ID` for each keyboard you want to restore, including disconnected ones when you reconnect them. Revoke any local grant with `sudo capswap access revoke "$USER"` before removal. Then run `sudo pacman -R capswap`. Pacman leaves the local files under `/etc` alone. **Native rules continue to work even after uninstall.** For devices you cannot reconnect, review and remove only the relevant generated rules, then run `sudo udevadm control --reload`. Reloading rules alone does not reset the current kernel mapping.

## Development

```sh
cargo xtask check
cargo xtask stage --destdir ./target/stage
cargo xtask package --format arch
```

Checks include formatting, Clippy, Rust tests, staging tests and generated udev rule validation when `udevadm` is available on Linux. Staging requires an empty or new directory. Arch packaging enables RELR compression for the final executable and requires glibc 2.36 or newer. Plain Cargo builds and generic staging use the toolchain’s default linker settings. The `deb`, `rpm`, `dmg` and `exe` formats are reserved and currently return an unsupported error. See [architecture](docs/architecture.md) and [hardware checks](docs/testing.md).

The capswap source is [MIT licensed](LICENSE). The GUI uses Slint under its [royalty-free desktop license](packaging/LicenseRef-Slint-Royalty-free-2.0.md).
