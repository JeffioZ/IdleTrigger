//! Self-update for the single-file Windows EXE through GitHub Releases.
//!
//! Checks are panel-driven: the control panel fires one throttled check each
//! time it is shown, and the tray menu plus the settings page offer explicit
//! manual checks. A found update surfaces in the panel's update strip — one
//! confirm downloads, verifies and restarts, with a link to the release page
//! for the notes. Metadata prefers the release's `SHA256SUMS.txt` asset
//! (github.com host, no API quota) with the GitHub API as fallback; the new
//! EXE downloads to a `.part` file, passes the size/MZ/SHA-256 chain, and a
//! PowerShell script performs the atomic replace-and-restart after the
//! process exits. Startup cleanup reclaims the staging folder only after the
//! running version proves the replacement succeeded.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value as Json;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// One update channel: a repository paired with its era's asset naming.
/// Discovery tries the primary (the renamed home) first and falls back to
/// the legacy channel only when the primary feed cannot be reached — before
/// the rename that keeps the current release line answering; after it both
/// URLs serve the same content, so a successful primary round never falls
/// back. Every step of a round (feed, metadata, sums, URL validation, the
/// notes link) stays on the channel that won discovery.
pub(crate) struct Channel {
    pub(crate) repo: &'static str,
    pub(crate) asset: &'static str,
}

#[cfg(target_arch = "x86_64")]
const PRIMARY_ASSET: &str = "CandyKit-x64.exe";
#[cfg(target_arch = "x86")]
const PRIMARY_ASSET: &str = "CandyKit-x86.exe";
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
const PRIMARY_ASSET: &str = "CandyKit.exe";

#[cfg(target_arch = "x86_64")]
const LEGACY_ASSET: &str = "IdleTrigger-x64.exe";
#[cfg(target_arch = "x86")]
const LEGACY_ASSET: &str = "IdleTrigger-x86.exe";
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
const LEGACY_ASSET: &str = "IdleTrigger.exe";

pub(crate) const PRIMARY: Channel = Channel {
    repo: "JeffioZ/CandyKit",
    asset: PRIMARY_ASSET,
};
pub(crate) const LEGACY: Channel = Channel {
    repo: "JeffioZ/IdleTrigger",
    asset: LEGACY_ASSET,
};

/// The channel of the latest successful discovery; the download tail and the
/// release-notes link read it so they address the same repository the offer
/// came from. Defaults to the primary CandyKit channel.
static SOURCE_CHANNEL: Mutex<&'static Channel> = Mutex::new(&PRIMARY);

/// Repository that served the current update state (for the notes link).
pub(crate) fn source_repo() -> &'static str {
    lock(&SOURCE_CHANNEL).repo
}

/// The staged download's local file name. Deliberately channel-independent:
/// the asset name differs per channel, and a fixed staging name keeps the
/// apply/rollback machinery agnostic of where a package came from.
const STAGED_NAME: &str = "staged.exe";

const DOWNLOAD_TIMEOUTS: (i32, i32, i32, i32) = (10000, 10000, 10000, 30000);
// The release EXE is a few MB; the cap only guards against pathological or
// hostile responses filling the disk.
const MAX_EXE_BYTES: u64 = 128 * 1024 * 1024;
const MIN_EXE_BYTES: u64 = 256 * 1024;
// Panel-show checks stay at most one per minute while an update is known;
// the check itself is silent. A "no update" answer caches for half a day
// (frequent panel opens must not hammer GitHub), and a failed round backs
// off for ten minutes instead of retrying every minute.
const CHECK_COOLDOWN: Duration = Duration::from_secs(60);
const UP_TO_DATE_CACHE: Duration = Duration::from_secs(12 * 60 * 60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(10 * 60);
// Metadata fetches (feed, checksums, API fallback): proxied routes to
// GitHub often need more than five seconds to establish, so the connect
// budget is generous; HTTP status errors never pay it (they answer fast).
const CHECK_TIMEOUTS: (i32, i32, i32, i32) = (5000, 10000, 10000, 15000);
const PENDING_APPLY_MARKER: &str = "pending-apply";
const READY_FILE: &str = "ready.json";
const REPLACE_SCRIPT: &str = "update.ps1";
const REPLACE_ERROR_LOG: &str = "replace-error.log";
// Writability probe beside the EXE; the writing process's PID is appended so
// concurrent probes never share a file. Startup reclaims every leftover by
// this prefix.
const PROBE_PREFIX: &str = ".candykit-update-probe";
const LEGACY_PROBE_PREFIX: &str = ".idletrigger-update-probe";

// ---- UI-facing state (read by the panel) ----------------------------------

/// Lifecycle of the update flow, mirrored onto the panel's header link.
#[derive(Clone, PartialEq)]
pub(crate) enum Phase {
    /// No known update (or the check has not run yet).
    Idle,
    Checking,
    /// A newer release exists; nothing downloaded yet.
    Available(String),
    Downloading {
        version: String,
        percent: u32,
    },
    /// Staged and verified; a restart applies it.
    Ready(String),
}

static PHASE: Mutex<Phase> = Mutex::new(Phase::Idle);
/// Newest version seen by the last successful check (drives the retry caption
/// after a failed apply).
static KNOWN_UPDATE: Mutex<Option<String>> = Mutex::new(None);
/// Failed apply errors waiting to be shown on the UI thread.
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static COOLDOWN_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
// A confirmed apply owns the flow through handover, including while it is
// waiting for an in-flight check. Do not queue duplicate replacement scripts.
static APPLY_REQUESTED: AtomicBool = AtomicBool::new(false);
/// An explicit (tray/settings) check is queued but its thread has not yet
/// taken the BUSY gate; panel-show auto checks yield to it.
static MANUAL_REQUESTED: AtomicBool = AtomicBool::new(false);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    crate::runtime::lock(mutex)
}

pub(crate) fn phase() -> Phase {
    lock(&PHASE).clone()
}

fn is_busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// Errors queued for the UI thread (dialog), drained once each.
pub(crate) fn take_error() -> Option<String> {
    lock(&LAST_ERROR).take()
}

/// Set once the replace script is running; the UI thread exits on drain.
pub(crate) fn take_exit_request() -> bool {
    EXIT_REQUESTED.swap(false, Ordering::SeqCst)
}

/// One-shot dialog texts queued for the UI thread: "already up to date"
/// after a manual check, or the devtools preview's end-of-flow notice.
static FEEDBACK: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn take_feedback() -> Option<String> {
    lock(&FEEDBACK).take()
}

/// An explicit check (tray menu or the settings button) is waiting for its
/// answer: when the round that finishes while this is latched finds a newer
/// release, the UI thread opens the one-click confirm dialog automatically
/// instead of leaving the user to click a caption that merely changed.
/// Consumed exactly once — including by an in-flight auto check the click
/// landed on.
/// An explicit manual check offer (may be a prerelease) queued for the UI
/// thread's one-click confirmation dialog. Keeping prereleases here instead of
/// `KNOWN_UPDATE`/`PHASE` guarantees that cancelling a manual prerelease
/// prompt never leaks a prerelease into the passive panel update bar.
#[derive(Clone)]
pub(crate) struct UpdateOffer {
    pub(crate) version: String,
    pub(crate) prerelease: bool,
    channel: &'static Channel,
}

static PROMPT_AFTER_CHECK: AtomicBool = AtomicBool::new(false);
static MANUAL_OFFER: Mutex<Option<UpdateOffer>> = Mutex::new(None);

/// Queued request for the UI thread to open the one-click update confirm
/// (the same dialog the panel's update link opens).
pub(crate) fn take_update_prompt() -> Option<UpdateOffer> {
    lock(&MANUAL_OFFER).take()
}

/// The update link's click payload: the target version (release notes live
/// on the release page, opened from the panel's notes link).
pub(crate) fn pending_update_version() -> Option<String> {
    match &*lock(&PHASE) {
        Phase::Available(version) | Phase::Ready(version) => Some(version.clone()),
        _ => None,
    }
}

// ---- Check entry points (all three funnel into run_check) ------------------

/// The panel was just shown: run one silent check unless the config switch is
/// off, a check/download is already running, an explicit check is in flight,
/// or the cooldown is active. Devtools preview bypasses the gates so the
/// simulated state always presents.
pub(crate) fn on_panel_shown() {
    #[cfg(feature = "devtools")]
    let preview = crate::devtools::UPDATE_PREVIEW.load(Ordering::SeqCst);
    #[cfg(not(feature = "devtools"))]
    let preview = false;
    if !preview
        && (!crate::cfg_map(|c| c.update_check_enabled)
            || is_busy()
            || APPLY_REQUESTED.load(Ordering::SeqCst)
            || MANUAL_REQUESTED.load(Ordering::SeqCst))
    {
        return;
    }
    if !preview
        && let Some(until) = lock(&COOLDOWN_UNTIL).as_ref()
        && Instant::now() < *until
    {
        return;
    }
    spawn_check(false);
}

/// Explicit manual check (tray menu / settings button): ignores the config
/// switch and the cooldown; a "no update" outcome answers with an up-to-date
/// dialog. The pending flag makes a panel-show auto check yield to it.
pub(crate) fn manual_check() {
    if is_busy() || APPLY_REQUESTED.load(Ordering::SeqCst) {
        return;
    }
    MANUAL_REQUESTED.store(true, Ordering::SeqCst);
    spawn_check(true);
}

