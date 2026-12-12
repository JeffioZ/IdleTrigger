//! Named-pipe IPC server and CLI client: tray-state commands (`nosleep`,
//! `monitor`, `status`, `config:reload`) are forwarded to the running
//! instance; the direct system actions (`sleep`, `hibernate`, `shutdown`,
//! `restart`, `lock`, `logoff`, `screen off`), `autostart`, and `version`
//! run in-process.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

fn session_id() -> Option<u32> {
    let mut session = 0;
    unsafe {
        windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(
            std::process::id(),
            &mut session,
        )
    }
    .ok()?;
    Some(session)
}

fn pipe_name() -> Option<String> {
    let session = session_id()?;
    #[cfg(debug_assertions)]
    return Some(format!(r"\\.\pipe\CandyKit-Debug-{session}"));
    #[cfg(not(debug_assertions))]
    Some(format!(r"\\.\pipe\CandyKit-{session}"))
}

fn legacy_pipe_name() -> Option<String> {
    let session = session_id()?;
    #[cfg(debug_assertions)]
    return Some(format!(r"\\.\pipe\IdleTrigger-Debug-{session}"));
    #[cfg(not(debug_assertions))]
    Some(format!(r"\\.\pipe\IdleTrigger-{session}"))
}

struct Request {
    id: u64,
    text: String,
    deadline: Instant,
    reply: mpsc::SyncSender<String>,
}
static REQUESTS: Mutex<Vec<Request>> = Mutex::new(Vec::new());
/// Identifies each queued request so a failed post removes only its own.
static REQUEST_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Window/configuration work belongs to the UI thread. A timed-out queued
/// request is discarded before it can mutate anything.
fn dispatch(request: String) -> String {
    // Context-menu verbs return the actual clipboard/launch result without
    // waiting for the UI queue.
    if request.starts_with("ctx:") {
        return crate::ctx::exec::handle_ipc(&request)
            .unwrap_or_else(|| "err: unknown ctx request".into());
    }
    let hidden = crate::hwnd(&crate::HIDDEN);
    if hidden.is_invalid() {
        // Posting to a null HWND lands in this thread's queue, where the
        // IPC server never pumps it; answer immediately instead of timing
        // out (mirrors automation::fire_event).
        return "err: UI is unavailable".into();
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    let id = REQUEST_SERIAL.fetch_add(1, Ordering::SeqCst);
    crate::runtime::lock(&REQUESTS).push(Request {
        id,
        text: request,
        deadline: Instant::now() + Duration::from_millis(1500),
        reply: sender,
    });
    let posted = unsafe {
        windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(hidden),
            crate::WM_IPC_REQUEST,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        )
    };
    if posted.is_err() {
        // Remove only THIS request: clearing the whole queue would discard
        // requests other threads posted successfully, whose callers would
        // then time out on an outcome that was never dispatched.
        crate::runtime::lock(&REQUESTS).retain(|r| r.id != id);
        return "err: UI is unavailable".into();
    }
    receiver
        .recv_timeout(Duration::from_millis(1800))
        .unwrap_or_else(|_| "err: command timed out; outcome unknown".into())
}

pub fn process_requests() {
    let requests = std::mem::take(&mut *crate::runtime::lock(&REQUESTS));
    for request in requests {
        let reply = if Instant::now() >= request.deadline {
            "err: request expired".into()
        } else {
            handle_request(&request.text)
        };
        let _ = request.reply.send(reply);
    }
}

