//! Central registry of application-defined `WM_APP` window messages.

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

/// Tray icon notification callback (target: hidden window).
pub(crate) const WM_TRAY_CALLBACK: u32 = WM_APP + 0x01;
/// Idle warning countdown start (target: hidden window).
pub(crate) const WM_IDLE_WARN: u32 = WM_APP + 0x02;
/// Idle warning countdown cancel (target: hidden window).
pub(crate) const WM_IDLE_CANCEL: u32 = WM_APP + 0x03;
/// Coalesced UI status refresh (target: hidden window).
pub(crate) const WM_REFRESH_UI: u32 = WM_APP + 0x04;
/// Automation action countdown trigger (target: hidden window).
pub(crate) const WM_ACTION_SHOW: u32 = WM_APP + 0x05;
/// Lock-key OSD notification (target: hidden window).
pub(crate) const WM_LOCK_NOTIFY: u32 = WM_APP + 0x06;
/// External config file change detected (target: hidden window).
pub(crate) const WM_EXTERNAL_RELOAD: u32 = WM_APP + 0x07;
/// Queued IPC command from named pipe server (target: hidden window).
pub(crate) const WM_IPC_REQUEST: u32 = WM_APP + 0x08;
/// Coalesced theme palette refresh (target: hidden window).
pub(crate) const WM_REFRESH_THEME: u32 = WM_APP + 0x09;