/// Explicit check that wants a dialog answer (the tray menu entry — the
/// panel stays hidden there — and the settings button): when the round this
/// starts finds a newer release, the one-click confirm opens by itself,
/// because the user's click already said "check" and a caption that merely
/// changed to "Update to vX" would force a second click for no reason. If a
/// check is already running, the request still latches and that in-flight
/// round answers it; up-to-date and failure answers arrive via the existing
/// feedback and error boxes.
pub(crate) fn manual_check_prompting() {
    // Only a live check round drains the prompt flag. BUSY held by an apply
    // (Downloading) has no round that would ever answer it — a latched flag
    // would leak into a later, unrelated check popping a stale dialog — so
    // the request is dropped instead: the download already in flight is the
    // answer.
    if APPLY_REQUESTED.load(Ordering::SeqCst)
        || (is_busy() && !matches!(&*lock(&PHASE), Phase::Checking))
    {
        return;
    }
    PROMPT_AFTER_CHECK.store(true, Ordering::SeqCst);
    manual_check();
}

/// Single spawn site for checks: run_check owns the BUSY gate, so a losing
/// thread exits immediately without disturbing the winner. A failed spawn
/// clears the manual flag — a stuck flag would disable auto checks forever.
fn spawn_check(manual: bool) {
    let spawned = std::thread::Builder::new()
        .name(if manual {
            "self-update-manual".into()
        } else {
            "self-update".into()
        })
        .spawn(move || {
            crate::runtime::catch_and_log("self-update", || run_check(manual));
        });
    if let Err(error) = spawned {
        MANUAL_REQUESTED.store(false, Ordering::SeqCst);
        let explicit_answer = PROMPT_AFTER_CHECK.swap(false, Ordering::SeqCst);
        if manual || explicit_answer {
            report_error(crate::t_pub("update_err_start"));
        }
        crate::log_line(&format!(
            "self-update: failed to spawn the check thread: {error}"
        ));
    }
}

/// The panel link was confirmed: download (if needed), apply and request the
/// exit. Runs the whole tail on a worker; a confirm landing while a check
/// round is mid-flight waits that round out (see `apply_flow`) instead of
/// vanishing. Failures surface via `take_error`.
pub(crate) fn begin_update(version: String) {
    begin_update_inner(version, None);
}

/// Starts an update directly from an explicit manual-check offer (which may be
/// a prerelease not published into the passive panel `PHASE`).
pub(crate) fn begin_update_offer(offer: UpdateOffer) {
    begin_update_inner(offer.version, Some(offer.channel));
}

fn begin_update_inner(version: String, explicit_channel: Option<&'static Channel>) {
    // Use the version displayed in the confirmation, not a possibly newer
    // offer published while its modal message loop was running.
    if APPLY_REQUESTED.swap(true, Ordering::SeqCst) {
        return;
    }
    // This confirmation already answers any explicit check still finishing.
    PROMPT_AFTER_CHECK.store(false, Ordering::SeqCst);
    *lock(&MANUAL_OFFER) = None;
    let spawned = std::thread::Builder::new()
        .name("self-update-apply".into())
        .spawn(move || {
            let mut restarting = false;
            let panicked = crate::runtime::catch_and_log("self-update-apply", || {
                #[cfg(feature = "devtools")]
                if crate::devtools::UPDATE_PREVIEW.load(Ordering::SeqCst) {
                    preview_apply(version);
                    return;
                }
                restarting = apply_flow(version, explicit_channel);
            });
            if panicked {
                *lock(&PHASE) = fallback_phase();
                report_error(crate::t_pub("update_err_interrupted"));
            }
            // On success keep the gate until exit; a second UI click must
            // not start another script during the handover interval.
            if !restarting {
                APPLY_REQUESTED.store(false, Ordering::SeqCst);
            }
            notify_ui(true);
        });
    if let Err(error) = spawned {
        APPLY_REQUESTED.store(false, Ordering::SeqCst);
        crate::log_line(&format!(
            "self-update: failed to spawn the apply thread: {error}"
        ));
        report_error(crate::t_pub("update_err_start"));
    }
}

fn report_error(error: String) {
    *lock(&LAST_ERROR) = Some(error);
    notify_ui(true);
}

/// RAII release of the update BUSY flag: whichever flow holds the slot
/// clears it on drop, including through a panic unwind.
struct BusyGuard;
impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

/// One silent check: atom discovery → prerelease filter → semver compare.
/// Never dialogs on failure; the phase just falls back to what is known.
/// `manual` (tray menu) additionally answers "already up to date".
fn run_check(manual: bool) {
    // A queued check thread may only get CPU after the user confirmed an
    // update. It must not replace that offer or start during handover.
    if APPLY_REQUESTED.load(Ordering::SeqCst) {
        if manual {
            MANUAL_REQUESTED.store(false, Ordering::SeqCst);
        }
        return;
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        if manual {
            MANUAL_REQUESTED.store(false, Ordering::SeqCst);
        }
        return;
    }
    if manual {
        MANUAL_REQUESTED.store(false, Ordering::SeqCst);
    }
    let _reset = BusyGuard;

    #[cfg(feature = "devtools")]
    if crate::devtools::UPDATE_PREVIEW.load(Ordering::SeqCst) {
        preview_inject();
        PROMPT_AFTER_CHECK.store(false, Ordering::SeqCst);
        notify_ui(true);
        return;
    }

    *lock(&PHASE) = Phase::Checking;
    notify_ui(true);
    let mut result: Result<(Option<String>, &'static Channel), String> =
        Err(crate::t_pub("update_err_interrupted"));
    // Keep BUSY owned while recovering, so a panic cannot strand Checking
    // or reset a newer round started by another click.
    // Auto checks only consider stable releases; manual checks also see
    // prereleases (e.g. `-preview.N`, `-beta.N`).
    crate::runtime::catch_and_log("self-update-check", || result = fetch_latest(manual));
    let mut cooldown: Option<Duration> = None;
    match result {
        Ok((Some(version), channel)) if is_prerelease_tag(&version) => {
            // Manual check hit a prerelease: never pollute KNOWN_UPDATE or the
            // passive panel bar, and do not extend auto-check's up-to-date
            // cache so a subsequent stable release is still discovered promptly.
            *lock(&PHASE) = fallback_phase();
            let explicit_answer = PROMPT_AFTER_CHECK.swap(false, Ordering::SeqCst);
            if manual || explicit_answer {
                *lock(&MANUAL_OFFER) = Some(UpdateOffer {
                    version,
                    prerelease: true,
                    channel,
                });
            }
        }
        Ok((latest, channel)) => {
            *lock(&SOURCE_CHANNEL) = channel;
            *lock(&KNOWN_UPDATE) = latest.clone();
            let next = offer_phase(latest);
            cooldown = Some(if next == Phase::Idle {
                UP_TO_DATE_CACHE
            } else {
                CHECK_COOLDOWN
            });
            let available_version = match &next {
                Phase::Available(v) | Phase::Ready(v) => Some(v.clone()),
                _ => None,
            };
            *lock(&PHASE) = next;
            let explicit_answer = PROMPT_AFTER_CHECK.swap(false, Ordering::SeqCst);
            if let Some(version) = available_version {
                if explicit_answer {
                    *lock(&MANUAL_OFFER) = Some(UpdateOffer {
                        version,
                        prerelease: false,
                        channel,
                    });
                }
            } else if manual || explicit_answer {
                *lock(&FEEDBACK) = Some(crate::t_args("update_up_to_date", &[crate::APP_VERSION]));
            }
        }
        Err(error) => {
            cooldown = Some(FAILURE_BACKOFF);
            crate::log_line(&format!("self-update: check failed: {error}"));
            *lock(&PHASE) = fallback_phase();
            let explicit_answer = PROMPT_AFTER_CHECK.swap(false, Ordering::SeqCst);
            if manual || explicit_answer {
                // Timeouts/transport errors/HTTP rejections all land here
                // (WinHTTP bounds each phase: 5s connect, 8s receive), so an
                // explicit check never hangs the button. Failure surfaces as
                // a warning dialog (LAST_ERROR), keeping FEEDBACK for the
                // informational "already up to date" answer.
                *lock(&LAST_ERROR) = Some(error);
            }
        }
    }
    if let Some(duration) = cooldown {
        stamp_cooldown(duration);
    }
    notify_ui(true);
}

/// Wait up to 30 seconds for an in-flight check. Network timeouts bound
/// individual operations, so a slow check can still exceed this wait.
fn acquire_busy_for_apply() -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while BUSY.swap(true, Ordering::SeqCst) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// Download (unless already staged), verify and request the exit. One confirm
/// covers the whole tail — no second click before the restart. A confirm that
/// lands while a check round is still mid-flight waits for that round; if it
/// withdraws the offer while we waited, the apply exits without touching
/// anything.
fn apply_flow(version: String, explicit_channel: Option<&'static Channel>) -> bool {
    if !acquire_busy_for_apply() {
        crate::log_line("self-update: the busy gate never freed; the confirmed update was dropped");
        report_error(crate::t_pub("update_err_busy"));
        return false;
    }
    let _reset = BusyGuard;

    // Panel-link confirms rely on PHASE still presenting this version (a
    // waiting check round may have withdrawn it). Explicit manual-offer
    // confirms carry their own validated (version, channel) directly.
    let channel = if let Some(channel) = explicit_channel {
        if !is_newer_semver(&version) {
            report_error(crate::t_pub("update_err_version_mismatch"));
            return false;
        }
        channel
    } else {
        match &*lock(&PHASE) {
            Phase::Available(offered) | Phase::Ready(offered) if offered == &version => {}
            _ => {
                crate::log_line(&format!(
                    "self-update: {version} is no longer offered; the confirmed apply was skipped"
                ));
                report_error(crate::t_pub("update_err_version_mismatch"));
                return false;
            }
        }
        // Copy the &'static reference out first: holding the guard across
        // fetch_release_meta would keep the lock over network round trips.
        *lock(&SOURCE_CHANNEL)
    };

    let outcome = (|| -> Result<(), String> {
        let already_ready = verified_ready().is_some_and(|(ready_ver, _, _)| ready_ver == version);
        if !already_ready {
            *lock(&PHASE) = Phase::Downloading {
                version: version.clone(),
                percent: 0,
            };
            notify_ui(true);
            let meta = fetch_release_meta(&version, channel)?;
            download_staged(&meta, &version, channel)?;
        }
        // Re-verifies the staged file before writing the replace script.
        apply_ready_update(&version)
    })();
    match outcome {
        Ok(()) => {
            EXIT_REQUESTED.store(true, Ordering::SeqCst);
            true
        }
        Err(error) => {
            crate::log_line(&format!("self-update: applying {version} failed: {error}"));
            *lock(&LAST_ERROR) = Some(error);
            *lock(&PHASE) = fallback_phase();
            false
        }
    }
}

// ---- Devtools update preview (feature-gated; no network, no replace) ------

/// Injects the simulated release ("9.9.9") whenever the phase is idle, so
/// every panel show presents the available-update state.
#[cfg(feature = "devtools")]
fn preview_inject() {
    const PREVIEW_VERSION: &str = "9.9.9";
    *lock(&KNOWN_UPDATE) = Some(PREVIEW_VERSION.to_string());
    *lock(&SOURCE_CHANNEL) = &PRIMARY;
    if !matches!(&*lock(&PHASE), Phase::Ready(_)) {
        *lock(&PHASE) = Phase::Available(PREVIEW_VERSION.to_string());
    }
}

/// Simulated apply, mirroring the real one-confirm tail: an animated
/// download (percent ticks via the same throttled UI posts) straight into
/// the exit handover — which the preview replaces with an end-of-tour notice
/// (it never exits or replaces anything).
#[cfg(feature = "devtools")]
fn preview_apply(version: String) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let _reset = BusyGuard;

    if lock(&PHASE).clone() != Phase::Ready(version.clone()) {
        *lock(&PHASE) = Phase::Downloading {
            version: version.clone(),
            percent: 0,
        };
        notify_ui(true);
        let mut percent: u32 = 0;
        while percent < 100 {
            std::thread::sleep(Duration::from_millis(250));
            percent = (percent + 9).min(100);
            if let Phase::Downloading { percent: slot, .. } = &mut *lock(&PHASE) {
                *slot = percent;
            }
            notify_ui(false);
        }
        *lock(&PHASE) = Phase::Ready(version);
        notify_ui(true);
    }
    *lock(&FEEDBACK) = Some(crate::t_pub("update_preview_feedback"));
    notify_ui(true);
}
/// A verified staged update remains usable without another download. A
/// strictly newer remote offer takes precedence over that cached package.
fn offer_phase(latest: Option<String>) -> Phase {
    if let Some((version, _, _)) = verified_ready()
        && latest
            .as_ref()
            .is_none_or(|latest| compare_versions(&version, latest) != std::cmp::Ordering::Less)
    {
        return Phase::Ready(version);
    }
    latest.map_or(Phase::Idle, Phase::Available)
}