pub fn spawn_server() {
    std::thread::Builder::new()
        .name("ipc-server".into())
        .spawn(|| {
            let Some(name) = pipe_name() else {
                crate::log_line("IPC session lookup failed");
                return;
            };
            let pipe = match Pipe::listen(&name) {
                Ok(pipe) => pipe,
                Err(error) => {
                    crate::log_line(&format!("IPC listener failed: {error}"));
                    return;
                }
            };
            while !crate::EXITING.load(Ordering::SeqCst) {
                crate::runtime::catch_and_log("ipc-server", || {
                    if pipe.connect().is_err() {
                        pipe.disconnect();
                        return;
                    }
                    if let Ok(request) = pipe.read() {
                        let response = dispatch(request);
                        if pipe.write(&response).is_ok() {
                            pipe.finish();
                        }
                    }
                    pipe.disconnect();
                });
            }
        })
        .expect("spawn ipc server");
}
fn handle_request(request: &str) -> String {
    let request = request.trim();
    match request {
        "open" => {
            crate::show_panel();
            "ok open".into()
        }
        "nosleep:on"
        | "nosleep:off"
        | "nosleep:toggle"
        | "nosleep:on:screen"
        | "nosleep:toggle:screen" => {
            let mut target = false;
            if let Err(err) = crate::edit_config(|c| {
                target = match request {
                    "nosleep:on" | "nosleep:on:screen" => true,
                    "nosleep:off" => false,
                    _ => !c.nosleep_enabled,
                };
                c.nosleep_enabled = target;
                if request == "nosleep:on" {
                    c.keep_screen_on = false;
                }
                // Only an enabled request carries the screen flag; turning
                // Stay Awake off must not leave keep_screen_on latched.
                if request.ends_with(":screen") && target {
                    c.keep_screen_on = true;
                }
                if target {
                    c.idle_enabled = false;
                }
            }) {
                return format!("err: {err}");
            }
            // "Off" always means off: the manual switch winning also drops
            // the timed overlay (a no-op when none is armed).
            crate::sync_timed_with_manual();
            refresh_ui();
            format!("ok nosleep={target}")
        }
        request if request.starts_with("nosleep:on:timed:") => {
            // Forms: nosleep:on:timed:<secs>[:screen]. Purely a runtime
            // overlay; neither the saved switch nor idle monitoring moves.
            let rest = &request["nosleep:on:timed:".len()..];
            let (seconds, screen) = match rest.strip_suffix(":screen") {
                Some(seconds) => (seconds, true),
                None => (rest, false),
            };
            match seconds.parse::<u64>() {
                Ok(seconds) if (1..=crate::NOSLEEP_TIMED_MAX_SECS).contains(&seconds) => {
                    crate::set_timed_nosleep(seconds, screen);
                    format!("ok nosleep=on timed={seconds}")
                }
                _ => "err: invalid duration".into(),
            }
        }
        "monitor:on" | "monitor:off" | "monitor:toggle" => {
            let mut target = false;
            if let Err(err) = crate::edit_config(|c| {
                target = match request {
                    "monitor:on" => true,
                    "monitor:off" => false,
                    _ => !c.idle_enabled,
                };
                c.idle_enabled = target;
                if target {
                    c.nosleep_enabled = false;
                }
            }) {
                return format!("err: {err}");
            }
            // The monitor never touches the timed overlay directly:
            // monitor:on only turns the saved Stay Awake switch off (mutual
            // exclusion), and that switch transition drops the overlay
            // inside commit_config; monitor:off/toggle-off leave it alone.
            refresh_ui();
            format!("ok monitor={target}")
        }
        "status" | "nosleep:status" | "monitor:status" => {
            let (nosleep, idle, automation) =
                crate::cfg_map(|c| (c.nosleep_enabled, c.idle_enabled, c.automation_enabled));
            let seconds = crate::IDLE_MS.load(Ordering::SeqCst) / 1000;
            let awake_running = crate::NOSLEEP_EXECUTION_ON.load(Ordering::SeqCst);
            let monitor_running = crate::idle_settings().enabled;
            let timed_seconds =
                crate::timed_nosleep_state().map_or(0, |(remaining, _)| remaining.as_secs());
            format!(
                "tray=running nosleep={nosleep} monitor={idle} automation={automation} idle_seconds={seconds} nosleep_running={awake_running} monitor_running={monitor_running} nosleep_timed_seconds={timed_seconds}"
            )
        }
        "reload" | "config:reload" => match crate::hot_reload_config() {
            Ok(()) => "ok reload".into(),
            Err(error) => format!("err: {error}"),
        },
        "ping" => "pong".into(),
        _ => format!("err: unknown request: {request}"),
    }
}

