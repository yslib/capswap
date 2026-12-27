# capswap

Swap **Caps Lock** and **Left Ctrl** on individual Linux keyboards. Right Ctrl keeps its own keycode. A laptop keyboard and an external keyboard can use different layouts at the same time.

One executable provides the CLI, tray, and a short udev action. The kernel performs the remap. Closing the tray leaves the keymaps in place. Windows and macOS have a reserved backend interface only.

## Try it without changing anything

Build with stable Rust 1.89 or newer. Run these commands from the checkout.

```sh
cargo build --release --locked
./target/release/capswap list
sudo ./target/release/capswap status
./target/release/capswap tray
```

The first two queries are read-only. Opening the tray does not apply a mapping. On desktops where the keyboard devices are protected, choose **Verify keyboard state…** to authorize a read-only helper. Run the tray as your normal user.

**Already using keyd?** The LIVE column and tray switches show the physical keyboard's kernel keymap. keyd, compositor XKB options and application shortcuts can transform those keys again. For example, keyd can swap the two keys while the physical keymap reads `off`. A second swap may cancel the first. capswap warns about a detected keyd virtual keyboard and never edits or stops keyd. See the [test plan](docs/testing.md) for an isolated trial.

## Install on Arch Linux

Build on x86_64 Arch as a normal user with Rust 1.89+ and `base-devel`. The default package contains both the CLI and tray. It requires `systemd` for udev, `polkit` for pkexec, `glib2` and `gtk3`. Have those packages available for makepkg's dependency checks. The commands below build and inspect the package without installing it.

```sh
cargo xtask package
pacman -Qip target/dist/capswap-0.1.0-1-x86_64.pkg.tar.zst
```

**Migrating from the old Makefile install** — Quit the tray. Before installing the first package, run `sudo make uninstall` in the old checkout, using the original prefix (default `/usr/local`). If you already updated the checkout, use a separate checkout of the old version, e.g. `git worktree add --detach ../capswap-legacy cb464a4`. Run the old uninstall there. This preserves `/etc/capswap/enabled` and removes the old authorization. The old executable can shadow `/usr/bin/capswap`, the old policy can conflict with pacman and a same-name rule in `/etc/udev/rules.d` overrides the packaged rule. Never run the old uninstall after installing the package.

Install or upgrade with pacman. Use the exact package filename printed by xtask for your version.

```sh
sudo pacman -U ./target/dist/capswap-0.1.0-1-x86_64.pkg.tar.zst
/usr/bin/capswap status
```

For a smaller CLI-only package, use `cargo xtask package --cli-only` and install the resulting `capswap-cli` package instead. It omits the GTK and GIO dependencies and desktop launcher. Both variants install the same command, udev rule and polkit action. Choose one per machine. Arch reloads udev rules through its existing pacman hook. Reconnect a device or reboot to replay a saved mapping on a fresh device.

### Authorization

The default mode reads locally and asks for administrator authentication through polkit for changes or manual verification in an active local session. Run a desktop polkit agent or use `sudo capswap status` and `sudo capswap switch ID`. A normal status query never substitutes a saved value for a protected live reading.

To allow passwordless use for **one named account**, run the following once after installing the package.

```sh
sudo capswap access grant "$USER"
```

The CLI and tray can then read and change mappings in that account's active local sessions. Any process running there as the authorized account can request the same limited operations. A new grant replaces the previous account. The grant and mappings survive package upgrades. To revoke the grant, run `sudo capswap access revoke "$USER"` with the authorized name. Quit and restart the tray after changing access or upgrading to end any already-authorized read stream.

The tray needs a StatusNotifierItem host such as Waybar with its tray module or KDE Plasma. GNOME may need an extension. Run the tray as a regular user. Optionally add `/usr/bin/capswap tray` to your desktop's login startup list. Boot and hotplug persistence work with the tray closed and need no capswap service.

## Use

```sh
capswap tray
```

Click the keyboard icon to open the switch panel. Closing the panel keeps the tray running. **Quit** stops the tray and its status reader.

Run these CLI commands in another terminal. Each of the last three commands changes the mapping.

```sh
capswap list
capswap status internal
capswap on internal
capswap switch internal
capswap off internal
```

Use an exact ID from `list`, or `internal` for the built-in AT keyboard. Without an ID, a change requires exactly one connected keyboard. `on` and `off` set a specific state. `switch` inverts the **live** state. Use explicit settings in scripts.

| Status | Meaning |
| --- | --- |
| SAVED | Whether capswap will apply the swap when this keyboard reappears |
| LIVE on / off | Both keycodes were read back as swapped / normal |
| mixed | Interfaces disagree. Inspect them before using an explicit `on` or `off` |
| custom | At least one key has an unrelated mapping. capswap refuses to overwrite it |
| unknown | Read failed. Check the node and error shown in the panel or on stderr |

Only a verified normal or swapped state gets a switch. If a keyboard cannot be read, its row shows the reason. The panel refreshes about once a second and never substitutes the saved preference for a live reading. A helper authorized for live queries accepts no commands and stops when the tray closes. Each change uses a separate, short-lived helper. Polkit checks every request, including passwordless ones.

## What persists

The root-owned file `/etc/capswap/enabled` holds the IDs with swapping enabled. New keyboards keep their existing maps. The udev rule reapplies an enabled setting on device arrival, including normal boot before the desktop session. Firmware and early disk-unlock screens are outside its scope.

- An AT keyboard uses its serio port. USB IDs include the controller, full port chain, vendor, product and a serial fingerprint when available. Two identical keyboards on different ports get independent switches, even with duplicate serials.
- Multiple keyboard interfaces on one ordinary USB device share a switch. A KVM that exposes the real devices works like a hub. Moving a cable may give a keyboard a new ID. Replacing an identical serial-less device on the same port may reuse its preference.
- Bluetooth HID support requires a usable unique identifier. A receiver or KVM exposing one combined keyboard can only provide one switch. Unresolved ID collisions are marked ambiguous and cannot be changed together.
- The current backend supports AT translated/raw set 2 and standard USB/Bluetooth HID keymaps. Some drivers, report layouts and I²C keyboards are unsupported.

## Uninstall

Quit the tray. To restore attached keyboards, run `sudo capswap off ID` for each one you want to reset. Revoke any local grant with `sudo capswap access revoke "$USER"` before removal. Then run `sudo pacman -R capswap` (or `capswap-cli`). Pacman removes its files under `/usr`. It leaves administrator settings in `/etc` alone, including saved preferences and any unrevoked grant, which can become active again on reinstall. Current kernel maps last until explicitly restored or the device is reinitialized.

## Development

```sh
cargo xtask check
cargo xtask stage --destdir ./target/stage
cargo xtask package --format arch
```

Checks include formatting, Clippy, Rust tests with and without the tray, staging tests and udev rule validation on Linux. Staging requires an empty or new directory. Add `--cli-only` at the end of a stage or package command for a CLI build. The Arch recipe wraps the local staged binary in a package. The `deb`, `rpm`, `dmg` and `exe` formats are reserved and currently return an unsupported error. See [architecture](docs/architecture.md) and [hardware checks](docs/testing.md).

MIT licensed.