fn fallback_phase() -> Phase {
    let latest = lock(&KNOWN_UPDATE).clone();
    offer_phase(latest)
}

fn stamp_cooldown(duration: Duration) {
    *lock(&COOLDOWN_UNTIL) = Some(Instant::now() + duration);
}

fn is_newer_semver(version: &str) -> bool {
    parse_semver(version.trim_start_matches('v')).is_some()
        && compare_versions(version, crate::APP_VERSION) == std::cmp::Ordering::Greater
}

/// A staged update must still be newer than the running build. A manually
/// upgraded EXE must not offer a leftover older package as an update.
/// Staged packages only exist after an explicit user confirmation, so valid
/// newer prereleases are accepted here too.
fn verified_ready() -> Option<(String, String, &'static Channel)> {
    let (version, sha256, channel) = ready_state()?;
    if !is_newer_semver(&version) || verify_staged(&staged_path(), &sha256).is_err() {
        return None;
    }
    Some((version, sha256, channel))
}

/// Restores the Ready phase for a staged update found at startup so the next
/// panel show offers "restart and update" without waiting for a fresh check.
pub(crate) fn restore_ready_phase() {
    if let Some((version, _, channel)) = verified_ready() {
        *lock(&SOURCE_CHANNEL) = channel;
        *lock(&PHASE) = Phase::Ready(version);
    }
}

// ---- Release metadata ------------------------------------------------------

struct ReleaseMeta {
    url: String,
    sha256: String,
}

/// Digest lookup: SHA256SUMS.txt first (github.com host, no API quota), API
/// metadata as the fallback for releases published before the sums file.
/// Every URL and name stays on the channel that won discovery.
fn fetch_release_meta(version: &str, channel: &Channel) -> Result<ReleaseMeta, String> {
    match fetch_sums_meta(version, channel) {
        Ok(meta) => Ok(meta),
        Err(sidecar_error) => {
            crate::log_line(&format!(
                "self-update: SHA256SUMS unavailable, falling back to the GitHub API ({sidecar_error})"
            ));
            fetch_api_meta(version, channel)
        }
    }
}

fn fetch_sums_meta(version: &str, channel: &Channel) -> Result<ReleaseMeta, String> {
    let base = format!(
        "https://github.com/{}/releases/download/v{version}",
        channel.repo
    );
    let sums_url = format!("{base}/SHA256SUMS.txt");
    let response = http_get(&sums_url, CHECK_TIMEOUTS, 64 * 1024)?;
    if response.status != 200 {
        return Err(t_http_error(response.status));
    }
    let text = String::from_utf8_lossy(&response.body).into_owned();
    let sha256 = parse_sha256sums(&text, channel.asset)
        .ok_or_else(|| crate::t_pub("update_err_digest_mismatch"))?;
    Ok(ReleaseMeta {
        url: format!("{base}/{}", channel.asset),
        sha256,
    })
}

/// Finds this build's digest inside SHA256SUMS.txt (`<hex> *<name>` per line,
/// binary marker and CRLF tolerated; the digest binds to the exact asset
/// name, so a mismatched line is rejected).
fn parse_sha256sums(text: &str, expected_name: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let Some((hex, name)) = line.split_once(' ') else {
            continue;
        };
        let name = name.trim_start_matches([' ', '*']);
        if name == expected_name
            && hex.len() == 64
            && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Some(hex.to_ascii_lowercase());
        }
    }
    None
}

enum ApiRejection {
    RateLimit { minutes: u64 },
    RetryAfter { minutes: u64 },
    Status(u16),
}

/// Only 403/429 classify as rejections: the primary rate limit carries a
/// reset countdown, the secondary a retry-after; anything else keeps its
/// status code. `minutes == 0` means the reset is missing or already passed.
fn classify_api_rejection(
    status: u16,
    remaining: Option<&str>,
    reset: Option<&str>,
    retry_after: Option<&str>,
    now_unix: u64,
) -> ApiRejection {
    if matches!(status, 403 | 429) {
        if remaining == Some("0") {
            let minutes = reset
                .and_then(|value| value.parse::<u64>().ok())
                .map(|reset| reset.saturating_sub(now_unix))
                .map(|until| until.div_ceil(60))
                .unwrap_or(0);
            return ApiRejection::RateLimit { minutes };
        }
        if let Some(minutes) = retry_after
            .and_then(|value| value.parse::<u64>().ok())
            .map(|secs| secs.div_ceil(60))
        {
            return ApiRejection::RetryAfter { minutes };
        }
    }
    ApiRejection::Status(status)
}

fn describe_api_rejection(status: u16, rejection: &ApiRejection) -> String {
    // Both limit tiers share one wording (primary reset and secondary
    // retry-after read identically to the user).
    let minutes = match rejection {
        ApiRejection::RateLimit { minutes } | ApiRejection::RetryAfter { minutes } => *minutes,
        ApiRejection::Status(_) => 0,
    };
    if minutes > 0 {
        return crate::t_args("update_err_rate_limit", &[&minutes.to_string()]);
    }
    // A reset that already passed reads as a plain rejection with the
    // original status code.
    t_http_error(match rejection {
        ApiRejection::Status(code) => *code,
        _ => status,
    })
}

fn t_http_error(status: u16) -> String {
    crate::t_args("update_err_http", &[&status.to_string()])
}

fn fetch_api_meta(version: &str, channel: &Channel) -> Result<ReleaseMeta, String> {
    let url = format!(
        "https://api.github.com/repos/{}/releases/tags/v{version}",
        channel.repo
    );
    let response = http_get(&url, CHECK_TIMEOUTS, 1024 * 1024)?;
    if response.status != 200 {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        let header = |name: &str| response.header(name);
        let rejection = classify_api_rejection(
            response.status,
            header("x-ratelimit-remaining").as_deref(),
            header("x-ratelimit-reset").as_deref(),
            header("retry-after").as_deref(),
            now,
        );
        return Err(describe_api_rejection(response.status, &rejection));
    }
    // Share the string reader with IPC/state/IP lookup instead of linking
    // another monomorphized JSON parser. Invalid UTF-8 is still rejected.
    let text = std::str::from_utf8(&response.body).map_err(|_| crate::t_pub("update_err_read"))?;
    let json: Json = serde_json::from_str(text).map_err(|_| crate::t_pub("update_err_read"))?;
    let (asset_url, sha256) = parse_api_asset(&json, version, channel)?;
    Ok(ReleaseMeta {
        url: asset_url,
        sha256,
    })
}

