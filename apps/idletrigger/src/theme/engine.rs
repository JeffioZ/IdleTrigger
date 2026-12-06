//! Day/Night theme engine: scheduled light/dark switching (fixed times or
//! sunrise/sunset), Windows Personalize registry writes, and battery-based
//! dark preference, asynchronous location lookup, and fullscreen pause,
//! coordinating serial appearance operations and system recovery.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use crate::appearance::{self, RestoreSides};
use crate::settings::model::AppearanceChanges;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, RegCloseKey, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::core::PCWSTR;

/// Snoozed automatic switching: an absolute-minute deadline after which the
/// schedule resumes. Runtime-only, so a restart clears it. Manual switches
/// bypass this suppression entirely (they never consult the schedule).
static SNOOZE: Mutex<Option<i64>> = Mutex::new(None);

/// Transient status notice shown in place of the schedule subtitle for a
/// few seconds (light feedback for on-demand actions like theme repair).
static NOTICE: Mutex<Option<(String, std::time::Instant)>> = Mutex::new(None);

/// Applies the appearance configured for the currently active side. Used
/// right after settings save so configuration shows its effect immediately.
pub fn apply_current_side(changes: AppearanceChanges) {
    if changes.any() {
        enqueue(Request::ApplyAppearance(changes));
    }
}

/// Shows a short notice in the panel for a few seconds. Callers run inside
/// the WM_REFRESH_UI chain (or refresh afterwards) — no extra refresh is
/// posted here, one redundant full-panel repaint is one visible flicker.
pub(crate) fn show_notice(text: String) {
    *crate::runtime::lock(&NOTICE) = Some((text, std::time::Instant::now()));
}

