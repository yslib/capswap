# Architecture

## Extension points

- `model` defines the keyboard snapshot, mapping states, actions and backend contract.
- `cli` handles argument validation and tab-separated output. The executable selects a platform and routes private udev and read-only status invocations before starting any UI.
- `tray::Presenter` derives a menu from observed snapshots. `tray::View` owns rendering and event dispatch. The GTK/AppIndicator adapter is the only code that loads GUI symbols. A unified renderer can implement the same interface without depending on Linux key handling.
- `Authorization` separates permission requests from the presenter. The Linux implementation launches a fresh process for a change. A separate optional read-only child publishes live device snapshots to the tray through a pipe. It has no command channel.
- `platform::linux` implements `Backend`. Future Windows and macOS backends can expose a single machine-wide keyboard. Unsupported platforms currently return an explicit error.

## Identity and state

Discovery groups the current sysfs nodes by physical parent before assigning preferences. Each open checks the event node's character device number and current sysfs instance, because Linux can reuse an event number. An ID identifies a preference slot. It is never passed to the filesystem as a path.

The renderer treats saved state and the current keymap separately. Only the latter drives checkmarks. Inconsistent or inaccessible maps have distinct labels. A click carries the selected ID and an explicit target. The privileged command resolves that ID again.

## Commit path

1. Lock the settings directory across CLI, tray writes and hotplug replay.
2. Resolve a single keyboard, then open and preflight the applicable interfaces. Reject third-party assignments, ambiguous IDs and changes while a target key is held.
3. Apply both keycodes to each interface and verify the result. Keep the original codes for rollback. Linux provides one ioctl per key, so a transaction cannot be atomic across devices.
4. Persist the enabled set through a synced staging file and rename. A failed write, verification or pre-rename save triggers best-effort rollback. An unplug, power loss or forced termination can interrupt recovery.
5. At hotplug, udev runs the same binary only for the arriving node. Replay sets a target idempotently and never toggles a sibling interface.

The mapping code does not consume input events, grab devices or inject keystrokes. The key-state ioctl only checks whether the two keys are currently held.