/// Validates the API release payload against the check result: exact tag,
/// published state, exactly one uploaded Windows asset, a deterministic
/// github.com download URL, and a GitHub-computed SHA-256 digest. The
/// expected asset and URL path come from the channel that won discovery —
/// the anti-hijack exact-match stays as strict as the single-channel era.
fn parse_api_asset(
    json: &Json,
    expected_version: &str,
    channel: &Channel,
) -> Result<(String, String), String> {
    let expected_tag = format!("v{expected_version}");
    let matches_str =
        |value: Option<&Json>, expected: &str| value.and_then(Json::as_str) == Some(expected);
    let api_prerelease = json
        .get("prerelease")
        .and_then(Json::as_bool)
        .unwrap_or(true);
    let prerelease_allowed = is_prerelease_tag(expected_version);
    if !matches_str(json.get("tag_name"), &expected_tag)
        || json.get("draft").and_then(Json::as_bool).unwrap_or(true)
        || (api_prerelease && !prerelease_allowed)
    {
        return Err(crate::t_pub("update_err_version_mismatch"));
    }
    let matching: Vec<&Json> = json
        .get("assets")
        .and_then(Json::as_array)
        .map(|assets| {
            assets
                .iter()
                .filter(|asset| {
                    asset.get("name").and_then(Json::as_str) == Some(channel.asset)
                        && asset.get("state").and_then(Json::as_str) == Some("uploaded")
                })
                .collect()
        })
        .unwrap_or_default();
    if matching.len() != 1 {
        return Err(crate::t_pub("update_err_asset_missing"));
    }
    let asset = matching[0];
    let asset_url = asset
        .get("browser_download_url")
        .and_then(Json::as_str)
        .ok_or_else(|| crate::t_pub("update_err_unexpected_url"))?;
    // Stripping the scheme+host also removes the leading path slash, so the
    // expected tail starts at the repository segment.
    let expected_path = format!(
        "{}/releases/download/{expected_tag}/{}",
        channel.repo, channel.asset
    );
    let valid_url = asset_url
        .strip_prefix("https://github.com/")
        .is_some_and(|rest| {
            let (host_path, query_fragment) = rest
                .split_once(['?', '#'])
                .map_or((rest, ""), |(path, tail)| (path, tail));
            host_path == expected_path && query_fragment.is_empty()
        });
    if !valid_url {
        return Err(crate::t_pub("update_err_unexpected_url"));
    }
    let sha256 = asset
        .get("digest")
        .and_then(Json::as_str)
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| crate::t_pub("update_err_digest_invalid"))?;
    Ok((asset_url.to_string(), sha256.to_ascii_lowercase()))
}

// ---- Version discovery -----------------------------------------------------

/// Compares two versions with SemVer 2.0 precedence (prerelease identifiers
/// included, build metadata ignored). Unparseable input degrades to a stable
/// string comparison instead of failing the check.
fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    fn normalize(value: &str) -> &str {
        value.trim().trim_start_matches('v')
    }
    let (a, b) = (normalize(a), normalize(b));
    match (parse_semver(a), parse_semver(b)) {
        (Some(a), Some(b)) => cmp_semver(&a, &b),
        _ => a.cmp(b),
    }
}

#[derive(PartialEq, Eq)]
enum PreId {
    Num(u64),
    Alnum(String),
}

struct SemVer {
    core: [u64; 3],
    pre: Vec<PreId>,
}

fn parse_semver(value: &str) -> Option<SemVer> {
    let (main, _build) = value.split_once('+').unwrap_or((value, ""));
    let (core, pre_opt) = match main.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (main, None),
    };
    let mut parts = core.split('.');
    let mut numbers = [0u64; 3];
    for slot in numbers.iter_mut() {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre_opt {
        None => Vec::new(),
        Some(pre) => {
            if pre.is_empty() || pre.split('.').any(|id| id.is_empty()) {
                return None;
            }
            pre.split('.')
                .map(|id| match id.parse::<u64>() {
                    Ok(number) if !id.starts_with('0') || number == 0 && id.len() == 1 => {
                        PreId::Num(number)
                    }
                    _ => PreId::Alnum(id.to_string()),
                })
                .collect()
        }
    };
    Some(SemVer { core: numbers, pre })
}

fn cmp_semver(a: &SemVer, b: &SemVer) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let core = a.core.cmp(&b.core);
    if core != Ordering::Equal {
        return core;
    }
    match (a.pre.is_empty(), b.pre.is_empty()) {
        (true, true) => Ordering::Equal,
        // A release outranks any prerelease of the same core version.
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (a_id, b_id) in a.pre.iter().zip(b.pre.iter()) {
                let ordering = match (a_id, b_id) {
                    (PreId::Num(a), PreId::Num(b)) => a.cmp(b),
                    // Numeric identifiers always rank below alphanumeric ones.
                    (PreId::Num(_), PreId::Alnum(_)) => Ordering::Less,
                    (PreId::Alnum(_), PreId::Num(_)) => Ordering::Greater,
                    (PreId::Alnum(a), PreId::Alnum(b)) => a.cmp(b),
                };
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            a.pre.len().cmp(&b.pre.len())
        }
    }
}

/// Semver prerelease marker: any hyphen after the core version (rc, preview,
/// beta, alpha, nightly, …). The release workflow enforces strict semver
/// tags, so a hyphen always means prerelease; such releases never surface as
/// updates. GitHub's own prerelease flag is not carried by releases.atom, so
/// the tag itself is the contract — mark previews through the tag.
fn is_prerelease_tag(tag: &str) -> bool {
    let core = tag.trim_start_matches('v');
    let main = core.split_once('+').map_or(core, |(main, _)| main);
    main.contains('-')
}

/// Highest version in the feed. Publishing a maintenance release for an older
/// branch later must not hide a newer release. Auto checks filter out
/// prereleases; manual checks include prereleases and let SemVer 2.0 decide.
fn latest_tag(tags: &[String], include_prerelease: bool) -> Option<String> {
    tags.iter()
        .map(|tag| tag.trim_start_matches('v').to_string())
        .filter(|tag| {
            parse_semver(tag).is_some() && (include_prerelease || !is_prerelease_tag(tag))
        })
        .max_by(|a, b| compare_versions(a, b))
}

#[cfg(test)]
fn latest_stable_tag(tags: &[String]) -> Option<String> {
    latest_tag(tags, false)
}

/// Parses the tag list from a GitHub releases.atom page (newest first). Tags
/// come from each entry's `<link rel="alternate">` href tail; the title can
/// be a custom release name and is not trustworthy.
fn parse_releases_atom(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for entry in xml.split("<entry>").skip(1) {
        let end = entry.find("</entry>").unwrap_or(entry.len());
        let entry = &entry[..end];
        let mut tag = None;
        for link in entry.split("<link").skip(1) {
            let seg = &link[..link.find('>').unwrap_or(link.len())];
            if !seg.contains("releases/tag/") {
                continue;
            }
            let Some(start) = seg.find("href=\"") else {
                continue;
            };
            let rest = &seg[start + 6..];
            let Some(quote) = rest.find('"') else {
                continue;
            };
            let href = &rest[..quote];
            if let Some(last) = href.rsplit('/').next() {
                tag = Some(last.to_string());
                break;
            }
        }
        if let Some(tag) = tag {
            out.push(tag);
        }
    }
    out
}

/// Atom discovery + compare: `Some(version)` for a newer stable release,
/// `Ok(None)` when current, errors for feed/transport problems. An unusable
/// feed (transport error, non-200, or no stable tags at all) counts as a
/// failure so channel fallback stays possible.
fn discover(channel: &Channel, include_prerelease: bool) -> Result<Option<String>, String> {
    let url = format!("https://github.com/{}/releases.atom", channel.repo);
    let text = http_get_text(&url, 256 * 1024)?;
    let tags = parse_releases_atom(&text);
    let Some(latest) = latest_tag(&tags, include_prerelease) else {
        return Err(crate::t_pub("update_err_no_stable"));
    };
    let update_available =
        compare_versions(&latest, crate::APP_VERSION) == std::cmp::Ordering::Greater;
    Ok(update_available.then_some(latest))
}

/// Channel selection (pure, for tests): the primary result wins whenever it
/// answered at all — an "up to date" primary is final (after the rename both
/// URLs serve the same content, so the legacy feed cannot know better) — and
/// only a primary failure tries the legacy feed. When both fail, the primary
/// error is reported: it names the channel this build actually targets.
fn resolve_channel_result(
    primary: Result<Option<String>, String>,
    legacy: Result<Option<String>, String>,
) -> Result<Option<String>, String> {
    match primary {
        Ok(latest) => Ok(latest),
        Err(primary_error) => legacy.map_err(|_| primary_error),
    }
}

fn fetch_latest(include_prerelease: bool) -> Result<(Option<String>, &'static Channel), String> {
    match discover(&PRIMARY, include_prerelease) {
        Ok(latest) => Ok((latest, &PRIMARY)),
        Err(primary_error) => {
            // Only a failed primary pays for the second request; a healthy
            // primary answers alone.
            let result =
                resolve_channel_result(Err(primary_error), discover(&LEGACY, include_prerelease));
            if result.is_ok() {
                crate::log_line(
                    "self-update: primary channel unavailable; answered from the legacy feed",
                );
            }
            result.map(|latest| (latest, &LEGACY))
        }
    }
}

// ---- Download and verification ---------------------------------------------

fn update_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("update")
}

fn staged_path() -> PathBuf {
    update_dir().join(STAGED_NAME)
}

fn part_path() -> PathBuf {
    update_dir().join(format!("{STAGED_NAME}.part"))
}

/// ready.json: the staged version + digest + source channel, persisted so a
/// staged update survives restarts (the panel prompt then offers to apply it
/// and keeps release-notes links pointed at the right repository).
fn ready_state() -> Option<(String, String, &'static Channel)> {
    let text = std::fs::read_to_string(update_dir().join(READY_FILE)).ok()?;
    let value: Json = serde_json::from_str(&text).ok()?;
    let channel = match value.get("repo").and_then(Json::as_str) {
        Some(repo) if repo == PRIMARY.repo => &PRIMARY,
        _ => &LEGACY,
    };
    Some((
        value.get("version")?.as_str()?.to_string(),
        value.get("sha256")?.as_str()?.to_string(),
        channel,
    ))
}