/// The active notice, if it has not expired yet.
pub fn active_notice() -> Option<String> {
    let mut notice = crate::runtime::lock(&NOTICE);
    let (text, since) = notice.as_ref()?;
    if since.elapsed() < std::time::Duration::from_secs(4) {
        Some(text.clone())
    } else {
        *notice = None;
        None
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Switch(bool),
    ApplyAppearance(AppearanceChanges),
    Restore { defaults: bool, id: u64 },
    Repair,
}

#[derive(Default)]
struct ThemeRequests {
    pending: VecDeque<Request>,
    target: Option<bool>,
}

impl ThemeRequests {
    fn toggle(&mut self, current: bool) {
        let target = !self.target.unwrap_or(current);
        // Coalesce rapid clicks, but never move one across a save/restore
        // or repair. Those actions must keep the user's submission order.
        if let Some(Request::Switch(dark)) = self.pending.back_mut() {
            *dark = target;
        } else {
            self.pending.push_back(Request::Switch(target));
        }
        self.target = Some(target);
    }

    fn complete(&mut self) {
        if !self
            .pending
            .iter()
            .any(|request| matches!(request, Request::Switch(_)))
        {
            self.target = None;
        }
    }
}

static REQUESTS: Mutex<ThemeRequests> = Mutex::new(ThemeRequests {
    pending: VecDeque::new(),
    target: None,
});
pub(crate) enum Completion {
    Switch(Result<(), String>),
    Appearance(Result<(), String>),
    Restore(u64, RestoreSides),
    Repair(Result<(), String>),
}
static COMPLETIONS: Mutex<VecDeque<Completion>> = Mutex::new(VecDeque::new());
static REPAIR_RUNNING: AtomicBool = AtomicBool::new(false);
static RESTORE_RUNNING: AtomicBool = AtomicBool::new(false);
static THEME_OPERATION: Mutex<()> = Mutex::new(());
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
/// True while the GPU-pause log line has been emitted for the current
/// episode; cleared when the pause ends or the engine goes idle.
static GPU_PAUSE_LOGGED: AtomicBool = AtomicBool::new(false);

fn enqueue(request: Request) {
    {
        let mut requests = crate::runtime::lock(&REQUESTS);
        if let (Some(Request::ApplyAppearance(pending)), Request::ApplyAppearance(changes)) =
            (requests.pending.back_mut(), request)
        {
            pending.merge(changes);
        } else {
            requests.pending.push_back(request);
        }
    }
    wake();
}

fn current_dark() -> bool {
    crate::theme::read_light_preference(APP_BREED)
        .or_else(|| crate::theme::read_light_preference(BREED))
        .map(|light| !light)
        .unwrap_or_else(crate::theme::is_dark)
}

/// A helper theme can temporarily change Personalize while repairing it.
/// Clicks during that interval must toggle the stable pre-repair side.
struct RepairBaseline;
impl RepairBaseline {
    fn begin() -> Self {
        let mut requests = crate::runtime::lock(&REQUESTS);
        requests.target.get_or_insert_with(current_dark);
        Self
    }
}
impl Drop for RepairBaseline {
    fn drop(&mut self) {
        crate::runtime::lock(&REQUESTS).complete();
    }
}

/// Coalesces configuration, power, and location changes without doing work on the UI thread.
/// Does not invalidate an in-flight display topology recovery: display/resume
/// events bump `display_recovery::changed()` explicitly in `environment_changed`.
pub fn wake() {
    *crate::runtime::lock(&WAKE.0) = true;
    WAKE.1.notify_one();
}
/// Manual mode and its absolute local-time expiration minute.
static MANUAL_OVERRIDE: Mutex<Option<(bool, i64)>> = Mutex::new(None);

const BREED: &str = "SystemUsesLightTheme";
const APP_BREED: &str = "AppsUseLightTheme";

use crate::theme::PERSONALIZE_KEY;
use crate::wide;
use idletrigger_core::automation::parse_hhmm;

/// Local time snapshot (minutes + weekday).
struct LocalTime {
    minutes: i32,
    absolute_minutes: i64,
}

fn local_time() -> LocalTime {
    unsafe {
        let st = windows::Win32::System::SystemInformation::GetLocalTime();
        let mut ft = windows::Win32::Foundation::FILETIME::default();
        let _ = windows::Win32::System::Time::SystemTimeToFileTime(&st, &mut ft);
        LocalTime {
            minutes: st.wHour as i32 * 60 + st.wMinute as i32,
            absolute_minutes: (((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64) as i64
                / 600_000_000,
        }
    }
}

/// NOAA solar approximation for sunrise/sunset in minutes-from-midnight.
/// Inputs: latitude/longitude degrees, day-of-year. Returns (sunrise, sunset).
/// Accuracy is ±5 minutes — adequate for theme switching.
fn solar_times(lat: f64, lon: f64, day_of_year: i32) -> Option<(i32, i32)> {
    if !lat.is_finite()
        || !lon.is_finite()
        || lat.abs() > 90.0
        || lon.abs() > 180.0
        || !(1..=366).contains(&day_of_year)
    {
        return None;
    }
    let gamma = 2.0 * std::f64::consts::PI / 365.0 * (day_of_year as f64 - 1.0 + 0.5);
    let eq_time = 229.18
        * (0.000075 + 0.001868 * gamma.cos()
            - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());
    let decl = 0.006918 - 0.399912 * gamma.cos() + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.00148 * (3.0 * gamma).sin();
    let lat_rad = lat.to_radians();

    let hour_angle_deg = ((std::f64::consts::PI / 180.0 * 90.833).cos()
        / (lat_rad.cos() * decl.cos())
        - lat_rad.tan() * decl.tan())
    .acos();
    if hour_angle_deg.is_nan() {
        return None; // polar day/night
    }
    // Half-day offset from solar noon, in minutes (NOAA hour angle × 4):
    // sunrise = noon − offset, sunset = noon + offset.
    let half_day_min = 4.0 * hour_angle_deg.to_degrees();
    // Solar noon is UTC minutes; Go adds the local zone offset (incl. DST)
    // before use — without it the schedule shifts by the whole timezone.
    // The offset is sampled once with the CURRENT DST state, so on a DST
    // transition day the far side of the switch can be off by one hour.
    let solar_noon_utc = 720.0 - 4.0 * lon - eq_time;
    let offset = local_utc_offset_minutes() as f64;
    let solar_noon = solar_noon_utc + offset;
    let sunrise = solar_noon - half_day_min;
    let sunset = solar_noon + half_day_min;
    // Clamp into the day (Go wrap loops).
    Some((
        (sunrise.round() as i32).rem_euclid(1440),
        (sunset.round() as i32).rem_euclid(1440),
    ))
}

/// Local-zone UTC offset in minutes, DST included (Go time.Time.Zone()).
fn local_utc_offset_minutes() -> i32 {
    use windows::Win32::System::SystemServices::TIME_ZONE_ID_DAYLIGHT;
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    unsafe {
        let mut tzi = TIME_ZONE_INFORMATION::default();
        let state = GetTimeZoneInformation(&mut tzi);
        use windows::Win32::System::SystemServices::TIME_ZONE_ID_STANDARD;
        let bias = tzi.Bias
            + if state == TIME_ZONE_ID_DAYLIGHT {
                tzi.DaylightBias
            } else if state == TIME_ZONE_ID_STANDARD {
                tzi.StandardBias
            } else {
                0
            };
        -bias
    }
}

/// Nonblocking location resolution: cached IP, timezone, UTC offset, default.
pub fn location(ip_enabled: bool) -> (f64, f64, &'static str) {
    if ip_enabled && let Some((lat, lon)) = crate::iplocate::request() {
        return (lat, lon, "theme_location_ip");
    }
    unsafe {
        let mut zone = windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION::default();
        let state = windows::Win32::System::Time::GetDynamicTimeZoneInformation(&mut zone);
        let len = zone
            .TimeZoneKeyName
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(zone.TimeZoneKeyName.len());
        let key = String::from_utf16_lossy(&zone.TimeZoneKeyName[..len]);
        let coordinates = match key.as_str() {
            "China Standard Time" => Some((39.9, 116.4)),
            "Taipei Standard Time" => Some((25.0, 121.5)),
            "Tokyo Standard Time" => Some((35.7, 139.7)),
            "Korea Standard Time" => Some((37.6, 127.0)),
            "Singapore Standard Time" => Some((1.35, 103.8)),
            "India Standard Time" => Some((28.6, 77.2)),
            "Pakistan Standard Time" => Some((24.86, 67.0)),
            "Sri Lanka Standard Time" => Some((6.93, 79.86)),
            "SE Asia Standard Time" => Some((13.75, 100.5)),
            "West Asia Standard Time" => Some((41.31, 69.24)),
            "Central Asia Standard Time" => Some((43.24, 76.89)),
            "Ekaterinburg Standard Time" => Some((56.84, 60.61)),
            "W. Europe Standard Time" => Some((52.5, 13.4)),
            "GMT Standard Time" => Some((51.5, -0.1)),
            "Central Europe Standard Time" => Some((48.2, 16.4)),
            "FLE Standard Time" => Some((50.45, 30.52)),
            "E. Europe Standard Time" => Some((50.4, 30.5)),
            "Turkish Standard Time" => Some((41.05, 28.98)),
            "Turkey Standard Time" => Some((41.05, 28.98)),
            "Russian Standard Time" => Some((55.8, 37.6)),
            "Israel Standard Time" => Some((32.08, 34.78)),
            "Arabic Standard Time" => Some((24.71, 46.68)),
            "Arab Standard Time" => Some((25.2, 55.27)),
            "Iran Standard Time" => Some((35.69, 51.39)),
            "South Africa Standard Time" => Some((-26.2, 28.05)),
            "E. Africa Standard Time" => Some((-1.29, 36.82)),
            "W. Central Africa Standard Time" => Some((6.45, 3.39)),
            "Eastern Standard Time" => Some((40.7, -74.0)),
            "Central Standard Time" => Some((41.9, -87.6)),
            "Central Standard Time (Mexico)" => Some((19.43, -99.13)),
            "Mountain Standard Time" => Some((33.4, -112.0)),
            "Pacific Standard Time" => Some((34.0, -118.2)),
            "Alaskan Standard Time" => Some((61.2, -149.9)),
            "Hawaiian Standard Time" => Some((21.3, -157.8)),
            "Central America Standard Time" => Some((14.63, -90.51)),
            "SA Western Standard Time" => Some((4.71, -74.07)),
            "SA Pacific Standard Time" => Some((-12.05, -77.04)),
            "E. South America Standard Time" => Some((-23.5, -46.6)),
            "Argentina Standard Time" => Some((-34.6, -58.4)),
            "Pacific SA Standard Time" => Some((-33.45, -70.67)),
            // Atlantic Canada (Halifax); the old entry pointed at Buenos
            // Aires — southern hemisphere, seasons inverted for the region.
            "Atlantic Standard Time" => Some((44.65, -63.57)),
            "AUS Eastern Standard Time" => Some((-33.9, 151.2)),
            // Darwin (UTC+9:30); Adelaide belongs to Cen. Australia below.
            "AUS Central Standard Time" => Some((-12.46, 130.84)),
            "Cen. Australia Standard Time" => Some((-34.9, 138.6)),
            "New Zealand Standard Time" => Some((-36.8, 174.8)),
            _ => None,
        };
        if let Some((lat, lon)) = coordinates {
            return (lat, lon, "theme_location_timezone");
        }
        if state <= 2 {
            // Northern-hemisphere mid-latitude guess: a UTC offset alone
            // carries no hemisphere signal, so southern unmapped zones get
            // inverted seasons here. Users there should enable IP location.
            return (
                35.0,
                (local_utc_offset_minutes() as f64 / 4.0).clamp(-180.0, 180.0),
                "theme_location_utc_offset",
            );
        }
        (39.9, 116.4, "theme_location_default")
    }
}

fn next_transition(absolute: i64, minutes: i32, window: Option<(i32, i32)>) -> i64 {
    let Some((light, dark)) = window else {
        return absolute + (1440 - minutes) as i64;
    };
    let delay = |boundary: i32| {
        let delta = (boundary - minutes).rem_euclid(1440);
        if delta == 0 { 1440 } else { delta }
    };
    absolute + delay(light).min(delay(dark)) as i64
}

/// How long the engine loop sleeps: right up to the next schedule boundary
/// (waking ~250ms early so the switch lands on the minute), capped at the
/// 60s cadence — the cap keeps periodic re-evaluation (solar window, state
/// drift) alive when the boundary is hours away. External events still
/// interrupt via the WAKE condvar.
fn next_wake_delay() -> Duration {
    const MAX: Duration = Duration::from_secs(60);
    let Some((light, dark)) = light_window() else {
        return MAX;
    };
    // Second-granular countdown to the boundary: local_time's minute
    // truncation would round every wait up to a full minute (the fixed
    // pre-change cadence) and never land on the boundary itself.
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let now_secs = u64::from(st.wHour) * 3600 + u64::from(st.wMinute) * 60 + u64::from(st.wSecond);
    let delay = |boundary: i32| {
        let delta = (i64::from(boundary) * 60 - now_secs as i64).rem_euclid(86_400);
        if delta == 0 { 86_400 } else { delta }
    };
    let secs = delay(light).min(delay(dark)) as u64;
    Duration::from_secs(secs)
        .saturating_sub(Duration::from_millis(250))
        .min(MAX)
}

fn day_of_year_now() -> i32 {
    unsafe {
        let st = windows::Win32::System::SystemInformation::GetLocalTime();
        // Simple cumulative days-per-month (non-leap approximation + Feb 29 bump).
        let leap = (st.wYear.is_multiple_of(4) && !st.wYear.is_multiple_of(100))
            || st.wYear.is_multiple_of(400);
        let mut doy = st.wDay as i32;
        for m in 1..st.wMonth {
            doy += match m {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 => {
                    if leap {
                        29
                    } else {
                        28
                    }
                }
                _ => 0,
            };
        }
        doy
    }
}

/// Computes the light window in minutes (start, end). Returns None when the
/// schedule cannot be determined.
pub fn solar_window(ip_enabled: bool) -> Option<(i32, i32)> {
    let (lat, lon, _) = location(ip_enabled);
    solar_times(lat, lon, day_of_year_now())
}

fn light_window() -> Option<(i32, i32)> {
    let (mode, light_str, dark_str, ip_enabled) = crate::cfg_map(|c| {
        (
            c.theme_mode.clone(),
            c.theme_light_time.clone(),
            c.theme_dark_time.clone(),
            c.theme_ip_location_enabled,
        )
    });
    if mode == "fixed" {
        return Some((parse_hhmm(&light_str)?, parse_hhmm(&dark_str)?));
    }
    solar_window(ip_enabled).or_else(|| Some((parse_hhmm(&light_str)?, parse_hhmm(&dark_str)?)))
}
/// Whether the schedule says dark right now.
fn scheduled_dark() -> Option<bool> {
    let light = light_window()?;
    let now = local_time();
    let (start, end) = light;
    if start <= end {
        Some(!(now.minutes >= start && now.minutes < end))
    } else {
        // Window crossing midnight.
        Some(!(now.minutes >= start || now.minutes < end))
    }
}

/// Writes and verifies both Personalize values.
fn apply_windows_theme(dark: bool) -> Result<(), String> {
    crate::background_io::ensure_running()?;
    unsafe {
        let key = wide(PERSONALIZE_KEY);
        let mut hkey = HKEY::default();
        let opened = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_READ | KEY_WRITE,
            &mut hkey,
        );
        if opened != ERROR_SUCCESS {
            return Err(format!("open Personalize: {}", opened.0));
        }
        let result = apply_preferences(
            dark,
            |name| {
                let mut value = 0u32;
                let mut kind = REG_DWORD;
                let mut size = 4;
                let status = windows::Win32::System::Registry::RegQueryValueExW(
                    hkey,
                    PCWSTR(wide(name).as_ptr()),
                    None,
                    Some(&mut kind),
                    Some((&mut value as *mut u32).cast()),
                    Some(&mut size),
                );
                if status == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
                    return Ok(None);
                }
                if status != ERROR_SUCCESS || kind != REG_DWORD || size != 4 || value > 1 {
                    return Err(format!(
                        "read Personalize {name}: invalid value or error {}",
                        status.0
                    ));
                }
                Ok(Some(value))
            },
            |name, value| {
                let status = match value {
                    Some(value) => RegSetValueExW(
                        hkey,
                        PCWSTR(wide(name).as_ptr()),
                        None,
                        REG_DWORD,
                        Some(&value.to_le_bytes()),
                    ),
                    None => windows::Win32::System::Registry::RegDeleteValueW(
                        hkey,
                        PCWSTR(wide(name).as_ptr()),
                    ),
                };
                if status == ERROR_SUCCESS
                    || (value.is_none()
                        && status == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND)
                {
                    Ok(())
                } else {
                    Err(format!("write Personalize {name}: {}", status.0))
                }
            },
        );
        if result.is_ok() {
            if !dark {
                // Light mode washes the taskbar accent away; forcing the stored
                // ColorPrevalence off keeps the Personalization state in sync
                // (Auto Dark Mode's SystemSwitch does the same). Remember when
                // we cleared it so switching back to dark restores the user's
                // taskbar accent. Best effort: a failure never rolls back the
                // theme switch itself.
                match disable_taskbar_accent_in_light(hkey) {
                    Ok(true) => crate::automation::set_restore_taskbar_accent(true),
                    Ok(false) => {}
                    Err(error) => {
                        crate::log_line(&format!("disable taskbar accent in light failed: {error}"))
                    }
                }
            } else if crate::automation::take_restore_taskbar_accent()
                && let Err(error) = restore_taskbar_accent_in_dark(hkey)
            {
                crate::log_line(&format!("restore taskbar accent in dark failed: {error}"));
            }
        }
        let _ = RegCloseKey(hkey);
        result
    }
}

static SHELL_WAIT_LOGGED: AtomicBool = AtomicBool::new(false);

fn shell_tray_ready() -> bool {
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::FindWindowW(
            windows::core::w!("Shell_TrayWnd"),
            PCWSTR::null(),
        )
        .is_ok_and(|hwnd| !hwnd.is_invalid())
    }
}

