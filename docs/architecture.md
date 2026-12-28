# Architecture

## Runtime boundaries

The entry point selects `platform::Native` at compile time. Runtime target selection lives in `src/platform/mod.rs`. Both frontends share `app::Application` and the contracts in `model`. There is no runtime backend registry.

| Interface | Responsibilities |
| --- | --- |
| `Platform` | Assemble a backend and an authorization provider, handle private and administrative commands, supply platform help, and prepare the tray host. |
| `Backend` | Discover keyboards, resolve platform aliases, read live and saved state, apply and persist changes, and report conflicts. |
| `Authorization` | Decide whether an operation runs locally or is delegated. Track pending changes and optional privileged reads without blocking the tray. |

The CLI parses public commands and formats responses. The tray presenter converts snapshots into rows and resolves clicks by device ID. Slint owns the icon, timer, window and event loop. Closing the panel keeps the icon alive. Only a tray invocation runs the platform's tray preparation hook. On Linux this waits for the session bus watcher at login, then Slint handles subsequent re-registration.

## Request flow

Both frontends submit a typed `Operation`. CLI calls wait for a result. A tray click submits the explicit desired state for one verified device and returns to the event loop. When authorization delegates a request, the application never repeats it locally. An explicit CLI switch resolves its target under the backend's settings lock. A pending write hides the switches until a fresh reading arrives.

A platform can consume a private command or return a validated `Entry::Restricted` for local execution. The latter can only carry a list or update operation. It bypasses delegation and cannot reach public command parsing, account administration or a tray launch. Linux owns the `internal` alias, udev replay, polkit helper and local grant commands.

## Adding a platform

Implement `Platform` with the appropriate `Backend` and `Authorization` types and select it in `src/platform/mod.rs`. A machine-wide mapping can use one logical keyboard. Windows and macOS currently share a placeholder that reports an unsupported backend.

Return `ApplyResult::RestartRequired` for a deferred change. Subsequent snapshots must set `restart_required` while that change is pending. Keep the saved target and observed mapping separate. The CLI reports both values, and the tray disables the switch while showing the observed position and the target after restart. A mismatch alone does not establish a pending restart. Linux verifies changes immediately and never sets this flag.

## Linux authorization

Both frontends use `platform::linux::access` to run `/usr/bin/pkexec <helper-path> __manage …`. The helper checks effective UID 0, accepts only live queries, a read-only watch and `on`, `off` or `switch`. It validates selectors and lets the backend resolve IDs against newly enumerated devices. It cannot launch the GUI, run a program, replay a udev event or accept a device path. A root CLI call runs directly. A denied write is never retried.

The package owns the system action. Local administrators opt in to passwordless access for one account with `sudo capswap access grant USER`. The Linux platform handles grant and revoke before public command parsing. They require root and are excluded from the restricted helper's allowlist.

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
