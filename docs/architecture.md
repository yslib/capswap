# Architecture

See the [design and development guide in Chinese](design.md) for design decisions, worked examples, compatibility constraints and a guide to the source and tests.

## Runtime boundaries

The entry point selects `platform::Native` at compile time. The platform alias lives in `src/platform/mod.rs`. Both frontends share `app::Application` and the contracts in `model`. There is no runtime backend registry.

| Interface | Responsibilities |
| --- | --- |
| `Platform` | Assemble a backend and an authorization provider, handle private and administrative commands, supply platform help, and prepare the tray host. |
| `Backend` | Discover keyboards, resolve platform aliases, report linking capabilities, read live and native settings, apply changes and report conflicts. |
| `Authorization` | Decide whether an operation runs locally or is delegated. Track pending changes and optional privileged reads without blocking the tray. |

The CLI parses public commands and formats responses. The tray presenter converts snapshots into rows and resolves clicks by device ID. Slint owns the icon, timer, window and event loop. Closing the panel keeps the icon alive. Only a tray invocation runs the platform's tray preparation hook. On Linux this waits for the session bus watcher at login, then Slint handles subsequent re-registration.

## Request flow

Both frontends submit a typed `Operation`. A CLI command waits for a response. A tray click requests an explicit value for one verified keyboard or the group and returns to the event loop. A pending write hides the switches until another reading arrives. Delegated operations never run a second time locally.

Only an explicit `--all` or a group action produces `Operation::All`. An omitted ID still requires exactly one keyboard. The backend resolves the selection and the target of a toggle under one lock. Toggling a group requires the same live value on every keyboard. A batch uses one authorization.

A platform can consume a private command or return a validated `Entry::Restricted` for local execution. The latter can only carry a list or update operation. It bypasses delegation and cannot reach public command parsing, account administration or a tray launch. Linux owns the `internal` alias, udev rule generation, polkit helper and local grant commands.

## Session linking

`Backend::link_capability` defaults to `IndependentOnly`. Linux offers `Switchable`. A system-wide backend can return `LinkedOnly` and implement `update_all` with a single system operation. The tray then shows a group switch without a mode selector.

The tray owns the link target and the set of observed attachments. They live only in the presenter. Linking adopts a unanimous live value without writing. For differing verified values or an empty inventory, the user chooses a target or cancels. An empty inventory needs no write. If a batch is needed, the session adopts the new target on the first ready snapshot after success. Unlinking discards the session without touching the devices. A separate CLI process can change the mappings but has no access to this session.

While linked, a new verified attachment that disagrees with the target gets one update attempt. A transient instance token distinguishes reconnections between polls. The tray keeps polling with the panel closed. External changes and failed writes stay visible for manual reconciliation. There is no automatic retry loop. Only unanimous live readings determine the group switch position.

## Adding a platform

Implement `Platform` with the appropriate `Backend` and `Authorization` types and select it in `src/platform/mod.rs`. A machine-wide mapping can use one logical keyboard. Windows and macOS currently share a placeholder that reports an unsupported backend.

Return `ApplyResult::RestartRequired` for a deferred change. Subsequent snapshots must set `restart_required` while that change is pending. Keep the saved target and observed mapping separate. The CLI reports both values, and the tray disables the switch while showing the observed position and the target after restart. A mismatch alone does not establish a pending restart. Linux verifies changes immediately and never sets this flag.

## Linux authorization

Both frontends use `platform::linux::access` to run `/usr/bin/pkexec <helper-path> __manage …`. The helper checks effective UID 0, accepts only live queries, a read-only watch and `on`, `off` or `switch`. It validates selectors and lets the backend resolve IDs against newly enumerated devices. It accepts no GUI requests, arbitrary commands, udev events or device paths. The backend invokes a fixed udevadm command when rules change. A root CLI call runs directly.

The package owns the system action. Local administrators opt in to passwordless access for one account with `sudo capswap access grant USER`. The Linux platform handles grant and revoke before public command parsing. They require root and are excluded from the restricted helper's allowlist.