/// Clears `ColorPrevalence == 1` (accent color on Start/taskbar) and reports
/// whether it was active; any other value, including a missing one, stays
/// untouched.
fn disable_taskbar_accent_in_light(hkey: HKEY) -> Result<bool, String> {
    unsafe {
        let name = wide("ColorPrevalence");
        let mut value = 0u32;
        let mut kind = REG_DWORD;
        let mut size = 4;
        let status = windows::Win32::System::Registry::RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut kind),
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        );
        if status != ERROR_SUCCESS || kind != REG_DWORD || size != 4 || value != 1 {
            return Ok(false);
        }
        let status = RegSetValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            REG_DWORD,
            Some(&0u32.to_le_bytes()),
        );
        if status == ERROR_SUCCESS {
            Ok(true)
        } else {
            Err(format!("write Personalize ColorPrevalence: {}", status.0))
        }
    }
}

/// Restores `ColorPrevalence = 1` when returning to dark mode after
/// `disable_taskbar_accent_in_light` cleared it for light mode.
fn restore_taskbar_accent_in_dark(hkey: HKEY) -> Result<(), String> {
    unsafe {
        let name = wide("ColorPrevalence");
        let status = RegSetValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            REG_DWORD,
            Some(&1u32.to_le_bytes()),
        );
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("restore Personalize ColorPrevalence: {}", status.0))
        }
    }
}

