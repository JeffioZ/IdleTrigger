//! Central registry of application-defined `WM_APP` window messages.
//!
//! Keeping every custom message ID in one place prevents accidental collisions
//! across windows and documents the target window for each message.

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
/// Deferred keyboard focus-tip dismissal (target: panel / form window).
pub(crate) const WM_FOCUSTIP_DISMISS: u32 = WM_APP + 0x0A;
/// Open automation template editor after choice popup closes (target: automation manager).
pub(crate) const WM_MGR_TEMPLATE_OPEN: u32 = WM_APP + 0x0B;
/// Apply context-menu preset after choice popup closes (target: ctx manager).
pub(crate) const WM_CTX_PRESET: u32 = WM_APP + 0x0C;
/// Background process description enrichment ready (target: process picker).
pub(crate) const WM_APP_PICKER_DESC: u32 = WM_APP + 0x0D;
/// Open new-task flow from panel quick menu (target: hidden window).
pub(crate) const WM_PANEL_NEW_TASK: u32 = WM_APP + 0x46;
/// System text-scale factor changed (target: all DPI-tracked windows).
pub(crate) const WM_DPI_TEXT_CHANGED: u32 = WM_APP + 0x51;
/// Synchronous post-rescale notification before repaint (target: DPI-tracked window).
pub(crate) const WM_DPI_RESCALED: u32 = WM_APP + 0x52;
