# Architecture

See the [design and development guide in Chinese](design.md) for worked examples, implementation constraints and links to source files and tests.

## Runtime boundaries

The entry point selects `platform::Native` at compile time. The platform alias lives in `src/platform/mod.rs`. Both frontends share `app::Application` and the contracts in `model`. There is no runtime backend registry.

| Interface | Responsibilities |
| --- | --- |
| `Platform` | Assemble a backend and an authorization provider, handle private and administrative commands, supply platform help, and prepare the tray host. |
| `Backend` | Discover keyboards, resolve platform aliases, report linking capabilities, read live and native settings, apply changes and report conflicts. |
| `Authorization` | Decide whether an operation runs locally or is delegated. Track pending changes and optional privileged reads without blocking the tray. |

The CLI parses public commands and formats responses. The tray presenter converts snapshots into rows and resolves clicks by device ID. Slint owns the icon, timer, window and event loop. Closing the panel keeps the icon alive. Only a tray invocation runs `Platform::prepare_tray` before icon creation and `Platform::tray_created` after Slint creates its context, before any panel opens. Linux waits for the session bus watcher in the first hook and sets the XDG application ID in the second. Slint handles subsequent re-registration.

Each `Keyboard` snapshot carries native write restrictions in `access`. Both frontends preserve known live readings when the backend returns `WriteAccess::ReadOnly(reason)`. An unknown saved preference alone says nothing about write access. Selection ambiguity, mapping validity and deferred activation remain separate checks. The transaction always checks current conditions again.

All three backends pass the destinations of physical Caps Lock and left Ctrl to `Mapping::from_pair` in that order. Each backend supplies its own key codes and validates its native format. Only identity and a complete swap can be edited. Linux and macOS also share [device name and serial handling](../src/platform/identity.rs) while choosing their own hardware identifiers.

## Request flow

Both frontends submit a typed `Operation`. A CLI command waits for a response. A tray click requests an explicit value for one verified keyboard or the group and returns to the event loop. A pending write hides the switches until another reading arrives. Delegated operations never run a second time locally.

`Operation::Update(Action, Target)` carries the user's selection through authorization. An omitted ID means `Target::Only`, an explicit ID means `Target::Id`, and only `--all` or a group action produces `Target::All`. The CLI and helpers share the verbs defined by `Action`. Each helper still validates its own argument list and allowed targets. Each batch uses one authorization.

For per-device updates, `Target::select` borrows the whole nonempty inventory or a single matching entry inside the write transaction. Missing and ambiguous selections fail. `Action::resolve` inverts a unanimous, known live state for `switch`. A next-boot backend resolves `switch` against the stored setting instead. Explicit sets skip this toggle read. The backend still checks for conflicting assignments and verifies native writes.

A platform can consume a private command or return a validated `Entry::Restricted` for local execution. The latter can only carry a list or update operation. It bypasses delegation and cannot reach public command parsing, account administration or a tray launch. Linux owns the `internal` alias, udev rule generation, polkit helper and local grant commands.

## Session linking

`Backend::link_capability` defaults to `IndependentOnly`. Linux and macOS offer `Switchable`. `SystemWide` reports `LinkedOnly`. The tray shows one system setting with its own live diagnostic and no mode selector or hotplug session.

The tray owns the link target and the set of observed attachments. They live only in the presenter. Linking adopts a unanimous live value without writing. For differing verified values or an empty inventory, the user chooses a target or cancels. An empty inventory needs no write. Local success commits the target immediately. For a delegated batch, the session remembers the target and the attachments at submission, then commits them on successful helper exit. Cancellation preserves the previous session. A later snapshot failure cannot reverse a successful change or supply a switch position. Unlinking discards the session without touching the devices. A separate CLI process can change the mappings but has no access to this session.

While linked, a new verified attachment that disagrees with the target gets one update attempt. If the first editable reading agrees with the target but the saved value disagrees, the tray watches for delayed restoration for three seconds. It makes one attempt if live changes to that saved value while the preference remains unchanged. A transient instance token distinguishes reconnections between polls. The tray keeps polling with the panel closed. External changes and failed writes stay visible for manual reconciliation. There is no automatic retry loop. Only unanimous live readings determine the group switch position.

## Adding a platform

Select the native implementation in [platform/mod.rs](../src/platform/mod.rs). Keep construction and `link_capability` free of device and desktop access so help works without either.

- **One native setting.** Implement [`SystemSetting`](../src/platform/system_wide.rs) and use `SystemWide<S>` as the backend. `read` reports the saved value, live mapping, write access and pending restart. In `update`, acquire native write access, call `resolve` once with the setting being edited, preserve unrelated settings and return the actual result. The adapter exposes a single `system` ID. Omitted ID, that ID and `--all` reach the same transaction. An unrelated ID never opens a transaction.
- **Per-device settings.** Implement `Backend` directly. Re-enumerate under the write lock and use `Target::select` and `Action::resolve` there. Choose `Switchable` only if a batch can be applied as one request.
- **Authorization.** Choose `Direct` for fast, local calls. Supply `Authorization` for elevation or background work, including `pending` for asynchronous writes. Return `Verification::Local { can_verify: true }` only if `verify` can start a separate reader. The button appears only for unknown local readings.