fn refresh_ui() {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(crate::hwnd(&crate::HIDDEN)),
            crate::WM_REFRESH_UI,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        );
    }
}

/// Sends one request to the running instance and prints the reply. Returns
/// None when the pipe is unavailable (tray not running). Tries the primary
/// CandyKit pipe first and falls back to the legacy IdleTrigger pipe so a new
/// CLI/helper can still talk to an already-running v2.8 instance.
pub fn send(request: &str) -> Option<String> {
    let primary = pipe_name()?;
    let legacy = legacy_pipe_name();
    for _ in 0..20 {
        let mut not_found = false;
        for name in std::iter::once(primary.as_str()).chain(legacy.as_deref()) {
            match Pipe::open(name) {
                Ok(pipe) => {
                    // Once connected, any transmission failure is ambiguous. Never
                    // replay a command whose side effects might already have run.
                    return Some(match pipe.write(request).and_then(|_| pipe.read()) {
                        Ok(reply) if !reply.is_empty() => reply,
                        _ => "err: IPC response unavailable; command outcome unknown".into(),
                    });
                }
                Err(error)
                    if error.code()
                        == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult() =>
                {
                    not_found = true;
                }
                Err(_) => {
                    not_found = false;
                }
            }
        }
        if not_found && crate::single_instance::running() == Ok(false) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}
// ---- CLI entry ------------------------------------------------------------

/// Runs the CLI in the current process. Returns the process exit code.
pub fn run_cli(args: &[String]) -> i32 {
    let Some(command) = args.first() else {
        console_println(&crate::t_pub("cli_usage"));
        return 0;
    };
    let rest = &args[1..];
    let arguments_valid = match command.as_str() {
        // nosleep validates its own flags below (allows --for plus --screen).
        "nosleep" => true,
        "monitor" | "autostart" => rest.len() <= 1,
        "screen" => rest.len() == 1 && rest[0] == "off",
        "logoff" => rest.is_empty(),
        _ => rest.is_empty(),
    };
    if !arguments_valid {
        console_error(&crate::t_pub("cli_usage"));
        return 1;
    }
    match command.as_str() {
        "sleep" => direct_action("sleep"),
        "hibernate" => direct_action("hibernate"),
        "shutdown" => direct_action("shutdown"),
        "restart" => direct_action("restart"),
        "lock" => direct_action("lock"),
        // arguments_valid already guaranteed rest == ["off"].
        "screen" => direct_action("screen_off"),
        "logoff" => direct_action("logoff"),
        "nosleep" => {
            let mode = rest.first().map(String::as_str).unwrap_or("status");
            let mut screen = false;
            let mut timed: Option<u64> = None;
            let mut valid = matches!(mode, "on" | "off" | "toggle" | "status");
            // Skip the mode token itself; an empty rest iterates nothing.
            let mut flags = rest.iter().skip(1);
            while valid && let Some(flag) = flags.next() {
                match flag.as_str() {
                    "--screen" | "-s" => screen = true,
                    "--for" => match flags.next().and_then(|d| parse_duration_secs(d)) {
                        Some(seconds) => timed = Some(seconds),
                        None => valid = false,
                    },
                    _ => valid = false,
                }
            }
            // --for arms a timed overlay, so it pairs with "on" only.
            if timed.is_some() && mode != "on" {
                valid = false;
            }
            if !valid {
                console_println(&crate::t_pub("cli_usage_nosleep"));
                return 1;
            }
            match mode {
                "on" | "off" | "toggle" => {
                    // Go --screen/-s: also keep the display on.
                    if let Some(seconds) = timed {
                        return pipe_or_error(&format!(
                            "nosleep:on:timed:{seconds}{}",
                            if screen { ":screen" } else { "" }
                        ));
                    }
                    pipe_or_error(&format!(
                        "nosleep:{mode}{}",
                        if screen && mode != "off" {
                            ":screen"
                        } else {
                            ""
                        }
                    ))
                }
                "status" => pipe_or_error("status"),
                _ => unreachable!(),
            }
        }
        "monitor" => {
            let mode = rest.first().map(String::as_str).unwrap_or("status");
            match mode {
                "on" | "off" | "toggle" => pipe_or_error(&format!("monitor:{mode}")),
                "status" => pipe_or_error("status"),
                _ => {
                    console_println(&crate::t_pub("cli_usage_monitor"));
                    1
                }
            }
        }
        "autostart" => {
            let mode = rest.first().map(String::as_str).unwrap_or("status");
            match mode {
                "enable" => {
                    let exe = std::env::current_exe()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    if crate::system::autostart_enable(&exe) {
                        console_println(&crate::t_pub("msg_autostart_enabled"));
                        0
                    } else {
                        console_println(&crate::t_pub("cli_autostart_enable_failed"));
                        1
                    }
                }
                "disable" => {
                    if crate::system::autostart_disable() {
                        console_println(&crate::t_pub("msg_autostart_disabled"));
                        0
                    } else {
                        console_println(&crate::t_pub("cli_autostart_disable_failed"));
                        1
                    }
                }
                "status" => {
                    let state = if crate::system::autostart_is_enabled() {
                        crate::t_pub("cli_autostart_enabled")
                    } else {
                        crate::t_pub("cli_autostart_disabled")
                    };
                    console_println(&state);
                    0
                }
                _ => {
                    console_println(&crate::t_pub("cli_usage_autostart"));
                    1
                }
            }
        }
        "config:reload" => pipe_or_error("config:reload"),
        "status" => pipe_or_error("status"),
        "version" | "--version" | "-V" => {
            console_println(crate::APP_VERSION);
            0
        }
        "--help" | "-h" | "help" => {
            console_println(&crate::t_pub("cli_usage"));
            0
        }
        _ => {
            console_println(&crate::t_pub("cli_unknown"));
            console_println(&crate::t_pub("cli_usage"));
            1
        }
    }
}

/// `--for 90` means minutes; `90m`/`2h`/`30s` carry a unit. Clamps to the
/// timed-overlay range and returns seconds.
fn parse_duration_secs(text: &str) -> Option<u64> {
    let (value, multiplier) = match text.chars().last()? {
        's' => (&text[..text.len() - 1], 1),
        'm' => (&text[..text.len() - 1], 60),
        'h' => (&text[..text.len() - 1], 3600),
        _ => (text, 60),
    };
    let seconds = value.parse::<u64>().ok()?.checked_mul(multiplier)?;
    (1..=crate::NOSLEEP_TIMED_MAX_SECS)
        .contains(&seconds)
        .then_some(seconds)
}

/// Direct actions print a progress line first (Go msg_* keys) and verify
/// sleep/hibernate capability before attempting (Go powerstate check).
fn direct_action(action: &str) -> i32 {
    // Capability pre-check for suspend paths (Go cli_error_*_unavailable).
    if matches!(action, "sleep" | "hibernate") {
        let available = suspend_available(action == "hibernate");
        if !available {
            let key = if action == "hibernate" {
                "cli_error_hibernate_unavailable"
            } else {
                "cli_error_sleep_unavailable"
            };
            console_error(&crate::t_pub(key));
            return 1;
        }
    }
    let progress_key = match action {
        "sleep" => Some("msg_sleeping"),
        "hibernate" => Some("msg_hibernating"),
        "shutdown" => Some("msg_shutting_down"),
        "restart" => Some("msg_restarting"),
        "lock" => Some("msg_locking"),
        "screen_off" => Some("msg_screen_off"),
        "logoff" => Some("msg_logging_off"),
        _ => None,
    };
    if let Some(key) = progress_key {
        console_println(&crate::t_pub(key));
    }
    match crate::try_system_action(action) {
        Ok(()) => 0,
        Err(error) => {
            console_error(&error);
            1
        }
    }
}

/// Checks the power capabilities for sleep/hibernate (Go powerstate).
pub fn suspend_available(hibernate: bool) -> bool {
    use windows::Win32::System::Power::GetPwrCapabilities;
    unsafe {
        let mut caps = windows::Win32::System::Power::SYSTEM_POWER_CAPABILITIES::default();
        GetPwrCapabilities(&mut caps) != 0
            && if hibernate {
                caps.SystemS4 != 0 && caps.HiberFilePresent != 0
            } else {
                caps.SystemS1 != 0 || caps.SystemS2 != 0 || caps.SystemS3 != 0 || caps.AoAc != 0
            }
    }
}

fn pipe_or_error(request: &str) -> i32 {
    match send(request) {
        Some(reply) => {
            // Go protocol: "err:"-prefixed replies go to stderr with exit 1.
            if let Some(detail) = reply.strip_prefix("err:") {
                console_error(&crate::t_args("cli_error_detail", &[detail.trim()]));
                1
            } else {
                console_println(&reply);
                0
            }
        }
        None => {
            console_error(&crate::t_pub("cli_error_tray_not_running"));
            1
        }
    }
}

/// Attaches to the parent console (windowsgui subsystem) and prints there.
pub fn attach_console() {
    unsafe {
        let kernel32 = windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::w!(
            "kernel32.dll"
        ))
        .unwrap_or_default();
        let attach = windows::Win32::System::LibraryLoader::GetProcAddress(
            kernel32,
            windows::core::s!("AttachConsole"),
        );
        let Some(attach) = attach else {
            return;
        };
        let attach: unsafe extern "system" fn(u32) -> i32 = std::mem::transmute(attach);
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        attach(ATTACH_PARENT_PROCESS);
    }
}