/// Restore attempted values if a write or read-back fails. Untouched values
/// stay untouched, and missing values remain absent after rollback.
fn apply_preferences(
    dark: bool,
    mut read: impl FnMut(&str) -> Result<Option<u32>, String>,
    mut write: impl FnMut(&str, Option<u32>) -> Result<(), String>,
) -> Result<(), String> {
    let names = [BREED, APP_BREED];
    let previous = [read(names[0])?, read(names[1])?];
    let desired = Some(u32::from(!dark));
    let mut attempted = 0;
    let result = (|| {
        for name in names {
            attempted += 1;
            write(name, desired)?;
        }
        for name in names {
            if read(name)? != desired {
                return Err(format!("verify Personalize {name}: value not retained"));
            }
        }
        Ok(())
    })();
    if let Err(mut error) = result {
        for (name, value) in names.into_iter().zip(previous).take(attempted).rev() {
            if let Err(rollback) = write(name, value) {
                error.push_str(&format!("; rollback failed: {rollback}"));
            }
        }
        return Err(error);
    }
    Ok(())
}

fn manual_override() -> Option<(bool, i64)> {
    let mut manual = crate::runtime::lock(&MANUAL_OVERRIDE);
    if manual.is_some_and(|(_, expiry)| local_time().absolute_minutes >= expiry) {
        *manual = None;
    }
    *manual
}

