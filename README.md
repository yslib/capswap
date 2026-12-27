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

## Install on Linux

The CLI requires a supported evdev driver. Boot and hotplug persistence use udev. The tray publishes a StatusNotifierItem via GLib/GIO and opens a native GTK 3 panel. It does not load either AppIndicator library. It needs a tray host such as Waybar with its tray module or KDE Plasma. GNOME may need the AppIndicator extension.

On Arch install `gtk3`, `glib2` and `polkit` for the tray. Standard interactive authorization needs a desktop polkit agent. Passwordless access needs polkit and `pkexec` even for the CLI-only build. Neither mode depends on keyd, a virtual keyboard or a capswap service.

### Choose an authorization mode

After each pull, run `make build` as your regular user, then run **one** install command. Install targets copy a prebuilt executable. They reject the default release binary when sources are newer and keep the existing installation intact.

| Command | Tray | CLI |
| --- | --- | --- |
| `sudo make install` | Verify protected state on request. Authenticate each change. | Local reads. Authenticate changes via pkexec or use sudo directly. |
| `sudo make install-user` | Automatically verify live state and change mappings without prompts. | Read and change mappings without sudo or prompts. |

The second mode grants **one account** access in its active local sessions. It uses the login that invoked sudo. An administrator can choose an account with `sudo make install-user CAPSWAP_USER=alice`. Another user install replaces the previous grant. Any program running as the authorized user in that session can request the same operations. Changes affect the whole machine, including subsequent logins.

Use the installed executable (default `/usr/local/bin/capswap`). A checkout build can also delegate to that same installed helper. Only the installed helper receives the grant. Reinstall after a backend change to update the helper. Remote and inactive sessions are outside the grant. For administrative access use `sudo capswap status` or `sudo capswap switch ID`. To revoke passwordless access run `sudo make install` again. Restart the tray after changing modes or updating the executable.

For CLI only, use `make cli` followed by `sudo make install-cli` or `sudo make install-cli-user`. A standard CLI-only installation can use sudo without polkit. The installer places the binary under `/usr/local/bin`, a rule in `/etc/udev/rules.d` and, for a tray build, an application launcher. It reloads rules without re-triggering existing devices. Use `PREFIX=/usr` for a distro package or `DESTDIR` to stage files. No startup item is needed for the mapping.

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

Run `sudo capswap off ID` for each attached keyboard you want to restore, then `sudo make uninstall`. Quit the tray first. Uninstalling removes the udev rule, polkit files, access hint, binary and launcher. It preserves saved preferences. Current kernel mappings last until explicitly restored or until the device is reinitialized.

## Development

`make check` runs rustfmt, Clippy, tests with and without the tray, udev rule verification and staged install tests. Node.js and xmllint enable additional policy checks when available. The tests require no root access or live keyboard. See [architecture](docs/architecture.md) and [hardware checks](docs/testing.md).

MIT licensed.