fn write_ready(version: &str, sha256: &str, channel: &Channel) -> Result<(), String> {
    let document = serde_json::json!({
        "version": version,
        "sha256": sha256,
        "repo": channel.repo,
    });
    std::fs::create_dir_all(update_dir()).map_err(|_| crate::t_pub("update_err_dir"))?;
    // Write-then-rename: a crash mid-write must not leave a truncated
    // ready.json — that would strand the verified staged file as an orphan
    // reporting "no update pending" until the next successful round.
    let target = update_dir().join(READY_FILE);
    let temp = update_dir().join(format!("{READY_FILE}.new"));
    std::fs::write(&temp, serde_json::to_string(&document).unwrap_or_default())
        .map_err(|error| crate::t_args("update_err_write", &[&error.to_string()]))?;
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err(crate::t_args("update_err_write", &[&error.to_string()]));
    }
    Ok(())
}

/// Existence + size floor + MZ header + SHA-256: the staged file must prove
/// itself again right before every use, covering the window between staging
/// and applying.
fn verify_staged(path: &Path, expected_sha256: &str) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|_| crate::t_pub("update_err_no_ready"))?;
    if meta.len() > MAX_EXE_BYTES {
        return Err(crate::t_pub("update_err_oversize"));
    }
    if meta.len() < MIN_EXE_BYTES {
        return Err(crate::t_pub("update_err_too_small"));
    }
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut mz = [0u8; 2];
    file.read_exact(&mut mz)
        .map_err(|error| error.to_string())?;
    if &mz != b"MZ" {
        return Err(crate::t_pub("update_err_no_mz"));
    }
    drop(file);
    let actual = sha256_file(path)?;
    if actual != expected_sha256.to_ascii_lowercase() {
        return Err(crate::t_pub("update_err_hash"));
    }
    Ok(())
}

/// Downloads the release EXE to the `.part` file with progress reporting,
/// then verifies and promotes it to the staged name. Failures clean up the
/// half-written file.
fn download_staged(meta: &ReleaseMeta, version: &str, channel: &Channel) -> Result<(), String> {
    let dir = update_dir();
    std::fs::create_dir_all(&dir).map_err(|_| crate::t_pub("update_err_dir"))?;
    let part = part_path();
    let _ = std::fs::remove_file(&part);
    let mut progress = |done: u64, total: u64| {
        let percent = done
            .saturating_mul(100)
            .checked_div(total)
            .unwrap_or(0)
            .min(100) as u32;
        if let Phase::Downloading { percent: slot, .. } = &mut *lock(&PHASE) {
            *slot = percent;
        }
        notify_ui(false);
    };
    // http_download already removed the half-written .part on failure.
    http_download(&meta.url, &part, MAX_EXE_BYTES, &mut progress)?;
    if let Err(error) = verify_staged(&part, &meta.sha256) {
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    // rename replaces an existing target on Windows, so no pre-delete:
    // deleting first would open a staged-file-less window a crash could
    // turn into a lost update.
    let staged = dir.join(STAGED_NAME);
    if let Err(error) = std::fs::rename(&part, &staged) {
        let _ = std::fs::remove_file(&part);
        return Err(error.to_string());
    }
    write_ready(version, &meta.sha256, channel)?;
    crate::log_line(&format!(
        "self-update: {version} downloaded and verified, ready to apply"
    ));
    Ok(())
}

// ---- Apply (replace + restart) ---------------------------------------------

/// Applies the staged update: re-verifies, probes the install folder for
/// writability, writes the replacement script and starts it detached. The
/// caller then exits the process; the script replaces the EXE and restarts.
fn apply_ready_update(expected_version: &str) -> Result<(), String> {
    let Some((version, sha256, _)) = ready_state() else {
        return Err(crate::t_pub("update_err_no_ready"));
    };
    if version != expected_version || !is_newer_semver(&version) {
        return Err(crate::t_pub("update_err_version_mismatch"));
    }
    let dir = update_dir();
    let staged = dir.join(STAGED_NAME);
    // Second verification right before the swap covers "file replaced after
    // download completed".
    verify_staged(&staged, &sha256)?;

    // A restricted folder (Program Files) would doom the script after the
    // process is gone; bail out while the app is still alive instead.
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    // A timestamp suffix keeps a retry in the same process from colliding with
    // a probe whose delete was blocked (antivirus hold); only the create is
    // required — a leftover file still proves the folder writable.
    let millis = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    let probe = exe.with_file_name(format!("{PROBE_PREFIX}-{}-{millis}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            if let Err(error) = std::fs::remove_file(&probe) {
                crate::log_line(&format!("self-update: probe cleanup failed: {error}"));
            }
        }
        Err(error) => {
            crate::log_line(&format!(
                "self-update: install folder not writable: {error}"
            ));
            return Err(crate::t_pub("update_err_not_writable"));
        }
    }

    // Written with a BOM: Windows PowerShell 5.1 decodes BOM-less .ps1 as
    // ANSI, which mangles non-ASCII paths inside the script.
    let script = dir.join(REPLACE_SCRIPT);
    std::fs::write(
        &script,
        format!("\u{FEFF}{}", replace_script(&staged, &exe, &sha256)),
    )
    .map_err(|error| {
        crate::log_line(&format!(
            "self-update: writing the replace script failed: {error}"
        ));
        crate::t_pub("update_err_script")
    })?;

    // Resolve PowerShell from System32 explicitly: CreateProcess search order
    // prefers the app directory, closing a same-name-exe hijack surface.
    let powershell = std::env::var_os("SYSTEMROOT")
        .map(|root| PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .unwrap_or_else(|| PathBuf::from("powershell"));
    let mut command = std::process::Command::new(powershell);
    command
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script);
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
    // The replacement script requires this marker before it starts. The new
    // process removes it only after successful runtime initialization.
    if let Err(error) = std::fs::write(dir.join(PENDING_APPLY_MARKER), &version) {
        crate::log_line(&format!(
            "self-update: writing the apply marker failed: {error}"
        ));
        return Err(crate::t_pub("update_err_script"));
    }
    if command.spawn().is_err() {
        let _ = std::fs::remove_file(dir.join(PENDING_APPLY_MARKER));
        return Err(crate::t_pub("update_err_spawn"));
    }
    crate::log_line(&format!(
        "self-update: applying {version}, exiting so the replace script can restart the app ({exe:?})"
    ));
    Ok(())
}

/// Stages the new EXE beside the running one and atomically replaces via
/// `File.Replace`, re-verifying the digest inside the script before the swap.
/// Wait for the old process's system-operation cleanup before replacement.
/// A bounded retry loop handles remaining file locks. Every failure path
/// relaunches the executable at `$dst` (rolled back or intact) — the old
/// process already exited on the script's behalf, so a failed round must not
/// leave the machine without a running app; the sole exception is an updated
/// build still alive when its startup confirmation times out.
fn replace_script(source: &Path, destination: &Path, expected_sha256: &str) -> String {
    // PowerShell lexes ASCII '\'' and the four Unicode curly single quotes as
    // single-quoted string delimiters; doubling each prevents syntax breaks
    // and command injection from paths containing smart apostrophes.
    let ps_quote = |path: &Path| {
        let mut out = String::new();
        for ch in path.to_string_lossy().chars() {
            if matches!(ch, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                out.push(ch);
            }
            out.push(ch);
        }
        out
    };
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $src = '{}'\n\
         $dst = '{}'\n\
         $new = $dst + '.new'\n\
         $old = $dst + '.old'\n\
         $expected = '{}'\n\
         $replaced = $false\n\
         $process = $null\n\
         $marker = Join-Path (Split-Path -Parent $src) '{PENDING_APPLY_MARKER}'\n\
         try {{\n\
           $previous = Get-Process -Id {} -ErrorAction SilentlyContinue\n\
           if ($null -ne $previous) {{\n\
             $sameExe = $true\n\
             try {{ if ($previous.Path -and ($previous.Path -ne $dst)) {{ $sameExe = $false }} }} catch {{}}\n\
             if ($sameExe) {{ $null = $previous.WaitForExit(30000) }}\n\
             $previous.Dispose()\n\
           }}\n\
           if ((-not (Test-Path -LiteralPath $dst)) -and (Test-Path -LiteralPath $old)) {{ Move-Item -LiteralPath $old -Destination $dst -Force }}\n\
           Copy-Item -LiteralPath $src -Destination $new -Force\n\
           $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $new).Hash.ToLowerInvariant()\n\
           if ($actual -ne $expected) {{ throw 'staged executable digest mismatch' }}\n\
           $i = 0\n\
           while ($i -lt 60 -and -not $replaced) {{\n\
             try {{\n\
               if (Test-Path -LiteralPath $old) {{ Remove-Item -LiteralPath $old -Force }}\n\
               if (Test-Path -LiteralPath $dst) {{ [System.IO.File]::Replace($new, $dst, $old, $true) }} else {{ Move-Item -LiteralPath $new -Destination $dst -Force }}\n\
               $replaced = $true\n\
             }} catch {{ Start-Sleep -Milliseconds 500; $i++ }}\n\
           }}\n\
           if (-not $replaced) {{ throw 'unable to replace executable' }}\n\
           $process = Start-Process -FilePath $dst -WorkingDirectory (Split-Path -Parent $dst) -WindowStyle Hidden -PassThru\n\
           $deadline = [DateTime]::UtcNow.AddMinutes(2)\n\
           while (Test-Path -LiteralPath $marker) {{\n\
             if ($process.HasExited) {{ throw 'updated executable exited before startup confirmation' }}\n\
             if ([DateTime]::UtcNow -ge $deadline) {{ throw 'startup confirmation timed out; running process and backup retained' }}\n\
             Start-Sleep -Milliseconds 250\n\
           }}\n\
         }} catch {{\n\
           $failure = $_\n\
           # Failure trail: the next start logs and deletes it (drain_replace_error).\n\
           try {{ $failure | Out-File -LiteralPath (Join-Path (Split-Path -Parent $src) '{REPLACE_ERROR_LOG}') -Encoding utf8 }} catch {{}}\n\
           try {{\n\
             if ($replaced -and ($null -eq $process -or $process.HasExited) -and (Test-Path -LiteralPath $old)) {{\n\
               $restored = $false\n\
               for ($r = 0; $r -lt 10 -and -not $restored; $r++) {{\n\
                 try {{\n\
                   if (Test-Path -LiteralPath $dst) {{ [System.IO.File]::Replace($old, $dst, $null, $true) }} else {{ Move-Item -LiteralPath $old -Destination $dst -Force }}\n\
                   $restored = $true\n\
                 }} catch {{ Start-Sleep -Milliseconds 250 }}\n\
               }}\n\
             }} elseif ((-not (Test-Path -LiteralPath $dst)) -and (Test-Path -LiteralPath $old)) {{ Copy-Item -LiteralPath $old -Destination $dst -Force }}\n\
           }} catch {{}}\n\
           $updatedAlive = $replaced -and $null -ne $process -and -not $process.HasExited\n\
           if (-not $updatedAlive -and (Test-Path -LiteralPath $dst)) {{\n\
             try {{ Start-Process -FilePath $dst -WorkingDirectory (Split-Path -Parent $dst) -WindowStyle Hidden }} catch {{}}\n\
           }}\n\
           exit 1\n\
         }} finally {{\n\
           if (Test-Path -LiteralPath $new) {{ Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue }}\n\
         }}\n",
        ps_quote(source),
        ps_quote(destination),
        expected_sha256.to_ascii_lowercase(),
        std::process::id(),
    )
}