/// Explicit choice holds until the next boundary. Battery preference
/// overrides the schedule (including snooze), but never that choice.
fn automatic_target() -> Option<bool> {
    if let Some((dark, _)) = manual_override() {
        return Some(dark);
    }
    if !crate::ON_AC.load(Ordering::SeqCst) && crate::cfg_map(|c| c.theme_dark_on_battery) {
        return Some(true);
    }
    if snooze_active() {
        None
    } else {
        scheduled_dark()
    }
}

pub fn manual_override_status() -> Option<String> {
    let (dark, expiry) = manual_override()?;
    Some(crate::t_args(
        if dark {
            "theme_manual_dark_until"
        } else {
            "theme_manual_light_until"
        },
        &[&deadline_text(expiry)],
    ))
}

fn matches_theme(target: bool) -> bool {
    [BREED, APP_BREED]
        .into_iter()
        .all(|name| crate::theme::read_light_preference(name) == Some(!target))
}

/// Poll target: applies the theme and updates our own follow layer.
fn tick() {
    let generation = crate::display_recovery::generation();
    if !crate::runtime::lock(&REQUESTS).pending.is_empty() {
        return;
    }
    let enabled = crate::cfg_map(|c| c.theme_switch_enabled);
    if !enabled {
        return;
    }
    let operation = crate::runtime::lock(&THEME_OPERATION);
    if !crate::cfg_map(|c| c.theme_switch_enabled) {
        return;
    }
    let Some(target) = automatic_target() else {
        return;
    };
    // Cheap gate first: with the theme already matching and no pending
    // recovery there is nothing to switch, and the pause probes below must
    // not run as an idle poll — the GPU probe costs a 2×500ms sampling
    // baseline plus a PDH enumeration.
    if matches_theme(target) && !crate::display_recovery::pending() {
        GPU_PAUSE_LOGGED.store(false, Ordering::SeqCst);
        return;
    }
    // Cold-boot guard (ADM #1227): switching before Explorer's taskbar shell
    // exists on Windows 11 24H2+ can leave taskbar and apps in mixed colors.
    if !shell_tray_ready() {
        if !SHELL_WAIT_LOGGED.swap(true, Ordering::SeqCst) {
            crate::log_line("theme engine: waiting for Shell_TrayWnd before switching");
        }
        return;
    }
    SHELL_WAIT_LOGGED.store(false, Ordering::SeqCst);
    // Fullscreen / presentation pause, then windowed GPU activity (Go
    // DetectThemeSwitchPause: 4 levels, GPU is the windowed-game check).
    // One config read feeds both probes; both must never run twice per tick.
    let skip_pause = crate::cfg_map(|c| c.theme_skip_fullscreen);
    if skip_pause && crate::display::foreground_is_fullscreen() {
        return;
    }
    if skip_pause && crate::gpu_activity::foreground_gpu_active() {
        // Log the pause once per pause episode, not once per tick.
        if !GPU_PAUSE_LOGGED.swap(true, Ordering::SeqCst) {
            crate::log_line("theme engine: paused by foreground GPU activity");
        }
        return;
    }
    GPU_PAUSE_LOGGED.store(false, Ordering::SeqCst);
    drop(operation);
    let Some(prepared) = crate::display_recovery::prepare(generation) else {
        return;
    };
    let operation = crate::runtime::lock(&THEME_OPERATION);
    if !prepared.current()
        || !crate::runtime::lock(&REQUESTS).pending.is_empty()
        || !crate::cfg_map(|c| c.theme_switch_enabled)
    {
        return;
    }
    if crate::cfg_map(|c| c.theme_skip_fullscreen) && crate::display::foreground_is_fullscreen() {
        return;
    }
    // Preparing display recovery can take seconds. Re-read both the
    // deadline and Windows' actual state before committing a decision.
    let Some(target) = automatic_target() else {
        return;
    };
    let matches_target = matches_theme(target);
    if !matches_target {
        if let Err(error) = apply_windows_theme(target) {
            crate::log_line(&format!("theme switch failed: {error}"));
            return;
        }
        let _ = appearance::apply(target, AppearanceChanges::ALL);
        crate::display_recovery::transition_applied();
    }
    drop(operation);
    // Let the theme-change broadcast settle before recovery finishes, but
    // stay interruptible: a queued manual switch must not wait out the full
    // window. The wake flag itself is consumed by the loop's own wait.
    {
        let pending = crate::runtime::lock(&WAKE.0);
        let _ = WAKE
            .1
            .wait_timeout_while(pending, Duration::from_millis(1200), |pending| !*pending);
    }
    let operation = crate::runtime::lock(&THEME_OPERATION);
    let mut ran_recovery = false;
    if prepared.current() && crate::cfg_map(|c| c.theme_switch_enabled) {
        let _baseline = RepairBaseline::begin();
        crate::display_recovery::finish(prepared, !matches_target);
        ran_recovery = true;
    }
    drop(operation);
    if !crate::EXITING.load(Ordering::SeqCst) && (!matches_target || ran_recovery) {
        crate::theme::repair::notify_theme_changed();
    }
}

