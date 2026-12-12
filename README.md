<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/images/logo-light.svg">
    <img alt="CandyKit logo" src="docs/images/logo-light.svg" width="80" height="80">
  </picture>
  <br>
  CandyKit
</h1>

<p><strong>Native Windows desktop utility &amp; power automation in one standalone EXE.</strong></p>

<p>Prevent automatic sleep while you work, run power actions after real input inactivity,<br>schedule Windows day/night themes, automate tasks by process or battery, and enhance Explorer's context menu.</p>

<p>
  <a href="https://github.com/JeffioZ/CandyKit/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/JeffioZ/CandyKit?display_name=tag&amp;sort=semver&amp;style=flat&amp;color=2558D4"></a>
  <a href="https://github.com/JeffioZ/CandyKit/actions/workflows/ci.yml"><img alt="Lint status" src="https://img.shields.io/github/actions/workflow/status/JeffioZ/CandyKit/ci.yml?branch=master&amp;style=flat&amp;logo=github&amp;label=Lint"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/github/license/JeffioZ/CandyKit?style=flat&amp;color=7C3AED"></a>
  <a href="https://github.com/JeffioZ/CandyKit/releases"><img alt="Total downloads" src="https://img.shields.io/github/downloads/JeffioZ/CandyKit/total?style=flat&amp;label=downloads&amp;color=0F9D7A"></a>
</p>

<p>
  <a href="https://github.com/JeffioZ/CandyKit/releases/latest/download/CandyKit-x64.exe"><img alt="Download x64 for 64-bit Windows" src="https://img.shields.io/badge/Download-x64-2558D4?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
  <a href="https://github.com/JeffioZ/CandyKit/releases/latest/download/CandyKit-x86.exe"><img alt="Download x86 for 32-bit Windows" src="https://img.shields.io/badge/Download-x86-64748B?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
</p>

<p><a href="README.zh-CN.md">简体中文</a></p>

</div>

> **Renamed from IdleTrigger in v3.0:** Upgrading from IdleTrigger v2.8.0 is seamless—your data folder (`%LOCALAPPDATA%\IdleTrigger` → `%LOCALAPPDATA%\CandyKit`), startup registration, and Explorer context-menu entries migrate automatically on first launch.

## ✨ At a Glance

| Capability | Built for |
| --- | --- |
| ⚡&nbsp;**Stay&nbsp;Awake** | Keep downloads, renders, backups, and remote sessions running; timed presets (30m / 1h / 2h) expire automatically. |
| ⏱️&nbsp;**Idle&nbsp;Monitoring** | Lock, sleep, hibernate, shut down, restart, or turn off the display after real keyboard and mouse inactivity. |
| 🌗&nbsp;**Day&nbsp;/&nbsp;Night&nbsp;Theme** | Switch Windows light/dark mode by schedule or sunrise/sunset with a 24-hour solar timeline, optional wallpaper/cursor linkage, snooze, fullscreen pause, and Windows 11 theme repair. |
| 🔁&nbsp;**Automatic&nbsp;Tasks** | Automate power states or system actions by process, schedule, lock/unlock, resume, or battery level using editable templates and an inline process picker. |
| 📂&nbsp;**Context&nbsp;Menu+** | Copy full Explorer multi-selections in six formats and run custom single, per-item, or batch rules ([context-menu guide](docs/user-guide.md#explorer-context-menu)). |
| ⌨️&nbsp;**Screen&nbsp;HUD** | Translucent desktop pill notices for Caps Lock, Num Lock, and Scroll Lock with a live preview stage and fullscreen hide. |
| 🔄&nbsp;**Self-Update** | Quiet background checks with on-demand checks from the tray or Settings; confirm once to download, verify with SHA-256, and restart. |

**Lightweight and self-contained:** CandyKit is a single standalone native Windows EXE built with Rust and [`cpui`](https://github.com/DEEIX-AI/cpui). It uses system fonts only and needs no installer, background service, WebView, simulated input, or extra runtime. All settings stay in a readable TOML file inside `%LOCALAPPDATA%\CandyKit`.

> **System requirements:** Windows 10 1607 / Windows Server 2016 or later (x64 or x86).

## 🚀 Get Started

1. Download **CandyKit-x64.exe** for 64-bit Windows, or **CandyKit-x86.exe** for 32-bit Windows.
2. Put the EXE in a writable folder you intend to keep (for in-place self-updates), then run it.
3. **Left-click** the tray icon to open the main window (resizable, optional always-on-top pin), or **right-click** for quick toggles.

## 📚 Documentation

| | Read this |
| --- | --- |
| 📖 | [User guide](docs/user-guide.md) — features, automatic tasks, context menu, HUD, and CLI |
| 📝 | [Configuration reference](CandyKit.example.toml) — every TOML field in English and Chinese |
| 🎨 | [Design specification](DESIGN.md) — CandyKit v3.0 Mineral Cobalt tokens, layout, and motion |
| 🛠️ | [Development guide](docs/development.md) — architecture, builds, verification, and diagnostics |
| 🔒 | [Privacy statement](docs/privacy.md) — the only two network features and what stays on your PC |
| 🗂️ | [Documentation index](docs/README.md) — full doc list, screenshots, and release checklist |

## 🤝 Credits

CandyKit is built with [cpui](https://github.com/DEEIX-AI/cpui), [windows-rs](https://crates.io/crates/windows), [toml_edit](https://crates.io/crates/toml_edit), [serde](https://crates.io/crates/serde), and [serde_json](https://crates.io/crates/serde_json) (full open-source license attributions are available in **Settings → Open-Source Licenses**). Stay Awake was inspired by [NoSleep](https://github.com/CHerSun/NoSleep). Windows 11 theme repair is an independent implementation informed by [Auto Dark Mode's DWM refresh strategy](https://github.com/AutoDarkMode/Windows-Auto-Night-Mode/blob/master/AutoDarkModeSvc/Handlers/DwmRefreshHandler.cs).

## 📄 License

[MIT](LICENSE)