fn console_println(text: &str) {
    write_console(get_stdout(), text);
}

/// Errors go to stderr (Go cli_error_detail path).
fn console_error(text: &str) {
    write_console(get_stderr(), text);
}

fn get_stdout() -> windows::Win32::Foundation::HANDLE {
    unsafe {
        windows::Win32::System::Console::GetStdHandle(
            windows::Win32::System::Console::STD_OUTPUT_HANDLE,
        )
        .unwrap_or_default()
    }
}

fn get_stderr() -> windows::Win32::Foundation::HANDLE {
    unsafe {
        windows::Win32::System::Console::GetStdHandle(
            windows::Win32::System::Console::STD_ERROR_HANDLE,
        )
        .unwrap_or_default()
    }
}

fn write_console(handle: windows::Win32::Foundation::HANDLE, text: &str) {
    if handle.is_invalid() {
        return;
    }
    unsafe {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(b'\n' as u16);
        // WriteConsoleW only works on real consoles; redirected pipes and
        // files need raw UTF-8 WriteFile bytes instead.
        if windows::Win32::System::Console::WriteConsoleW(handle, &wide, None, None).is_err() {
            let mut bytes = text.as_bytes().to_vec();
            bytes.push(b'\n');
            let mut written = 0u32;
            let _ = windows::Win32::Storage::FileSystem::WriteFile(
                handle,
                Some(&bytes),
                Some(&mut written),
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn for_durations_accept_bare_minutes_and_units() {
        assert_eq!(parse_duration_secs("90"), Some(90 * 60));
        assert_eq!(parse_duration_secs("90m"), Some(90 * 60));
        assert_eq!(parse_duration_secs("2h"), Some(2 * 3600));
        assert_eq!(parse_duration_secs("30s"), Some(30));
        assert_eq!(
            parse_duration_secs("24h"),
            Some(crate::NOSLEEP_TIMED_MAX_SECS)
        );
    }

    #[test]
    fn for_durations_reject_out_of_range_and_garbage() {
        assert_eq!(parse_duration_secs("0"), None);
        assert_eq!(parse_duration_secs("25h"), None);
        assert_eq!(parse_duration_secs("999999h"), None);
        assert_eq!(parse_duration_secs("m"), None);
        assert_eq!(parse_duration_secs("x"), None);
        assert_eq!(parse_duration_secs(""), None);
    }
}

// ===== Bounded local-only pipe I/O (pipe) =================================
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_GROUPS, TOKEN_QUERY,
    TokenLogonSid,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_MODE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, WaitForSingleObject,
};
use windows::core::{Error, PCWSTR, PWSTR, Result};

pub const TIMEOUT_MS: u32 = 2000;
const BUFFER_SIZE: usize = 4096;
pub struct Pipe(HANDLE);
impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
struct Allocation(HLOCAL);
impl Drop for Allocation {
    fn drop(&mut self) {
        unsafe {
            LocalFree(Some(self.0));
        }
    }
}

use crate::wide;

fn security() -> Result<Allocation> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let token = Pipe(token);
        let mut size = 0;
        let _ = GetTokenInformation(token.0, TokenLogonSid, None, 0, &mut size);
        if !(std::mem::size_of::<TOKEN_GROUPS>() as u32..=65536).contains(&size) {
            return Err(Error::from_thread());
        }
        let mut buffer = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        GetTokenInformation(
            token.0,
            TokenLogonSid,
            Some(buffer.as_mut_ptr().cast()),
            size,
            &mut size,
        )?;
        let groups = &*buffer.as_ptr().cast::<TOKEN_GROUPS>();
        if groups.GroupCount == 0 {
            return Err(Error::from_thread());
        }
        let mut sid = PWSTR::null();
        ConvertSidToStringSidW(groups.Groups[0].Sid, &mut sid)?;
        let _sid_memory = Allocation(HLOCAL(sid.0.cast()));
        let sddl = wide(&format!(
            "D:(A;;GA;;;{})(A;;GA;;;SY)(A;;GA;;;BA)",
            sid.to_string()?
        ));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            1,
            &mut descriptor,
            None,
        )?;
        Ok(Allocation(HLOCAL(descriptor.0)))
    }
}

