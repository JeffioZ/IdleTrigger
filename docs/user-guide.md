# User Guide

[简体中文](user-guide.zh-CN.md) · [Documentation Index](README.md) · [Screenshots](screenshots.md)

## Contents

- [Start and Exit](#start-and-exit)
- [Power Management](#power-management)
- [Automatic Tasks](#automatic-tasks)
- [Explorer Context Menu](#explorer-context-menu)
- [Day / Night Themes and Notifications](#day--night-themes-and-notifications)
- [Self-Update](#self-update)
- [Files and Saves](#files-and-saves)
- [Command Line](#command-line)

---

## Start and Exit

1. Place the EXE in a writable folder you intend to keep (required for in-place self-updates) and run it.
2. **Left-click** the tray icon to open or close the control panel (`Esc` also closes it).
3. **Right-click** the tray icon for **Open**, **Check for Updates**, and **Exit**.

- While a modal dialog is open, clicking the tray icon brings that dialog to the front.
- Only one GUI instance runs per Windows session, even if launched from another copy of the EXE.
- Enable **Start with Windows** in **Settings** if needed. If you later move the EXE, running it from the new location automatically repairs its startup path.
- Startup flags: `--minimized` starts with the panel hidden; `--delay=N` delays initialization by up to 60 seconds.
- Quick shortcuts in the panel: **Appearance** opens theme-linked wallpaper and cursor settings; **Lock-key notices** toggles directly on the panel (more options live in **Settings → Notifications**).

---

## Power Management

- **Stay Awake** prevents automatic system sleep. **Keep screen on** is a separate toggle.
  - Battery restrictions pause the effective state without changing your saved switch.
  - Optional **Pause while the screen is locked** suspends Stay Awake during screen lock and resumes it on unlock. Active battery or lock policies appear in the Stay Awake tooltip.
- **Timed Stay Awake** chips arm a temporary overlay for **30 minutes**, **1 hour**, or **2 hours** without touching your saved switch.
  - It expires automatically, clears on restart, and ends early when you click the armed chip again, click the cancel link on the status line, or turn Stay Awake off.
  - The panel status line and tray tooltip show what is keeping the PC awake (a task rule, or the remaining timed duration).
- **Idle Monitoring** tracks real Windows keyboard and mouse inactivity and starts a fresh countdown when enabled.
  - Any input, cancellation, or action change cancels an active countdown. Countdowns run for at least 10 seconds and can always be canceled.
  - **Enhanced idle detection** (off by default) handles machines where Windows' idle counter is periodically reset; ordinary input still resets the timer, and active status is noted on the panel.
- When both Stay Awake and Idle Monitoring are requested, **Stay Awake takes precedence**.

---

## Automatic Tasks

Open **New** in the panel's Automatic Tasks header, or go to **Manage → New**, to pick from built-in templates:

- Keep awake while a process runs
- Nightly shutdown / work-hour wakefulness
- Low-battery hibernation
- Shutdown in 30 minutes or 1 hour / sleep in 30 minutes
- Blank task

Templates prefill an editable form and only take effect after you save.

- **State tasks** temporarily request Stay Awake or Idle Monitoring.
- **Event tasks** trigger built-in Windows actions (lock, sleep, hibernate, shutdown, restart, turn off display, log off) on schedules, process events, lock/unlock, resume from sleep, or battery thresholds, always with a cancellable countdown of at least 10 seconds.
- **Process targets**: list entries match all instances by executable name; **Browse** matches an exact EXE path. The picker reads only names, counts, and file descriptions—it never launches files, saves PIDs, or inspects process memory.

<details>
<summary>Scheduling, scanning, and edge-case behavior</summary>

- **Delayed templates** store a concrete date and time (rounded up to the next minute) as a one-time task rather than restarting the delay on every launch. New or re-enabled one-time tasks must be in the future.
- **Process scanning** runs roughly every 5 seconds, so very short-lived processes may be missed. Process-start triggers establish a baseline (already-running processes do not fire). Process-exit triggers apply a 5-second grace period; failed scans do not imply all processes exited.
- **Search and sorting** in the process picker preserve checked targets, including items hidden by the current filter.
- **Scheduled process conditions** can either skip a blocked occurrence or wait until a deadline (repeated scans never extend the original deadline).
- **Time windows** crossing midnight use their starting weekday; equal start and end times cover the full selected day.
- **Battery rules** fire once when the percentage drops below the threshold and become ready again after charging back above it. Renaming a rule or changing its action does not reset that state.
- **Due window & checkpoints**: schedules stay due during the scheduled minute and the following minute (including after startup or resume); older misses are skipped. A scheduled action queues only after its occurrence checkpoint saves successfully; save failures skip that occurrence and show an error without retrying in the same session.
- **Disabling or editing a rule** cancels any outdated pending action. Tasks require IdleTrigger to be running and are not registered in Windows Task Scheduler.

</details>

---

## Explorer Context Menu

Open **Context Menu** from the panel to manage both built-in copy tools and custom rules. Its master switch applies immediately.

By default, everything lives inside one **IdleTrigger** menu: the **Copy Path** submenu at the top, followed by custom rules applicable to the selected location. Turn off **Group in an IdleTrigger submenu** under **Menu options** to show them separately.

### Copy Path

Reads the complete Explorer selection and writes once to the clipboard:

- Full paths, shortcut targets (for `.lnk` files), parent folders, file names, stems, or extensions.
- Preserves Explorer's order, joins multiple items with newlines by default (set `ctx_copy_separator = "space"` for spaces), and applies your quoting policy to each path.
- Folder-background copying uses the current folder. Unreadable paths abort cleanly instead of silently dropping items.

### Custom Rules

Create rules with a title, target program, scope, extension filter, arguments, icon, working folder, enabled state, and multi-selection mode:

- **Show for one item only** — hides the rule when multiple items are selected.
- **Run once per item** — launches once per item (Explorer normally caps this at 15 items).
- **Run once for all items** — launches the program once with the full selection (requires standalone `%*` in arguments; the target program must accept multiple path arguments).

Use `"%1"` (equivalent to `%L` / `%V`) for one path, or `%*` for all paths with automatic quoting. Use **Preview** to inspect sample expansion without running anything.

### Editor & Menu Options

- Double-click a row or press `Enter` / `F2` to edit; `Ctrl+S` saves; `Esc` returns and prompts if there are unsaved edits.
- Working folder (with native **Browse** picker), icon, and hidden-console toggle live under **Advanced options**. Switching to **Menu options** preserves an unfinished draft.
- **Menu options** saves immediately and controls grouping, copy tools, quoting, separators, and—on Windows 11—the classic context-menu switch (confirming restarts Explorer; turning it off removes the current-user classic-menu override, including one set by another tool; editing `ctx_win11_classic` in the file alone has no effect).

<details>
<summary>Rule validation, limits, and relocation details</summary>

- **Extension filters** accept simple extensions such as `*.txt;*.dll`, `.txt`, or `txt` (empty = all types). Compound extensions (`*.tar.gz`) and other wildcards are rejected. Batch launches check scope, filters, and expanded command-line length before starting; any incompatible item aborts the batch.
- **Empty working folder** defaults to the first selected folder or the parent of the first selected file.
- **Ordering & separators**: Up/Down reorders rules; adding a separator resolves any pending draft and saves immediately. Enabled separators require a submenu and appear only between rules.
- **Limits & safety**: up to 32 rules are registered (oversized external files remain intact; invalid rules stay disabled and preserved). Same-title rules remain distinct. External config edits are never silently overwritten—cancel and reopen a rule to load the latest version.
- **Moving or removing the EXE**: disable the context menu before moving or deleting the EXE. If you move an enabled copy, exit the old instance and launch the new one to repair registered paths.
- **Upgrading from older versions** (without complete-selection copying): exit the old tray instance before starting the new EXE so registered copy handlers and the running app share the same settings protocol.

</details>

---

## Day / Night Themes and Notifications

### Theme Scheduling

- Supports **fixed times** and **sunrise/sunset**.
- Optional IP location (off by default) queries `ipwho.is`, caching coordinates in memory for 24 hours and retrying failures after 30 minutes. Fallbacks: Windows timezone → UTC offset → built-in default location. Polar day/night falls back to your fixed times.
- **Pauses & overrides**:
  - Fullscreen apps, presentations, and foreground game activity can pause automatic switching.
  - **Battery dark mode** overrides the schedule while on battery (the panel shows *"On battery: dark"*).
  - **Manual switch** (`Win+Shift+D` when global hotkeys are enabled, or via the panel) holds until the next scheduled transition and takes priority over battery dark mode.
  - **Snooze** chips postpone the next scheduled switch by **30 minutes**, **1 hour**, or **To morning** (until the next scheduled switch to light) without canceling manual choices or battery dark mode. Click the armed chip again or the cancel link to clear it.

### Appearance Linkage & Lock-Key Notices

- Optional **Appearance** linkage applies a per-side wallpaper and installed cursor scheme with each theme switch. Theme switching is never blocked by an appearance failure (failures are logged).
- **Theme repair** can be run on demand and reports any failure; automatic switching also coalesces display/resume events and waits for a stable display configuration.
- **Lock-key notices** (Caps / Num / Scroll Lock) can be toggled independently and hidden during fullscreen use.

<details>
<summary>Snapshot and restore details</summary>

- The first linked wallpaper or cursor change requires a saved snapshot of your original state; if capture or saving fails, that item stays unchanged.
- Saving unrelated settings or editing only the recent-wallpaper list does not reapply appearance. Light/dark wallpaper and cursor changes apply independently for the active side.
- Restore reports wallpaper and cursor outcomes separately; temporarily unavailable files or schemes stay selected until you change them.
- Incomplete monitor or pointer reads are never saved as the original snapshot (mixed picture/solid-color multi-monitor setups are left unchanged if they cannot be captured completely).
- Normal exit waits for any active theme repair or Explorer restart to finish restoring the system (the tray tooltip shows that IdleTrigger is exiting).

</details>

---

## Self-Update

- When enabled in **Settings**, opening the control panel checks GitHub Releases quietly in the background (**up-to-date results cache for 12 hours; failed checks retry after 10 minutes**).
- **Check for Updates** in the tray menu and **Settings → Application** runs an explicit check: up-to-date or error results open a dialog, while a new version opens the update confirmation dialog directly.
- After confirmation, the update downloads, verifies with SHA-256, installs, and restarts the app. The `update/` staging folder beside the EXE is reclaimed automatically after a successful upgrade (any non-updater files inside are left untouched).

<details>
<summary>Caching and version-safety guarantees</summary>

- Checking again reuses an already verified download and supports offline installation; a newer remote release always takes priority over a cached package.
- Only stable releases newer than the running EXE are offered; leftover packages from before a manual upgrade can never trigger a downgrade.
- Confirmation binds strictly to the version shown in the dialog; if the offer changes before installation starts, you are asked to check again.

</details>

---

## Files and Saves

All user data lives in **`%LOCALAPPDATA%\IdleTrigger`** (first launch migrates any legacy files from beside the EXE and removes the originals). Only the temporary `update/` staging folder stays beside the EXE.

| File | Purpose |
| --- | --- |
| `config.toml` | Settings and rules |
| `state.json` | Runtime task checkpoints and state |
| `app.log`, `app.log.1` | Optional rotating diagnostic logs (only when logging is enabled) |
| `update/` *(beside the EXE)* | Self-update staging, cleaned up automatically after upgrade |

<details>
<summary>Saving, external edits, and recovery files</summary>

- Loading never rewrites `config.toml`. App saves preserve comments, unknown keys, and unchanged rule blocks.
- **Settings merge**: saving merges only the fields you edited over the latest config; unrelated live changes do not force reopening Settings. Conflicting edits prompt for confirmation. Autostart changes only when you toggle its checkbox.
- **External edits**: valid edits reload automatically. Syntax errors, mistyped settings, or malformed rule lists retain the last valid runtime config and menu registrations until you fix and re-save. Individual invalid rules stay disabled and preserved. A mistyped field falls back to its default with a startup notice.
- **Recovery files**: `state.json.corrupt-*` preserves unparseable state files; `panic.txt` records fatal-error details when available. Back up both `config.toml` and `state.json` before restoring a setup.

</details>

---

## Command Line

Run from a terminal (`help` lists all options). Tray-state commands require a running instance and return a nonzero exit code on error. Direct system actions run immediately without an automatic-task countdown.

| Command | Effect |
| --- | --- |
| `help`, `version` | Print usage or version |
| `status` | Show effective runtime status |
| `nosleep on\|off\|toggle\|status` | Control Stay Awake; add `--screen` to also keep the display on; `on --for <n>[m\|h\|s]` arms timed Stay Awake (bare numbers = minutes) |
| `monitor on\|off\|toggle\|status` | Control Idle Monitoring |
| `config:reload` | Reload `config.toml` |
| `autostart enable\|disable\|status` | Manage login startup |
| `lock`, `sleep`, `hibernate`, `shutdown`, `restart`, `logoff` | Run a Windows action immediately |
| `screen off` | Turn off the display |

---

When reporting an issue, include your Windows and IdleTrigger versions, UI language, display scaling, steps to reproduce, and screenshots. Review logs and config files for private paths before sharing.