/// Spawns the theme scheduler thread (1-minute cadence is enough).
pub fn spawn() -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("theme-engine".into())
        .spawn(|| {
            loop {
                if crate::EXITING.load(Ordering::SeqCst) {
                    return;
                }
                let request = crate::runtime::lock(&REQUESTS).pending.pop_front();
                if let Some(request) = request {
                    let mut completion = None;
                    crate::runtime::catch_and_log("theme-operation", || {
                        completion = Some(run_request(request));
                    });
                    let completion = completion.unwrap_or_else(|| {
                        let error = crate::t_pub("theme_operation_interrupted");
                        match request {
                            Request::Switch(_) => Completion::Switch(Err(error)),
                            Request::ApplyAppearance(_) => Completion::Appearance(Err(error)),
                            Request::Restore { id, .. } => {
                                Completion::Restore(id, (Some(Err(error)), None))
                            }
                            Request::Repair => Completion::Repair(Err(error)),
                        }
                    });
                    // Completion cleanup must run even after a native-operation panic.
                    match request {
                        Request::Switch(_) => crate::runtime::lock(&REQUESTS).complete(),
                        Request::Repair => REPAIR_RUNNING.store(false, Ordering::SeqCst),
                        Request::Restore { .. } => RESTORE_RUNNING.store(false, Ordering::SeqCst),
                        Request::ApplyAppearance(_) => {}
                    }
                    crate::runtime::lock(&COMPLETIONS).push_back(completion);
                    crate::request_update_refresh();
                    continue;
                }
                crate::runtime::catch_and_log("theme-engine", || {
                    tick();
                    let pending = crate::runtime::lock(&WAKE.0);
                    // Recover from poisoning like every other lock: a dead
                    // engine thread is worse than one more poll cycle.
                    let (mut pending, _) = WAKE
                        .1
                        .wait_timeout_while(pending, next_wake_delay(), |pending| !*pending)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    *pending = false;
                });
            }
        })
        .expect("spawn theme engine")
}

/// All explicit changes run on the engine thread. Window callbacks only
/// enqueue; native operations and snapshot capture never overlap.
fn run_request(request: Request) -> Completion {
    match request {
        Request::Switch(dark) => {
            let result = set_manual_override(dark);
            if result.is_ok() {
                crate::theme::repair::notify_theme_changed();
            }
            Completion::Switch(result)
        }
        Request::ApplyAppearance(changes) => {
            let _operation = crate::runtime::lock(&THEME_OPERATION);
            // Resolve the current side after earlier switches have completed.
            Completion::Appearance(appearance::apply(current_dark(), changes))
        }
        Request::Restore { defaults, id } => {
            let _operation = crate::runtime::lock(&THEME_OPERATION);
            Completion::Restore(
                id,
                if defaults {
                    appearance::restore_default()
                } else {
                    appearance::restore_previous()
                },
            )
        }
        Request::Repair => {
            let operation = crate::runtime::lock(&THEME_OPERATION);
            let _baseline = RepairBaseline::begin();
            let result = if crate::theme::repair::full_dwm_refresh_available() {
                crate::theme::repair::refresh_dwm_colorization().map_err(|e| e.to_string())
            } else {
                Ok(())
            };
            crate::display_recovery::manual_repair_completed();
            drop(operation);
            crate::theme::repair::notify_theme_changed();
            Completion::Repair(result)
        }
    }
}

