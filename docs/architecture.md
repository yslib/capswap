# Architecture

## Extension points

- `model` defines the keyboard snapshot, mapping states, actions and backend contract.
- `cli` handles argument validation and tab-separated output. The executable selects a platform and routes private udev and polkit invocations before starting any UI.
- `tray::Presenter` derives a panel from observed snapshots. It resolves switch events by keyboard ID against the last displayed snapshot. Only verified normal and swapped states allow changes. A pending operation hides switches until a fresh reading arrives.
- `tray::slint_view` owns the shared Slint `SystemTrayIcon`, window, timer and switches. A tray activation refreshes the data before showing the window. Closing the window keeps the icon alive. **Quit** ends the event loop. The UI never opens a device or starts a privileged process directly.
- `platform::linux::tray` waits for the session bus watcher at login. It subscribes before checking current ownership to avoid missing a startup event. Slint handles subsequent re-registration. No other platform needs the Linux D-Bus setup.
- `Authorization` separates permission requests from the presenter. The Linux implementation launches a fresh process for a change. A separate optional read-only child publishes live device snapshots to the tray through a pipe. It has no command channel.
- `platform::linux` implements `Backend`. Future Windows and macOS backends can expose a single machine-wide keyboard. Unsupported platforms currently return an explicit error.

## Linux authorization

Both frontends use `platform::linux::access` to run `/usr/bin/pkexec <helper-path> __manage …`. The helper checks effective UID 0, accepts only live queries, a read-only watch and `on`, `off` or `switch`. It validates selectors and lets the backend resolve IDs against newly enumerated devices. It cannot launch the GUI, run a program, replay a udev event or accept a device path. A root CLI call runs directly. A denied write is never retried.

The package owns the system action. Local administrators opt in to passwordless access for one account with `sudo capswap access grant USER`. The entry point handles grant and revoke directly. They require root and are excluded from the restricted helper's allowlist.

- `/usr/share/polkit-1/actions/io.github.yslib.capswap.policy` binds the action to `/usr/bin/capswap` and the exact first argument `__manage`. The default for active local sessions is administrator authentication. Inactive and remote sessions are denied by default.
- `/etc/polkit-1/rules.d/49-capswap.rules` grants that action for the exact helper path, root target, named account and active local session. Any program running as that user in that session can request these operations.
- `/etc/capswap/access` contains the UID and installed path. It tells the tray and CLI when to request a live read through the installed helper. The hint itself confers no authority. Both frontends reject symlinks, non-root owners and writable paths outside root's control. A checkout build can also use the installed helper.

The grant command checks the account, packaged policy, protected executable and directory ownership. It serializes local changes with the settings lock. Each file is written by atomic replacement. If publishing the rule fails, it attempts to restore the previous hint. Revocation removes the matching rule first. Polkit authorizes a watch at launch. Quit the tray to stop a previously authorized reader. If a watch fails the tray returns to local readings. Opening the panel retries an installed grant once. Background updates never repeat authorization prompts.

## Packaging

`cargo xtask` is a separate workspace member. It shares the package version with the application and has no runtime role. The default Cargo build still selects only capswap. The Linux staging step builds one locked release binary and prepares a new `usr/` tree. The launcher, udev rule and polkit action all invoke that same executable. Only a tray invocation initializes the GUI. Absolute paths in the launcher, policy and udev rule always refer to the installed system. No user settings or authorization rules go into the package.

The lockfile lets Slint and Swash share one version each of `skrifa` and `read-fonts`. Check for duplicates with `cargo tree --locked -d` after dependency updates. The Arch adapter passes `-Wl,-z,pack-relative-relocs` through `cargo rustc` only when linking the application. This keeps the glibc 2.36 requirement for packed relative relocations local to Arch packaging.

The Arch adapter computes a checksum over the staged tar archive and renders a local PKGBUILD in a private build directory. It invokes makepkg without installation flags and publishes the completed package under `target/dist`. The recipe uses the local payload and is intended for building from this checkout, not direct publication to the AUR. Arch's systemd hook reloads rules in `/usr/lib/udev/rules.d`. New Linux packagers can reuse staging. Other OS formats can add their own adapters at the format dispatcher without changing the keyboard backend.

## Identity and state

Discovery groups the current sysfs nodes by physical parent before assigning preferences. Each open checks the event node's character device number and current sysfs instance, because Linux can reuse an event number. An ID identifies a preference slot. It is never passed to the filesystem as a path.

The renderer treats saved state and the current keymap separately. Only the latter drives switches. Read errors preserve the failing node and system error through the status pipe. Inconsistent or inaccessible maps have distinct labels. A click carries the selected ID and an explicit target. The privileged command resolves that ID again.

## Commit path

1. Lock the settings directory across CLI, tray writes and hotplug replay.
2. Resolve a single keyboard, then open and preflight the applicable interfaces. Reject third-party assignments, ambiguous IDs and changes while a target key is held.
3. Apply both keycodes to each interface and verify the result. Keep the original codes for rollback. Linux provides one ioctl per key, so a transaction cannot be atomic across devices.
4. Persist the enabled set through a synced staging file and rename. A failed write, verification or pre-rename save triggers best-effort rollback. An unplug, power loss or forced termination can interrupt recovery.
5. At hotplug, udev runs the same binary only for the arriving node. Replay sets a target idempotently and never toggles a sibling interface.

The mapping code does not consume input events, grab devices or inject keystrokes. The key-state ioctl only checks whether the two keys are currently held.