Return `ApplyResult::RestartRequired` for a deferred change. Set `restart_required` only when the backend can confirm that a restart is pending. The tray then disables the switch while showing the observed position and the target after restart. A mismatch alone does not establish a pending restart.

## Windows Scancode Map

The [Windows backend](../src/platform/windows/native.rs) exposes one machine-wide setting through `SystemWide`. The registry describes the next boot. It cannot establish the active mapping or a pending restart. LIVE stays `unknown`. For a known SAVED value, `WriteAccess::OnRestart` allows the tray to offer an explicit action for the next restart without a live switch. A request that already matches SAVED returns `AlreadySaved`.

The [map parser](../src/platform/windows/scancode.rs) follows the [Windows scan code mapper format](https://learn.microsoft.com/en-us/previous-versions/windows/hardware/hid/keyboard-and-mouse-class-drivers#scan-code-mapper-for-keyboards). It treats an absent value as off and rejects malformed maps and duplicate sources. A partial swap or a custom assignment of Caps Lock (`003A`) or Left Ctrl (`001D`) makes the setting read-only. Edits preserve all other source entries, including Right Ctrl (`E01D`), in their original order.

Reads run locally. When a change needs elevation, [the launcher](../src/platform/windows/elevate.rs) asks UAC to run the same executable with a fixed update command. The writer reports its result through a private exit code. The caller checks it against a fresh read of SAVED. The CLI waits synchronously and the tray waits on a worker thread. The writer re-reads `Scancode Map` under `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layout` in a [registry transaction](../src/platform/windows/registry.rs), parses it once and resolves the action. A matching setting skips serialization and writing. Otherwise the writer verifies the new bytes before committing. Removing the last mapping deletes only that value. Transaction failures never fall back to an unprotected write.

## macOS HID services

The [macOS backend](../src/platform/macos/mod.rs) selects primary HID keyboard services. This excludes media interfaces on composite keyboards that also declare the keyboard usage. The registry ID distinguishes attachments and the CLI ID selects a connected keyboard. Neither determines where macOS saves the swap. The [selection rules](../src/platform/macos/keyboard.rs) retain the built-in alias even when the model is missing.

[Native preference lookup](../src/platform/macos/saved.rs) dynamically loads the private MachineSettings symbols `ModifierMappingKey` and `createKeyForKeyboard` used by KeyboardSettings. It accepts only the expected `com.apple.keyboard.modifiermapping` namespace. The system chooses the suffix, which can be shared by keyboards on different ports. Unavailable keys and collisions block writes. The [Core Foundation preferences API](https://developer.apple.com/documentation/corefoundation/cfpreferencessetvalue%28_%3A_%3A_%3A_%3A_%3A%29) reads and writes the current user's global, current-host domain. One synchronization covers the domain for a whole listing. A failed synchronization invalidates saved readings and blocks writes. Removing the last pair removes that preference. macOS handles reapplication.

[IOKit](../src/platform/macos/hid.rs) reads and writes `HIDKeyboardModifierMappingPairs` on the same service. Capswap resolves `IOHIDEventSystemClientCreateWithType` at runtime and prefers Apple's [Passive client](https://github.com/apple-oss-distributions/IOHIDFamily/blob/777ccd9698845aadf711e32d843c8c9b777431d9/HID/Headers/HIDEventSystemClient.h#L35-L56) for property access. If unavailable, it retains the Simple client with its restricted set of keys. Neither path registers for input events.

A native array takes precedence, including an empty array for the default mapping. If the property is null, Capswap looks for a single [keyboard filter record](https://github.com/apple-oss-distributions/IOHIDFamily/blob/777ccd9698845aadf711e32d843c8c9b777431d9/IOHIDEventSystemPlugIns/IOHIDKeyboardFilter.mm#L2755-L2792) in the same service's `ServiceFilterDebug`. Both mapping arrays must be present. The filter gives only source and destination codes, so this fallback refuses to reconstruct unrelated modifier dictionaries. Missing or malformed evidence leaves LIVE unknown, even when verifying a clear operation. Neither the saved preference nor a failed property read establishes the default mapping.

Apple's [HID filter](https://github.com/apple-oss-distributions/IOHIDFamily/blob/777ccd9698845aadf711e32d843c8c9b777431d9/IOHIDEventSystemPlugIns/IOHIDKeyboardFilter.mm#L1708-L1716) applies `UserKeyMapping` afterwards, so an existing assignment of either source there blocks a second remap. Capswap accepts an absent `UserKeyMapping` and never writes that property.

The CLI and tray lock the running executable for the transaction. This coordinates processes using the same binary without creating files. Preflight both layers for every target, preserving each layer's unrelated assignments independently. Apply and verify live changes before saving. Refresh the preference domain immediately before overwriting or rolling back a preference. Each write synchronizes the domain before readback. Refresh once more for the final cross-device check. On failure, reverse attempted writes when their values still match. Other tools can race these checks. No atomic commit spans IOKit and CFPreferences.

## Linux authorization

Both frontends use `platform::linux::access` to run `/usr/bin/pkexec <helper-path> __manage …`. The helper checks effective UID 0, accepts only live queries, a read-only watch and `on`, `off` or `switch`. It validates selectors and lets the backend resolve IDs against newly enumerated devices. It accepts no GUI requests, arbitrary commands or device paths. The backend invokes a fixed udevadm command when rules change. A root CLI call runs directly.

The package owns the system action. Local administrators opt in to passwordless access for one account with `sudo capswap access grant USER`. The Linux platform handles grant and revoke before public command parsing. They require root and are excluded from the restricted helper's allowlist.

- `/usr/share/polkit-1/actions/io.github.yslib.capswap.policy` binds the action to `/usr/bin/capswap` and the exact first argument `__manage`. The default for active local sessions is administrator authentication. Inactive and remote sessions are denied by default.
- `/etc/polkit-1/rules.d/49-capswap.rules` grants that action for the exact helper path, root target, named account and active local session. Any program running as that user in that session can request these operations.
- `/etc/capswap/access` contains the UID and installed path. It tells the tray and CLI when to request a live read through the installed helper. The hint itself confers no authority. Both frontends reject symlinks, non-root owners and writable paths outside root's control. A checkout build can also use the installed helper.

The grant command checks the account, packaged policy, protected executable and directory ownership. It serializes grant changes by locking the access directory. Each file is written by atomic replacement. If publishing the rule fails, it attempts to restore the previous hint. Revocation removes the matching rule first. Polkit authorizes a watch at launch. Quit the tray to stop a previously authorized reader. If a watch fails the tray returns to local readings. Opening the panel retries an installed grant once. A failed write is never retried automatically. While linked, each newly attached keyboard that needs a change can require its own authorization, even with the panel closed.

## Packaging

On x86_64 Arch Linux, [`cargo xtask package`](../xtask/src/main.rs) builds a single package for the CLI, tray and privileged helper. The `xtask` workspace member shares the application version and runs only at build time. The [Linux staging step](../xtask/src/linux.rs) builds the release binary with the locked dependencies and prepares the `usr/` tree. Both the desktop launcher and the polkit action reference `/usr/bin/capswap`.

The [Arch adapter](../xtask/src/arch.rs) enables packed relative relocations with `-Wl,-z,pack-relative-relocs` for the application. The [package recipe](../packaging/arch/PKGBUILD.in) requires glibc 2.36 or newer for this feature. The adapter archives the staged files, computes their checksum and renders a PKGBUILD in a private build directory. It runs `makepkg` and prints the resulting package path under `target/dist/`.

[Pacman handles installation and upgrades](usage.md#install-on-arch-linux). The package installs files under `/usr`. The local grant and per-keyboard udev rules live under `/etc` and persist across upgrades, reinstalls and removal.

After dependency updates, run `cargo tree --locked -d` to check whether Slint and Swash still share a single version of each font dependency, including `skrifa` and `read-fonts`.

## Identity and state

Discovery groups sysfs nodes by physical parent. Each open checks the character device number and current sysfs instance because Linux can reuse an event number. The CLI ID selects a connected device. It is never used as a filesystem path.

An enabled keyboard has one generated `/etc/udev/rules.d/90-capswap-<fingerprint>.rules`. The fingerprint selects the filename. The contents match actual device properties, validated against sysfs and the udev database. USB uses the model, controller, root hub revision, port chain and interfaces. Serial changes leave the same slot usable. Receiver children and Bluetooth devices also require a usable unique ID. AT keyboards use the physical path and translation type. Ambiguous slots cannot be modified.

SAVED reports the result of comparing the expected native rule to the installed file. A missing file means off. An unreadable or differing file means unknown. Only live evdev readings drive switches. Errors preserve the failing node and system error through the status pipe.

## Commit path

1. Lock the udev rules directory, enumerate the current devices and resolve one or all targets. Prepare the entire rule change set. Refuse unrecognized files or unsafe selectors.
2. Open every selected interface and read both original keycodes. Reject custom assignments and changes to held keys.
3. Apply both keycodes where needed and verify every interface. Record each successful write in memory so even a half-completed swap can be undone.
4. Publish each changed rule by synced replacement or removal. Sync the directory and reload udev once. On failure, attempt to restore the files, reload and undo the live writes. An unplug, power loss or forced termination can interrupt recovery. Linux has no multi-keyboard atomic operation.
5. On later device addition, udev matches the keyboard, sets both `KEYBOARD_KEY_*` properties and calls its own `keyboard` builtin on a separate rule line. This works during normal boot and hotplug without starting capswap. The immediate change does not need a synthetic device event.

The mapping code does not consume input events, grab devices or inject keystrokes. The key-state ioctl only checks whether the two keys are currently held.