/// Sets a manual dark/light override until the next scheduled transition.
fn set_manual_override(dark: bool) -> Result<(), String> {
    crate::display_recovery::changed();
    let operation = crate::runtime::lock(&THEME_OPERATION);
    let now = local_time();
    let expiry = next_transition(now.absolute_minutes, now.minutes, light_window());
    apply_windows_theme(dark)?;
    let _ = appearance::apply(dark, AppearanceChanges::ALL);
    *crate::runtime::lock(&MANUAL_OVERRIDE) = Some((dark, expiry));
    drop(operation);
    crate::request_theme_refresh();
    // The deadline uses absolute local-time minutes; render the local end
    // time the same way the snooze subtitle does.
    let end = ((now.minutes as i64 + (expiry - now.absolute_minutes)).rem_euclid(24 * 60)) as i32;
    crate::log_line(&format!(
        "theme manual override: {} (until {:02}:{:02})",
        if dark { "dark" } else { "light" },
        end / 60,
        end % 60
    ));
    Ok(())
}

/// True while automatic switching is snoozed; an expired deadline clears.
fn snooze_active() -> bool {
    let mut snooze = crate::runtime::lock(&SNOOZE);
    match *snooze {
        Some(deadline) if local_time().absolute_minutes >= deadline => {
            *snooze = None;
            false
        }
        Some(_) => true,
        None => false,
    }
}

/// Snooze deadline in absolute minutes for status text, without mutating.
pub fn snooze_deadline() -> Option<i64> {
    let deadline = (*crate::runtime::lock(&SNOOZE))?;
    if local_time().absolute_minutes < deadline {
        Some(deadline)
    } else {
        None
    }
}

/// Deadline as local HH:MM for the panel schedule subtitle.
pub fn snooze_deadline_text() -> Option<String> {
    let deadline = snooze_deadline()?;
    Some(deadline_text(deadline))
}