/// Reads and deletes the previous round's replace-error trail (UTF-8 with
/// BOM, as written by PowerShell's Out-File). None when absent.
fn drain_replace_error(dir: &Path) -> Option<String> {
    let content = std::fs::read_to_string(dir.join(REPLACE_ERROR_LOG))
        .ok()?
        .trim_start_matches('\u{FEFF}')
        .trim()
        .to_string();
    let _ = std::fs::remove_file(dir.join(REPLACE_ERROR_LOG));
    (!content.is_empty()).then_some(content)
}

/// Startup reclamation of the previous round's leftovers: the staging folder
/// goes once the running version matches the apply marker; the `.old` backup
/// only then. Any mismatch (replacement failed, rollback pending) keeps
/// everything for the retry. Errors log and never block.
pub(crate) fn cleanup_on_startup() {
    let dir = update_dir();
    // Log the failure trail before any cleanup decision: with a failed
    // replacement the marker never matches, so the marker branch alone would
    // never surface this error.
    if let Some(error) = drain_replace_error(&dir) {
        // The one benign trail: the replace succeeded but the script's
        // startup-confirmation window timed out (e.g. the new build showed
        // a startup dialog the user left open). When the running version
        // is the marker's target, this process IS the updated build —
        // surfacing a rollback notice would be a false alarm.
        if replace_error_is_stale(&dir, crate::APP_VERSION) {
            crate::log_line(
                "self-update: replace script flagged a timeout, but this build matches the apply marker; ignoring the stale trail",
            );
        } else {
            crate::log_line(&format!(
                "self-update: the previous replace script failed (old version restored or kept for retry):\n{error}"
            ));
            // The relaunched app comes up silently (rolled back or intact), so
            // the trail is surfaced once here — without it a failed round leaves
            // no user-visible trace beyond the panel still offering the update.
            crate::warn_dialog("", &crate::t_args("update_rollback_notice", &[&error]));
        }
    }
    let part = part_path();
    if part.exists() {
        // Downloads never resume across runs; a leftover .part is junk.
        let _ = std::fs::remove_file(&part);
    }
    // A crash between the writability probe's write and remove — or a remove
    // blocked by antivirus — strands the probe beside the EXE. Reclaim every
    // prefixed leftover (the pre-PID fixed name included). A hard-killed
    // replace script equally never reaches its finally, stranding the copied
    // candidate — after any successful swap the candidate is gone, so a
    // leftover here is always junk (the staged original lives on in the
    // update folder until its own cleanup).
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let name = fname.to_string_lossy();
            if name.starts_with(PROBE_PREFIX) || name.starts_with(LEGACY_PROBE_PREFIX) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut leftover = exe.into_os_string();
        leftover.push(".new");
        let _ = std::fs::remove_file(PathBuf::from(leftover));
    }
    let exe_old = std::env::current_exe().ok().map(|exe| {
        let mut old = exe.into_os_string();
        old.push(".old");
        PathBuf::from(old)
    });
    if cleanup_applied_update_in(&dir, crate::APP_VERSION, exe_old.as_deref()) {
        crate::log_line(
            "self-update: previous update confirmed, staging folder and old backup reclaimed",
        );
    }
}

/// True when the pending-apply marker names the running version: the last
/// replace round actually landed, so a replace-error trail is stale (the
/// script's confirmation timeout fired while the new build was already up).
fn replace_error_is_stale(dir: &Path, running_version: &str) -> bool {
    std::fs::read_to_string(dir.join(PENDING_APPLY_MARKER))
        .map(|target| {
            let target = target.trim();
            !target.is_empty() && target == running_version
        })
        .unwrap_or(false)
}

/// Marker-driven cleanup decision (pure for tests): true when cleanup ran.
fn cleanup_applied_update_in(dir: &Path, running_version: &str, exe_old: Option<&Path>) -> bool {
    let marker = dir.join(PENDING_APPLY_MARKER);
    let Ok(target) = std::fs::read_to_string(&marker) else {
        return false; // No marker: the last round never entered the replace flow.
    };
    let target = target.trim();
    if target.is_empty() || target != running_version {
        // The replacement did not finish (or another channel overwrote the
        // version): keep staging, backup and marker for rollback or the
        // still-running retry window; the next round rewrites the marker.
        return false;
    }
    // Conservative cleanup: delete ONLY the files this updater itself wrote,
    // then drop the folder when that leaves it empty. A user's own "update"
    // folder beside the EXE keeps every unrelated file — std::fs::remove_dir
    // refuses non-empty directories, which is exactly the guard we want.
    for name in [
        STAGED_NAME,
        &format!("{STAGED_NAME}.part"),
        PRIMARY_ASSET,
        &format!("{PRIMARY_ASSET}.part"),
        LEGACY_ASSET,
        &format!("{LEGACY_ASSET}.part"),
        READY_FILE,
        &format!("{READY_FILE}.new"),
        REPLACE_SCRIPT,
        REPLACE_ERROR_LOG,
    ] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    // The marker goes last; an unknown leftover file simply keeps the folder.
    let _ = std::fs::remove_file(&marker);
    if dir.exists()
        && let Err(_error) = std::fs::remove_dir(dir)
    {
        // Non-empty (files we did not create) or a busy handle: keeping the
        // empty-ish folder behind is harmless and never worth a scary log.
        crate::log_line("self-update: staging folder kept; it holds files we did not create");
    }
    if let Some(old) = exe_old
        && old.exists()
        && let Err(error) = std::fs::remove_file(old)
    {
        crate::log_line(&format!(
            "self-update: removing the old backup failed: {error}"
        ));
    }
    true
}

// ---- UI plumbing -----------------------------------------------------------