impl Pipe {
    pub fn listen(name: &str) -> Result<Self> {
        let descriptor = security()?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0.0,
            bInheritHandle: false.into(),
        };
        let name = wide(name);
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                BUFFER_SIZE as u32,
                BUFFER_SIZE as u32,
                TIMEOUT_MS,
                Some(&attributes),
            )
        };
        if handle.is_invalid() {
            Err(Error::from_thread())
        } else {
            Ok(Self(handle))
        }
    }

    pub fn open(name: &str) -> Result<Self> {
        let name = wide(name);
        unsafe {
            let handle = CreateFileW(
                PCWSTR(name.as_ptr()),
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )?;
            let pipe = Self(handle);
            let mode = PIPE_READMODE_MESSAGE;
            let _ = windows::Win32::System::Pipes::SetNamedPipeHandleState(
                pipe.0,
                Some(&mode),
                None,
                None,
            );
            Ok(pipe)
        }
    }

    fn io(
        &self,
        timeout: u32,
        start: impl FnOnce(*mut OVERLAPPED, &mut u32) -> Result<()>,
    ) -> Result<u32> {
        let event = Pipe(unsafe { CreateEventW(None, true, false, None)? });
        let mut operation = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        let mut transferred = 0;
        match start(&mut operation, &mut transferred) {
            Ok(()) => return Ok(transferred),
            Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => return Ok(0),
            Err(error) if error.code() == ERROR_IO_PENDING.to_hresult() => {}
            Err(error) => return Err(error),
        }
        unsafe {
            if WaitForSingleObject(event.0, timeout) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(self.0, Some(&operation));
                let _ = GetOverlappedResult(self.0, &operation, &mut transferred, true);
                return Err(Error::from_hresult(
                    windows::Win32::Foundation::ERROR_TIMEOUT.to_hresult(),
                ));
            }
            GetOverlappedResult(self.0, &operation, &mut transferred, false)?;
        }
        Ok(transferred)
    }

    pub fn connect(&self) -> Result<()> {
        self.io(TIMEOUT_MS, |operation, _| unsafe {
            ConnectNamedPipe(self.0, Some(operation))
        })
        .map(|_| ())
    }
    pub fn read(&self) -> Result<String> {
        let mut buffer = [0u8; BUFFER_SIZE];
        let count = self.io(TIMEOUT_MS, |operation, transferred| unsafe {
            ReadFile(
                self.0,
                Some(&mut buffer),
                Some(transferred),
                Some(operation),
            )
        })?;
        String::from_utf8(buffer[..count as usize].to_vec())
            .map(|s| s.trim().to_owned())
            .map_err(|_| {
                Error::from_hresult(windows::Win32::Foundation::ERROR_INVALID_DATA.to_hresult())
            })
    }
    pub fn write(&self, text: &str) -> Result<()> {
        let bytes = format!("{text}\r\n");
        if bytes.len() > BUFFER_SIZE {
            return Err(Error::from_hresult(
                windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW.to_hresult(),
            ));
        }
        let count = self.io(TIMEOUT_MS, |operation, transferred| unsafe {
            WriteFile(
                self.0,
                Some(bytes.as_bytes()),
                Some(transferred),
                Some(operation),
            )
        })?;
        if count as usize == bytes.len() {
            Ok(())
        } else {
            Err(Error::from_hresult(
                windows::Win32::Foundation::ERROR_WRITE_FAULT.to_hresult(),
            ))
        }
    }
    pub fn finish(&self) {
        // Wait for the peer to consume the reply and close. Disconnecting
        // immediately after WriteFile can discard a buffered response.
        let _ = self.read();
        self.disconnect();
    }
    pub fn disconnect(&self) {
        let _ = unsafe { DisconnectNamedPipe(self.0) };
    }
}

