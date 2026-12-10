<div align="center">

<h1>IdleTrigger</h1>

<p><strong>Native Windows power automation in one standalone EXE.</strong></p>

<p>Prevent automatic sleep while you work, run power actions after real input inactivity,<br>and automate power states or Windows themes by schedule and process.</p>

<p>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/JeffioZ/IdleTrigger?display_name=tag&amp;sort=semver&amp;style=flat&amp;color=37BFF3"></a>
  <a href="https://github.com/JeffioZ/IdleTrigger/actions/workflows/ci.yml"><img alt="Lint status" src="https://img.shields.io/github/actions/workflow/status/JeffioZ/IdleTrigger/ci.yml?branch=master&amp;style=flat&amp;logo=github&amp;label=Lint"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/github/license/JeffioZ/IdleTrigger?style=flat&amp;color=7C3AED"></a>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases"><img alt="Total downloads" src="https://img.shields.io/github/downloads/JeffioZ/IdleTrigger/total?style=flat&amp;label=downloads&amp;color=0F9D7A"></a>
</p>

<p>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases/latest/download/IdleTrigger-x64.exe"><img alt="Download x64 for 64-bit Windows" src="https://img.shields.io/badge/Download-x64-0078D4?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases/latest/download/IdleTrigger-x86.exe"><img alt="Download x86 for 32-bit Windows" src="https://img.shields.io/badge/Download-x86-64748B?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
</p>

<p><a href="README.zh-CN.md">简体中文</a></p>

</div>

## 🪟 Native Control Panel

<p align="center"><sub>Left-click the tray icon for instant access.<br>
Adapts to Windows light/dark mode and display DPI, with full keyboard navigation.</sub></p>

<p align="center"><img src="docs/images/panel-en-light.png" alt="IdleTrigger control panel in English light mode" width="420"></p>

<details>
<summary>More themes and languages</summary>

| English dark | Simplified Chinese light | Simplified Chinese dark |
| --- | --- | --- |
| <img src="docs/images/panel-en-dark.png" alt="IdleTrigger control panel in English dark mode" width="260"> | <img src="docs/images/panel-zh-light.png" alt="IdleTrigger control panel in Simplified Chinese light mode" width="260"> | <img src="docs/images/panel-zh-dark.png" alt="IdleTrigger control panel in Simplified Chinese dark mode" width="260"> |

</details>

Left-click the tray icon for quick controls, then open **Settings** for all persistent preferences.

See the [screenshot gallery](docs/screenshots.md) for the panel and context-menu manager in both languages and themes.

## ✨ At a Glance

| | Capability | Built for |
| --- | --- | --- |
| ⚡ | **Stay Awake** | Keep downloads, renders, backups, and remote sessions running; timed presets expire automatically. |
| ⏱️ | **Idle Actions** | Lock, sleep, hibernate, shut down, restart, or turn off the display after real keyboard and mouse inactivity. |
| 🔁 | **Automatic Tasks** | Automate power actions by process, schedule, or battery level using editable templates right from the panel. |
| 📂 | **Explorer Context Menu** | Copy full multi-selections in six formats and run custom single, per-item, or batch rules ([context-menu guide](docs/user-guide.md#explorer-context-menu)). |
| 🌗 | **Day / Night** | Switch Windows themes by schedule or sunrise/sunset, with optional wallpaper/cursor linkage, snooze, and fullscreen pause. |
| 🔄 | **Self-Update** | Quiet background checks with on-demand checks from the tray or Settings; confirm once to download, verify with SHA-256, and restart. |

**Small by design:** IdleTrigger is a standalone native Win32 app for Windows 10 / Windows Server 2016 or later. It needs no installer, service, WebView, simulated input, or extra runtime. Settings stay in a readable TOML file in the per-user data folder.

> **System requirements:** Windows 10 1607 / Server 2016 or later (x64 or x86).
> 1607 is the practical floor because per-monitor DPI APIs require it; the theme title-bar
> tint uses the modern DWM attribute on 20H1+ and falls back to the legacy one on 1809–1909.

## 🚀 Get Started

1. Download **x64** for most PCs, or **x86** for 32-bit Windows.
2. Put the EXE in a writable folder you intend to keep (for in-place self-updates), then run it.
3. Left-click the IdleTrigger tray icon and choose your settings.

## 📚 Documentation

| | Read this |
| --- | --- |
| 📖 | [User guide](docs/user-guide.md) — features, automatic tasks, context menu, and CLI |
| 📝 | [Configuration reference](IdleTrigger.example.toml) — every TOML field in English and Chinese |
| 🛠️ | [Development guide](docs/development.md) — architecture, builds, verification, and diagnostics |
| 🔒 | [Privacy statement](docs/privacy.md) — the only two network features and what stays on your PC |
| 🗂️ | [Documentation index](docs/README.md) — full doc list, screenshots, and release checklist |

## 🤝 Credits

IdleTrigger uses the [windows-rs](https://crates.io/crates/windows), [toml_edit](https://crates.io/crates/toml_edit), and [serde](https://crates.io/crates/serde) crates; the tray icon and its native menu are implemented directly with `Shell_NotifyIconW` and `TrackPopupMenu`. The Go implementation's tray code was adapted from [getlantern/systray v1.2.2](https://github.com/getlantern/systray) (Apache-2.0 notice preserved in the git history). Stay Awake was inspired by [NoSleep](https://github.com/CHerSun/NoSleep). The Windows 11 theme-repair behavior is an independent implementation informed by [Auto Dark Mode's DWM refresh strategy](https://github.com/AutoDarkMode/Windows-Auto-Night-Mode/blob/master/AutoDarkModeSvc/Handlers/DwmRefreshHandler.cs).

## 📄 License

[MIT](LICENSE)