- `/usr/share/polkit-1/actions/io.github.yslib.capswap.policy` binds the action to `/usr/bin/capswap` and the exact first argument `__manage`. The default for active local sessions is administrator authentication. Inactive and remote sessions are denied by default.
- `/etc/polkit-1/rules.d/49-capswap.rules` grants that action for the exact helper path, root target, named account and active local session. Any program running as that user in that session can request these operations.
- `/etc/capswap/access` contains the UID and installed path. It tells the tray and CLI when to request a live read through the installed helper. The hint itself confers no authority. Both frontends reject symlinks, non-root owners and writable paths outside root's control. A checkout build can also use the installed helper.

The grant command checks the account, packaged policy, protected executable and directory ownership. It serializes grant changes by locking the access directory. Each file is written by atomic replacement. If publishing the rule fails, it attempts to restore the previous hint. Revocation removes the matching rule first. Polkit authorizes a watch at launch. Quit the tray to stop a previously authorized reader. If a watch fails the tray returns to local readings. Opening the panel retries an installed grant once. A failed write is never retried automatically. While linked, each newly attached keyboard that needs a change can require its own authorization, even with the panel closed.

## Packaging

`cargo xtask` is a separate workspace member. It shares the package version with the application and has no runtime role. The default Cargo build still selects only capswap. The Linux staging step builds one locked release binary and prepares a new `usr/` tree. The launcher and polkit action both invoke that executable. Only a tray invocation initializes the GUI. Absolute paths refer to the installed system. The package contains neither local authorization grants nor udev rules.

The lockfile lets Slint and Swash share one version each of `skrifa` and `read-fonts`. Check for duplicates with `cargo tree --locked -d` after dependency updates. The Arch adapter passes `-Wl,-z,pack-relative-relocs` through `cargo rustc` only when linking the application. This keeps the glibc 2.36 requirement for packed relative relocations local to Arch packaging.

The Arch adapter computes a checksum over the staged tar archive and renders a local PKGBUILD in a private build directory. It invokes makepkg without installation flags and publishes the completed package under `target/dist`. The recipe uses the local payload and is intended for building from this checkout, not direct publication to the AUR. New Linux packagers can reuse staging. Other OS formats can add their own adapters at the format dispatcher without changing the keyboard backend.

## Identity and state

Discovery groups sysfs nodes by physical parent. Each open checks the character device number and current sysfs instance because Linux can reuse an event number. The CLI ID selects a connected device. It is never used as a filesystem path.

An enabled keyboard has one generated `/etc/udev/rules.d/90-capswap-<fingerprint>.rules`. The fingerprint selects the filename. The contents match actual device properties, validated against sysfs and the udev database. USB uses the model, controller, root hub revision, port chain and interfaces. Serial changes leave the same slot usable. Receiver children and Bluetooth devices also require a usable unique ID. AT keyboards use the physical path and translation type. Ambiguous slots cannot be modified.

SAVED reports the result of comparing the expected native rule to the installed file. A missing file means off. An unreadable or differing file means unknown. There is no separate list of enabled keyboards. Only live evdev readings drive switches. Errors preserve the failing node and system error through the status pipe.

## Commit path

1. Lock the udev rules directory, enumerate the current devices and resolve one or all targets. Prepare the entire rule change set. Refuse unrecognized files or unsafe selectors.
2. Open every selected interface and read both original keycodes. Reject custom assignments and changes to held keys.
3. Apply both keycodes where needed and verify every interface. Record each successful write in memory so even a half-completed swap can be undone.
4. Publish each changed rule by synced replacement or removal. Sync the directory and reload udev once. On failure, attempt to restore the files, reload and undo the live writes. An unplug, power loss or forced termination can interrupt recovery. Linux has no multi-keyboard atomic operation.
5. On later device addition, udev matches the keyboard, sets both `KEYBOARD_KEY_*` properties and calls its own `keyboard` builtin on a separate rule line. This works during normal boot and hotplug without starting capswap. The immediate change does not need a synthetic device event.

The mapping code does not consume input events, grab devices or inject keystrokes. The key-state ioctl only checks whether the two keys are currently held.