/// Posts WM_REFRESH_UI so the panel refreshes the update link. Throttled
/// during download chunks; force=true on phase transitions.
fn notify_ui(force: bool) {
    static LAST_POST: Mutex<Option<Instant>> = Mutex::new(None);
    if !force {
        let mut last = lock(&LAST_POST);
        if let Some(at) = last.as_ref()
            && at.elapsed() < Duration::from_millis(200)
        {
            return;
        }
        *last = Some(Instant::now());
    }
    unsafe {
        let _ = PostMessageW(
            Some(crate::hwnd(&crate::HIDDEN)),
            crate::WM_REFRESH_UI,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

// ---- Network (shared transport in net.rs) -----------------------------------

/// Localizes transport failures for update paths; every networked call in
/// this module reports through it.
fn net_error(error: crate::net::NetError) -> String {
    match error {
        crate::net::NetError::Network(detail) => {
            format!("{}: {detail}", crate::t_pub("update_err_network"))
        }
        crate::net::NetError::Status(status) => t_http_error(status),
        crate::net::NetError::Oversize => crate::t_pub("update_err_oversize"),
        crate::net::NetError::Write(detail) => crate::t_args("update_err_write", &[&detail]),
    }
}

/// Buffered GET with one transport retry: the very first request on the
/// shared session can spend its whole attempt on proxy discovery (WPAD/PAC);
/// the immediate second attempt reuses the discovered route and usually
/// succeeds. Only transport failures reach the retry — HTTP statuses return
/// Ok and are judged by the caller — and the first error stays the reported
/// one.
fn http_get(
    url: &str,
    timeouts: crate::net::Timeouts,
    max_bytes: usize,
) -> Result<crate::net::HttpResponse, String> {
    let first = crate::net::http_get(url, timeouts, max_bytes);
    match first {
        Ok(response) => Ok(response),
        // Only transport failures retry (the setup failures the original
        // per-request code retried, plus mid-read drops); a size rejection
        // is deterministic and refetching would only repeat it.
        Err(first_error) if matches!(first_error, crate::net::NetError::Network(_)) => {
            match crate::net::http_get(url, timeouts, max_bytes) {
                Ok(response) => Ok(response),
                Err(_) => Err(net_error(first_error)),
            }
        }
        Err(error) => Err(net_error(error)),
    }
}

fn http_get_text(url: &str, max_bytes: usize) -> Result<String, String> {
    let response = http_get(url, CHECK_TIMEOUTS, max_bytes)?;
    if response.status != 200 {
        return Err(t_http_error(response.status));
    }
    Ok(String::from_utf8_lossy(&response.body).into_owned())
}

/// Streams a large response to `path`, aborting past `max_bytes` and
/// reporting (done, total) progress. The destination is removed on failure.
fn http_download(
    url: &str,
    path: &Path,
    max_bytes: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    crate::net::http_download(url, DOWNLOAD_TIMEOUTS, path, max_bytes, progress).map_err(|error| {
        match error {
            // The download cap is about the EXE size, not a document body.
            crate::net::NetError::Oversize => crate::t_pub("update_err_download_size"),
            other => net_error(other),
        }
    })
}

// BCrypt SHA-256 (bcrypt.dll) keeps the runtime dependency set at "Windows
// system DLLs" — no hash crate.
fn sha256_file(path: &Path) -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
        BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
        BCryptHashData, BCryptOpenAlgorithmProvider,
    };

    struct HashGuard(BCRYPT_HASH_HANDLE);
    impl Drop for HashGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = BCryptDestroyHash(self.0);
            }
        }
    }

    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut algorithm = BCRYPT_ALG_HANDLE::default();
    unsafe {
        BCryptOpenAlgorithmProvider(
            &mut algorithm,
            windows::core::w!("SHA256"),
            windows::core::PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
        .ok()
        .map_err(|error| error.to_string())?;
    }
    let result = (|| -> Result<String, String> {
        let mut handle = BCRYPT_HASH_HANDLE::default();
        unsafe {
            BCryptCreateHash(algorithm, &mut handle, None, None, 0)
                .ok()
                .map_err(|error| error.to_string())?;
        }
        let _hash = HashGuard(handle);
        let mut digest = [0u8; 32];
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
            if read == 0 {
                break;
            }
            unsafe {
                BCryptHashData(_hash.0, &buffer[..read], 0)
                    .ok()
                    .map_err(|error| error.to_string())?;
            }
        }
        unsafe {
            BCryptFinishHash(_hash.0, &mut digest, 0)
                .ok()
                .map_err(|error| error.to_string())?;
        }
        Ok(candykit_core::encoding::hex_lower(&digest))
    })();
    unsafe {
        let _ = BCryptCloseAlgorithmProvider(algorithm, 0);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_numeric_and_prerelease() {
        use std::cmp::Ordering;
        assert_eq!(compare_versions("2.3.0", "2.3.0"), Ordering::Equal);
        assert_eq!(compare_versions("0.10.0", "0.9.0"), Ordering::Greater);
        assert_eq!(compare_versions("v2.3.1", "2.3.0"), Ordering::Greater);
        // Prerelease identifiers follow semver precedence.
        assert_eq!(
            compare_versions("1.0.0-rc.2", "1.0.0-rc.1"),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions("1.0.0-rc.9", "1.0.0-rc.10"),
            Ordering::Less
        );
        assert_eq!(compare_versions("1.0.0", "1.0.0-rc.1"), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0-rc.1", "1.0.0"), Ordering::Less);
        assert_eq!(
            compare_versions("1.0.0-alpha.9", "1.0.0-beta.1"),
            Ordering::Less
        );
        // Build metadata never changes precedence.
        assert_eq!(compare_versions("1.0.0+a", "1.0.0+b"), Ordering::Equal);
        // Unparseable input degrades to a stable string comparison: letters
        // sort after digits, so "ci" reads as newer than any release.
        assert_eq!(compare_versions("ci", "2.0.0"), Ordering::Greater);
    }

    #[test]
    fn releases_atom_parses_tags_in_order() {
        let xml = r#"<?xml version="1.0"?>
<feed><entry>
  <link rel="alternate" type="text/html" href="https://github.com/o/r/releases/tag/v0.2.0"/>
  <title>v0.2.0</title>
</entry><entry>
  <link rel="alternate" type="text/html" href="https://github.com/o/r/releases/tag/v0.1.0"/>
</entry></feed>"#;
        assert_eq!(parse_releases_atom(xml), vec!["v0.2.0", "v0.1.0"]);
        let self_link = "<entry><link rel=\"alternate\" href=\"https://github.com/o/r/releases/tag/v1.0.0\"/><link rel=\"self\" href=\"https://x/atom\"/></entry>";
        assert_eq!(parse_releases_atom(self_link), vec!["v1.0.0"]);
    }

    #[test]
    fn latest_stable_tag_skips_prereleases_and_takes_highest_stable() {
        let tags = vec![
            "v2.0.0-rc.1".to_string(),
            "v1.9.1-dev.3".to_string(),
            "v1.8.1".to_string(), // A later maintenance release on the old branch.
            "v1.9.0".to_string(),
            "v1.8.0-beta.2".to_string(),
        ];
        assert_eq!(latest_stable_tag(&tags).as_deref(), Some("1.9.0"));
        // Every hyphenated tag is a prerelease, whatever the suffix.
        let all_pre = vec![
            "v2.0.0-rc.1".to_string(),
            "v1.9.0-nightly".to_string(),
            "v1.9.0-preview".to_string(),
        ];
        assert_eq!(latest_stable_tag(&all_pre), None);
        // Build metadata is not a prerelease marker (kept verbatim; the
        // comparison ignores it).
        let build = vec!["v2.0.0+build.1".to_string()];
        assert_eq!(latest_stable_tag(&build).as_deref(), Some("2.0.0+build.1"));
    }

    #[test]
    fn sha256sums_binds_the_digest_to_the_exact_asset() {
        const NAME: &str = "IdleTrigger-x64.exe";
        let hex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        // BSD-style marker plus CRLF, uppercase normalized to lowercase.
        let sums = format!(
            "{hex} *IdleTrigger-x86.exe\r\n{} *{NAME}\r\n",
            hex.to_ascii_uppercase()
        );
        assert_eq!(parse_sha256sums(&sums, NAME).as_deref(), Some(hex));
        // Plain double-space form also parses.
        assert_eq!(
            parse_sha256sums(&format!("{hex}  {NAME}\n"), NAME).as_deref(),
            Some(hex)
        );
        // Wrong asset, malformed hex, no space: no match.
        assert_eq!(parse_sha256sums(&format!("{hex} *other.exe"), NAME), None);
        assert_eq!(parse_sha256sums(&format!("01 *{NAME}"), NAME), None);
        assert_eq!(parse_sha256sums(&format!("{hex}*{NAME}"), NAME), None);
        assert_eq!(parse_sha256sums("", NAME), None);
    }

    #[test]
    fn api_rejection_classifies_rate_limit_tiers() {
        assert!(matches!(
            classify_api_rejection(403, Some("0"), Some("1000120"), None, 1_000_000),
            ApiRejection::RateLimit { minutes: 2 }
        ));
        assert!(matches!(
            classify_api_rejection(403, Some("0"), Some("999999"), None, 1_000_000),
            ApiRejection::RateLimit { minutes: 0 }
        ));
        assert!(matches!(
            classify_api_rejection(429, Some("0"), None, None, 0),
            ApiRejection::RateLimit { minutes: 0 }
        ));
        assert!(matches!(
            classify_api_rejection(403, Some("42"), None, Some("60"), 0),
            ApiRejection::RetryAfter { minutes: 1 }
        ));
        assert!(matches!(
            classify_api_rejection(404, Some("42"), Some("1000120"), None, 0),
            ApiRejection::Status(404)
        ));
        assert!(matches!(
            classify_api_rejection(500, Some("0"), Some("1000120"), Some("60"), 0),
            ApiRejection::Status(500)
        ));
    }

    fn api_asset_json(digest: Option<String>, url: &str, channel: &Channel) -> Json {
        let mut asset = serde_json::json!({
            "name": channel.asset,
            "state": "uploaded",
            "browser_download_url": url,
        });
        if let Some(digest) = digest {
            asset["digest"] = serde_json::json!(digest);
        }
        serde_json::json!({
            "tag_name": "v0.2.0",
            "draft": false,
            "prerelease": false,
            "assets": [asset],
        })
    }

    fn channel_asset_url(channel: &Channel) -> String {
        format!(
            "https://github.com/{}/releases/download/v0.2.0/{}",
            channel.repo, channel.asset
        )
    }

    #[test]
    fn api_asset_requires_exact_tag_url_and_digest() {
        let url = channel_asset_url(&LEGACY);
        let digest = format!("sha256:{}", "ab".repeat(32));
        let (asset_url, returned) = parse_api_asset(
            &api_asset_json(Some(digest.clone()), &url, &LEGACY),
            "0.2.0",
            &LEGACY,
        )
        .unwrap();
        assert_eq!(asset_url, url);
        assert_eq!(returned, "ab".repeat(32));
        // Missing digest, version drift, draft state: rejected.
        assert!(parse_api_asset(&api_asset_json(None, &url, &LEGACY), "0.2.0", &LEGACY).is_err());
        assert!(
            parse_api_asset(
                &api_asset_json(Some(digest.clone()), &url, &LEGACY),
                "0.3.0",
                &LEGACY
            )
            .is_err()
        );
        let mut draft = api_asset_json(Some(digest.clone()), &url, &LEGACY);
        draft["draft"] = serde_json::json!(true);
        assert!(parse_api_asset(&draft, "0.2.0", &LEGACY).is_err());
        // Unexpected host/path/query: rejected.
        assert!(
            parse_api_asset(
                &api_asset_json(
                    Some(digest.clone()),
                    &format!("https://objects.githubusercontent.com/x/{}", LEGACY.asset),
                    &LEGACY
                ),
                "0.2.0",
                &LEGACY
            )
            .is_err()
        );
        assert!(
            parse_api_asset(
                &api_asset_json(
                    Some(digest),
                    &format!("{}?x=1", channel_asset_url(&LEGACY)),
                    &LEGACY
                ),
                "0.2.0",
                &LEGACY
            )
            .is_err()
        );
    }

    #[test]
    fn api_asset_rejects_the_other_channels_release() {
        // The two channels name assets differently, so a legacy release must
        // not validate against the primary channel and vice versa — each
        // channel stays exactly as strict as the single-channel era.
        let digest = format!("sha256:{}", "ab".repeat(32));
        let legacy_release =
            api_asset_json(Some(digest.clone()), &channel_asset_url(&LEGACY), &LEGACY);
        assert!(parse_api_asset(&legacy_release, "0.2.0", &PRIMARY).is_err());
        let primary_release = api_asset_json(Some(digest), &channel_asset_url(&PRIMARY), &PRIMARY);
        assert!(parse_api_asset(&primary_release, "0.2.0", &LEGACY).is_err());
        assert!(parse_api_asset(&primary_release, "0.2.0", &PRIMARY).is_ok());
    }

    #[test]
    fn channel_fallback_prefers_primary_and_reports_its_error() {
        let offered = Some("3.0.0".to_string());
        // A primary that answered — offer or "up to date" — is final.
        assert_eq!(
            resolve_channel_result(Ok(offered.clone()), Err("e".into())),
            Ok(offered.clone())
        );
        assert_eq!(
            resolve_channel_result(Ok(None), Ok(offered.clone())),
            Ok(None)
        );
        // Primary failure falls back to the legacy answer.
        assert_eq!(resolve_channel_result(Err("e".into()), Ok(None)), Ok(None));
        assert_eq!(
            resolve_channel_result(Err("e".into()), Ok(offered.clone())),
            Ok(offered)
        );
        // Both failed: the primary error names the channel we target.
        assert_eq!(
            resolve_channel_result(Err("primary".into()), Err("legacy".into())),
            Err("primary".into())
        );
    }

    #[test]
    fn api_asset_rejects_duplicate_windows_assets() {
        let url = channel_asset_url(&LEGACY);
        let mut json = api_asset_json(Some(format!("sha256:{}", "ab".repeat(32))), &url, &LEGACY);
        let asset = json["assets"][0].clone();
        json["assets"].as_array_mut().unwrap().push(asset);
        assert!(parse_api_asset(&json, "0.2.0", &LEGACY).is_err());
    }

    #[test]
    fn replacement_script_stages_and_atomically_replaces() {
        let script = replace_script(
            Path::new(r"C:\cache\IdleTrigger-x64.exe"),
            Path::new(r"C:\app\IdleTrigger.exe"),
            &"a".repeat(64),
        );
        assert!(script.contains("Copy-Item -LiteralPath $src -Destination $new"));
        assert!(script.contains("[System.IO.File]::Replace($new, $dst, $old, $true)"));
        assert!(script.contains("Get-FileHash -Algorithm SHA256"));
        assert!(script.contains("Start-Process -FilePath $dst"));
        assert!(script.contains(REPLACE_ERROR_LOG));
        assert!(!script.contains("Move-Item -LiteralPath $dst -Destination $old"));
        // The failure path relaunches whatever $dst holds — a failed round
        // must never leave the app down — except an updated build that is
        // still alive (startup-confirmation timeout keeps it running).
        assert!(script.contains("$updatedAlive"));
        assert_eq!(script.matches("Start-Process -FilePath $dst").count(), 2);
    }

    #[test]
    fn cleanup_only_runs_with_a_matching_success_marker() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp = |tag: &str| {
            let dir = std::env::temp_dir().join(format!(
                "idletrigger-selfupdate-{tag}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        };

        // No marker: the previous round never started, nothing is touched.
        let dir = temp("nomarker");
        let staged = dir.join(STAGED_NAME);
        std::fs::write(&staged, b"new").unwrap();
        assert!(!cleanup_applied_update_in(&dir, "1.2.3", None));
        assert!(staged.exists());
        assert!(!replace_error_is_stale(&dir, "1.2.3"));
        let nomarker_dir = dir;

        // Marker mismatch (replacement failed or rolled back): keep staging,
        // backup and marker for the retry window.
        let dir = temp("mismatch");
        std::fs::write(dir.join(STAGED_NAME), b"new").unwrap();
        std::fs::write(dir.join(PENDING_APPLY_MARKER), "1.9.9").unwrap();
        let old = temp("mismatch-old").join("IdleTrigger.exe.old");
        std::fs::write(&old, b"old").unwrap();
        assert!(!replace_error_is_stale(&dir, "1.2.3"));
        assert!(!cleanup_applied_update_in(&dir, "1.2.3", Some(&old)));
        assert!(dir.join(STAGED_NAME).exists());
        assert!(dir.join(PENDING_APPLY_MARKER).exists());
        assert!(old.exists());
        let mismatch_dir = dir;
        let mismatch_old = old.parent().unwrap().to_path_buf();

        // Matching marker (running == target): reclaim everything, idempotent.
        // A replace-error trail alongside it is stale (confirmation timeout
        // while the updated build was already up).
        let dir = temp("match");
        std::fs::write(dir.join(STAGED_NAME), b"new").unwrap();
        std::fs::write(dir.join(REPLACE_SCRIPT), b"script").unwrap();
        std::fs::write(dir.join(PENDING_APPLY_MARKER), "1.2.3").unwrap();
        let old = temp("match-old").join("IdleTrigger.exe.old");
        std::fs::write(&old, b"old").unwrap();
        assert!(replace_error_is_stale(&dir, "1.2.3"));
        assert!(cleanup_applied_update_in(&dir, "1.2.3", Some(&old)));
        assert!(!dir.exists());
        assert!(!old.exists());
        assert!(!cleanup_applied_update_in(&dir, "1.2.3", Some(&old)));
        let match_old = old.parent().unwrap().to_path_buf();

        // A user's own file inside a folder named "update" must survive the
        // cleanup: only updater-written files are removed, and the folder is
        // dropped solely when that leaves it empty.
        let dir = temp("userfile");
        std::fs::write(dir.join(STAGED_NAME), b"new").unwrap();
        std::fs::write(dir.join(PENDING_APPLY_MARKER), "1.2.3").unwrap();
        let user_file = dir.join("my-notes.txt");
        std::fs::write(&user_file, b"keep me").unwrap();
        assert!(cleanup_applied_update_in(&dir, "1.2.3", None));
        assert!(!dir.join(STAGED_NAME).exists());
        assert!(!dir.join(PENDING_APPLY_MARKER).exists());
        assert!(user_file.exists());
        assert!(dir.exists());

        let _ = std::fs::remove_dir_all(&mismatch_dir);
        let _ = std::fs::remove_dir_all(&mismatch_old);
        let _ = std::fs::remove_dir_all(&match_old);
        let _ = std::fs::remove_dir_all(&nomarker_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_error_log_is_drained_once() {
        let dir = std::env::temp_dir().join(format!(
            "idletrigger-selfupdate-error-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(REPLACE_ERROR_LOG),
            "\u{FEFF}replacement failed boom\r\n",
        )
        .unwrap();
        assert_eq!(
            drain_replace_error(&dir).as_deref(),
            Some("replacement failed boom")
        );
        assert_eq!(drain_replace_error(&dir), None);
        assert!(!dir.join(REPLACE_ERROR_LOG).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_script_escapes_unicode_single_quotes_and_guards_recovery() {
        let script = replace_script(
            Path::new(r"C:\Alex’s Tools\it's\update\staged.exe"),
            Path::new(r"C:\Alex’s Tools\it's\IdleTrigger.exe"),
            "AABB",
        );
        assert!(script.contains(r"C:\Alex’’s Tools\it''s\update\staged.exe"));
        assert!(script.contains(r"C:\Alex’’s Tools\it''s\IdleTrigger.exe"));
        assert!(script.contains("WaitForExit(30000)"));
        assert!(script.contains("-ErrorAction SilentlyContinue"));
    }

    #[test]
    fn manual_discovery_includes_prereleases_while_auto_stays_stable() {
        let tags: Vec<String> = ["v2.8.0", "v2.9.0-preview.1", "v2.9.0-preview.2"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(latest_tag(&tags, false).as_deref(), Some("2.8.0"));
        assert_eq!(latest_tag(&tags, true).as_deref(), Some("2.9.0-preview.2"));

        // Once the matching stable ships, it outranks its previews in both modes.
        let with_stable: Vec<String> = ["v2.8.0", "v2.9.0-preview.2", "v2.9.0"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(latest_tag(&with_stable, false).as_deref(), Some("2.9.0"));
        assert_eq!(latest_tag(&with_stable, true).as_deref(), Some("2.9.0"));
    }

    #[test]
    fn api_asset_allows_prerelease_only_for_prerelease_target() {
        let digest = "a".repeat(64);
        let payload = |tag: &str, pre: bool| -> Json {
            serde_json::json!({
                "tag_name": format!("v{tag}"),
                "draft": false,
                "prerelease": pre,
                "assets": [{
                    "name": PRIMARY.asset,
                    "state": "uploaded",
                    "browser_download_url": format!(
                        "https://github.com/{}/releases/download/v{tag}/{}",
                        PRIMARY.repo, PRIMARY.asset
                    ),
                    "digest": format!("sha256:{digest}"),
                }]
            })
        };
        assert!(
            parse_api_asset(
                &payload("2.9.0-preview.1", true),
                "2.9.0-preview.1",
                &PRIMARY
            )
            .is_ok()
        );
        assert!(parse_api_asset(&payload("2.9.0", true), "2.9.0", &PRIMARY).is_err());
    }

    #[test]
    fn parse_semver_rejects_empty_prerelease_segments() {
        assert!(parse_semver("2.9.0-").is_none());
        assert!(parse_semver("2.9.0-rc..1").is_none());
        assert!(parse_semver("2.9.0-.1").is_none());
        assert!(parse_semver("2.9.0-rc.1").is_some());
    }
}