#[cfg(test)]
mod pipe_tests {
    use super::*;
    #[test]
    fn preconnected_client_delayed_reply_read_and_cancelled_io() {
        let name = format!(
            r"\\.\pipe\IdleTrigger-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let server_name = name.clone();
        let (ready, wait_ready) = std::sync::mpsc::channel();
        let (connected, wait_connected) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let pipe = Pipe::listen(&server_name).unwrap();
            assert!(Pipe::listen(&server_name).is_err());
            ready.send(()).unwrap();
            wait_connected.recv().unwrap();
            pipe.connect().unwrap(); // ERROR_PIPE_CONNECTED is a success.
            let mut byte = [0u8; 1];
            let start = std::time::Instant::now();
            assert!(
                pipe.io(50, |operation, transferred| unsafe {
                    ReadFile(pipe.0, Some(&mut byte), Some(transferred), Some(operation))
                })
                .is_err()
            );
            assert!(start.elapsed() < std::time::Duration::from_secs(1));
            ready.send(()).unwrap();
            // The cancelled operation cannot consume the next request.
            assert_eq!(pipe.read().unwrap(), "toggle");
            pipe.write("ok once").unwrap();
            pipe.finish();
            // Reuse the original server handle, retaining first-instance ownership.
            ready.send(()).unwrap();
            pipe.connect().unwrap();
            assert_eq!(pipe.read().unwrap(), "second");
            pipe.write("ok twice").unwrap();
            pipe.finish();
        });
        wait_ready.recv().unwrap();
        let client = Pipe::open(&name).unwrap();
        connected.send(()).unwrap();
        wait_ready.recv().unwrap();
        client.write("toggle").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(client.read().unwrap(), "ok once");
        drop(client);
        wait_ready.recv().unwrap();
        let client = Pipe::open(&name).unwrap();
        client.write("second").unwrap();
        assert_eq!(client.read().unwrap(), "ok twice");
        drop(client);
        server.join().unwrap();
    }
}
