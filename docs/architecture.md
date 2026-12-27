# Architecture

## Extension points

- `model` defines the keyboard snapshot, mapping states, actions and backend contract.
- `cli` handles argument validation and tab-separated output. The executable selects a platform and routes private udev and polkit invocations before starting any UI.
- `tray::Presenter` derives a panel from observed snapshots. `tray::View` owns rendering and event dispatch. The GIO adapter advertises a StatusNotifierItem with `ItemIsMenu=false`. Tray clicks present the GTK 3 window. GTK owns its switches and defers state changes until the next verified reading. Both adapters load dynamically. A unified renderer can implement the same interface without depending on Linux key handling.
- `Authorization` separates permission requests from the presenter. The Linux implementation launches a fresh process for a change. A separate optional read-only child publishes live device snapshots to the tray through a pipe. It has no command channel.
- `platform::linux` implements `Backend`. Future Windows and macOS backends can expose a single machine-wide keyboard. Unsupported platforms currently return an explicit error.

## Linux authorization

Both frontends use `platform::linux::access` to run `/usr/bin/pkexec <helper-path> __manage …`. The helper checks effective UID 0, accepts only live queries, a read-only watch (tray builds) and `on`, `off` or `switch`. It validates selectors and lets the backend resolve IDs against newly enumerated devices. It cannot launch the GUI, run a program, replay a udev event or accept a device path. A root CLI call runs directly. A denied write is never retried.

Standard installs use the system pkexec policy. The administrator can explicitly opt into a local account grant with `install-user` or `install-cli-user`. The installer checks the account and the ownership and permissions of the installation directories on live installs. It generates three files.

- `/usr/share/polkit-1/actions/io.github.yslib.capswap.policy` binds an action to the installed path and exact first argument `__manage`. All defaults deny access.
- `/etc/polkit-1/rules.d/49-capswap.rules` grants the action for that path, root target, named account and a local active session. Any process with the same user and session can request these operations.
- `/etc/capswap/access` contains the UID and installed path. The CLI and tray use this file to find the installed helper even when launched from a checkout. They reject symlinks, non-root owners and group- or world-writable paths. Only the installed path receives passwordless authorization. The helper trusts neither the hint nor the calling frontend for authorization.

The tray attempts automatic verification at startup. If the watch fails it returns to local readings with manual verification available. Opening the panel retries an installed grant once when there is no watcher. Background refreshes never repeat authorization prompts. Polkit authorizes a watch at launch. Quit and restart the tray to end that stream when changing modes. Standard installs and uninstall remove all three files without removing saved keyboard preferences.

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