fn deadline_text(deadline: i64) -> String {
    let now = local_time();
    let minutes =
        ((now.minutes as i64 + (deadline - now.absolute_minutes)).rem_euclid(24 * 60)) as i32;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Arms (or re-arms) the snooze with a delay in minutes.
pub fn snooze(delta_minutes: i64) {
    *crate::runtime::lock(&SNOOZE) = Some(local_time().absolute_minutes + delta_minutes.max(1));
    crate::log_line(&format!("theme schedule snoozed for {delta_minutes} min"));
    wake();
}

/// Snoozes until the next light-theme boundary ("until morning"): the dark
/// switch due tonight is postponed, and morning resolves to light anyway.
pub fn snooze_until_morning() {
    let now = local_time();
    let light = light_window().map(|(start, _)| start).unwrap_or(7 * 60);
    let delta = if now.minutes < light {
        light - now.minutes
    } else {
        24 * 60 - now.minutes + light
    };
    snooze(delta as i64 + 1);
}

pub fn snooze_cancel() {
    if crate::runtime::lock(&SNOOZE).take().is_some() {
        crate::log_line("theme schedule snooze cancelled");
        wake();
    }
}

/// The three panel theme buttons: enable is the master toggle; switch/repair
/// act on demand.
pub fn toggle_enabled() {
    let mut enabled = false;
    if let Err(error) = crate::edit_config(|c| {
        c.theme_switch_enabled = !c.theme_switch_enabled;
        enabled = c.theme_switch_enabled;
    }) {
        crate::warn_dialog("", &error);
        return;
    }
    if !enabled {
        crate::automation::set_restore_taskbar_accent(false);
    }
    crate::log_line("theme switching toggled");
}

pub fn manual_switch() {
    enqueue_manual_switch(&REQUESTS, current_dark);
    wake();
}

fn enqueue_manual_switch(requests: &Mutex<ThemeRequests>, read_current: impl FnOnce() -> bool) {
    // Keep completion from clearing target between reading the registry and
    // choosing the next request. This lock never covers a theme operation.
    let mut requests = crate::runtime::lock(requests);
    let current = read_current();
    // Only enqueue here: the scheduler/repair lock can cover a slow Windows
    // theme-file operation, and must never be acquired by a button callback.
    requests.toggle(current);
}

/// Whether a manual repair is queued or running.
pub fn repair_running() -> bool {
    REPAIR_RUNNING.load(Ordering::SeqCst)
}

pub fn repair() {
    if REPAIR_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    enqueue(Request::Repair);
}

pub fn restore_running() -> bool {
    RESTORE_RUNNING.load(Ordering::SeqCst)
}

pub fn restore_appearance(defaults: bool, id: u64) -> bool {
    if RESTORE_RUNNING.swap(true, Ordering::SeqCst) {
        return false;
    }
    enqueue(Request::Restore { defaults, id });
    true
}

/// Drain typed results; UI ownership and presentation stay with the dispatcher.
pub(crate) fn take_completions() -> VecDeque<Completion> {
    std::mem::take(&mut *crate::runtime::lock(&COMPLETIONS))
}

#[cfg(test)]
mod theme_engine_tests {
    #[test]
    fn snooze_deadline_reports_only_while_active() {
        // Regression: the branches were once inverted, so an armed snooze
        // reported None everywhere and the panel showed no feedback at all.
        let now = local_time();
        *crate::runtime::lock(&SNOOZE) = Some(now.absolute_minutes + 30);
        assert!(snooze_deadline().is_some());
        assert!(snooze_deadline_text().is_some());
        *crate::runtime::lock(&SNOOZE) = Some(now.absolute_minutes - 1);
        assert!(snooze_deadline().is_none());
        assert!(snooze_deadline_text().is_none());
        *crate::runtime::lock(&SNOOZE) = None;
        assert!(snooze_deadline().is_none());
    }

    #[test]
    fn completion_cannot_clear_the_target_after_a_click_reads_the_old_theme() {
        use std::sync::{Arc, Mutex, mpsc};
        let queue = Arc::new(Mutex::new(super::ThemeRequests {
            pending: VecDeque::new(),
            target: Some(true), // First request is being applied in the worker.
        }));
        let (read, has_read) = mpsc::channel();
        let (resume, resumed) = mpsc::channel();
        let click_queue = queue.clone();
        let click = std::thread::spawn(move || {
            super::enqueue_manual_switch(&click_queue, || {
                read.send(()).unwrap();
                resumed.recv().unwrap();
                false // Registry snapshot from just before the first write.
            });
        });
        has_read
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let completion_blocked =
            matches!(queue.try_lock(), Err(std::sync::TryLockError::WouldBlock));
        resume.send(()).unwrap();
        click.join().unwrap();
        let mut queue = crate::runtime::lock(&queue);
        queue.complete();
        assert!(
            completion_blocked,
            "completion could invalidate the click's baseline"
        );
        assert_eq!(
            queue.pending.front(),
            Some(&Request::Switch(false)),
            "second click must undo the first request"
        );
    }

    #[test]
    fn manual_requests_keep_latest_intent_while_a_switch_is_running() {
        let mut requests = super::ThemeRequests::default();
        requests.toggle(false);
        assert_eq!(requests.pending.pop_front(), Some(Request::Switch(true)));
        requests.toggle(false); // The first switch has not reached the registry yet.
        assert_eq!(requests.pending.front(), Some(&Request::Switch(false)));
        requests.complete();
        assert_eq!(requests.target, Some(false));
        assert_eq!(requests.pending.pop_front(), Some(Request::Switch(false)));
        requests.complete();
        requests.toggle(true); // A later external theme change becomes the baseline.
        assert_eq!(requests.pending.front(), Some(&Request::Switch(false)));
    }

    #[test]
    fn manual_click_does_not_wait_for_the_background_operation_lock() {
        let _test = crate::runtime::lock(&crate::CONFIG_TEST_LOCK);
        let previous = std::mem::take(&mut *crate::runtime::lock(&super::REQUESTS));
        let operation = crate::runtime::lock(&super::THEME_OPERATION);
        let (done, result) = std::sync::mpsc::channel();
        let click = std::thread::spawn(move || {
            super::manual_switch();
            done.send(()).unwrap();
        });
        let responsive = result
            .recv_timeout(std::time::Duration::from_secs(1))
            .is_ok();
        drop(operation);
        click.join().unwrap();
        *crate::runtime::lock(&super::REQUESTS) = previous;
        assert!(
            responsive,
            "button callback waited for the theme repair lock"
        );
    }

    #[test]
    fn preference_first_write_failure_does_not_restore_untouched_value() {
        use std::cell::RefCell;
        let values = RefCell::new([Some(1), Some(1)]);
        let mut writes = Vec::new();
        let result = super::apply_preferences(
            true,
            |name| Ok(values.borrow()[usize::from(name == super::APP_BREED)]),
            |name, value| {
                writes.push(name.to_owned());
                if writes.len() == 1 {
                    // An external change to the untouched preference must survive.
                    *values.borrow_mut() = [Some(0), Some(0)];
                    return Err("injected failure".into());
                }
                values.borrow_mut()[usize::from(name == super::APP_BREED)] = value;
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err(), "injected failure");
        assert_eq!(writes, [super::BREED, super::BREED]);
        assert_eq!(*values.borrow(), [Some(1), Some(0)]);
    }

    #[test]
    fn preference_transaction_restores_partial_writes_and_failed_verification() {
        use std::cell::RefCell;
        for fail_write in [true, false] {
            let values = RefCell::new([Some(1), None]);
            let calls = std::cell::Cell::new(0);
            let index = |name: &str| usize::from(name == super::APP_BREED);
            let result = super::apply_preferences(
                true,
                |name| Ok(values.borrow()[index(name)]),
                |name, value| {
                    calls.set(calls.get() + 1);
                    if calls.get() == 2 {
                        if fail_write {
                            return Err("injected failure".into());
                        }
                        return Ok(()); // Simulate Windows not retaining the write.
                    }
                    values.borrow_mut()[index(name)] = value;
                    Ok(())
                },
            );
            assert!(result.is_err());
            assert_eq!(*values.borrow(), [Some(1), None]);
        }
    }
    use super::*;
    #[test]
    fn equinox_at_equator_has_about_twelve_hours_of_daylight() {
        let (rise, set) = solar_times(0.0, 0.0, 80).unwrap();
        assert!((710..=740).contains(&(set - rise).rem_euclid(1440)));
    }
    #[test]
    fn invalid_coordinates_terminate_and_manual_hold_expires_across_midnight() {
        for (lat, lon) in [
            (f64::NAN, 0.0),
            (0.0, f64::INFINITY),
            (91.0, 0.0),
            (0.0, 181.0),
        ] {
            assert!(solar_times(lat, lon, 80).is_none());
        }
        assert_eq!(
            next_transition(10000, 23 * 60, Some((420, 1140))),
            10000 + 480
        );
        assert_eq!(next_transition(10000, 600, Some((420, 1140))), 10000 + 540);
        assert_eq!(next_transition(10000, 420, Some((420, 1140))), 10000 + 720);
    }
}
