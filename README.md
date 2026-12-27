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

**Already using keyd?** The LIVE column and tray checkmarks show the physical keyboard's kernel keymap. keyd, compositor XKB options and application shortcuts can transform those keys again. For example, keyd can swap the two keys while the physical keymap reads `off`. A second swap may cancel the first. capswap warns about a detected keyd virtual keyboard and never edits or stops keyd. See the [test plan](docs/testing.md) for an isolated trial.

## Install on Linux

The CLI requires a supported evdev driver. Boot and hotplug persistence use udev. The optional tray loads GTK 3 and Ayatana AppIndicator (or the older GTK 3 AppIndicator) at runtime. It requires a tray host such as Waybar with its tray module or KDE Plasma. GNOME may need the AppIndicator extension. The tray uses `pkexec` and your desktop's polkit agent for authorization. No dependency on keyd, a virtual keyboard or a custom system service.

On Arch the GUI packages are `gtk3`, `libayatana-appindicator` and `polkit`, plus a polkit agent for the desktop. CLI commands work without these GUI packages.

```sh
make build
sudo make install
capswap
```

For CLI only, use `make cli` followed by `sudo make install-cli`. The installer places the binary under `/usr/local/bin`, a rule in `/etc/udev/rules.d` and, for a tray build, an application launcher. It reloads rules without re-triggering existing devices. Use `PREFIX=/usr` for a distro package or `DESTDIR` to stage files. No startup item is needed for the mapping.

## Use

```sh
capswap list
sudo capswap status internal
sudo capswap on internal
sudo capswap switch internal
sudo capswap off internal
```

Use an exact ID from `list`, or `internal` for the built-in AT keyboard. Without an ID, a change requires exactly one connected keyboard. `on` and `off` set a specific state. `switch` inverts the **live** state. Use explicit settings in scripts.

| Status | Meaning |
| --- | --- |
| SAVED | Whether capswap will apply the swap when this keyboard reappears |
| LIVE on / off | Both keycodes were read back as swapped / normal |
| mixed | Interfaces disagree. Inspect them before using an explicit `on` or `off` |
| custom | At least one key has an unrelated mapping. capswap refuses to overwrite it |
| unknown | The map could not be read. Check permission or driver support |

Only a verified normal or swapped state gets a checkbox. A different saved setting is shown separately. During authorization, failed reads or a stale status stream, the tray withholds unverified checkmarks. The menu refreshes about once a second. A helper authorized for live queries accepts no commands and stops when the tray closes. Changes use separate, short-lived authorization requests.

## What persists

The root-owned file `/etc/capswap/enabled` holds the IDs with swapping enabled. New keyboards keep their existing maps. The udev rule reapplies an enabled setting on device arrival, including normal boot before the desktop session. Firmware and early disk-unlock screens are outside its scope.

- An AT keyboard uses its serio port. USB IDs include the controller, full port chain, vendor, product and a serial fingerprint when available. Two identical keyboards on different ports get independent switches, even with duplicate serials.
- Multiple keyboard interfaces on one ordinary USB device share a switch. A KVM that exposes the real devices works like a hub. Moving a cable may give a keyboard a new ID. Replacing an identical serial-less device on the same port may reuse its preference.
- Bluetooth HID support requires a usable unique identifier. A receiver or KVM exposing one combined keyboard can only provide one switch. Unresolved ID collisions are marked ambiguous and cannot be changed together.
- The current backend supports AT translated/raw set 2 and standard USB/Bluetooth HID keymaps. Some drivers, report layouts and I²C keyboards are unsupported.

## Uninstall

Run `sudo capswap off ID` for each attached keyboard you want to restore, then `sudo make uninstall`. Uninstalling removes the rule, binary and launcher. It preserves saved preferences. Current kernel mappings last until explicitly restored or until the device is reinitialized.

## Development

`make check` runs rustfmt, Clippy, tests with and without the tray, and udev rule verification. The tests require no root access or live keyboard. See [architecture](docs/architecture.md) and [hardware checks](docs/testing.md).

MIT licensed.
