# Development / 开发

CandyKit uses Rust 1.95+ (the workspace `rust-version`), [`cpui 0.2.1`](https://github.com/DEEIX-AI/cpui) for the main window, tray right-click menu, and countdown warning popups, and native Win32 / GDI+ for system integration and the translucent layered lock-key HUD. MSVC runtime code is linked statically; runtime imports are Windows system DLLs only. Supported targets are x64 and x86 MSVC, with Windows 10 1607 / Server 2016 as the API baseline.

CandyKit 使用 Rust 1.95+（见 workspace `rust-version`），主窗口、托盘右键菜单与倒计时预警浮窗均基于 [`cpui 0.2.1`](https://github.com/DEEIX-AI/cpui) 构建，系统集成与半透明锁定键浮层采用原生 Win32 / GDI+。MSVC 运行库静态链接，运行时仅依赖 Windows 系统 DLL。支持 x64、x86 MSVC，API 基线为 Windows 10 1607 / Server 2016。

## Layout / 目录

| Path | Responsibility / 职责 |
| --- | --- |
| `apps/candykit/src/main.rs`, `tray.rs`, `messages.rs` | Hidden Win32 message host, tray icon, power state, 50ms UI-thread lock-key polling, and shared window messages / 隐藏消息宿主、托盘图标、电源状态、UI 线程 50ms 锁定键采样与共享窗口消息 |
| `apps/candykit/src/ui/` | CandyKit v3.0 × `cpui` interface: shell & modals (`mod.rs`), custom opaque rounded tray menu (`tray_menu.rs`), unified non-activating countdown warning cards (`countdown.rs`), Mineral Cobalt tokens (`tokens.rs`), UI state (`state.rs`), reusable helpers (`widgets.rs`), and 7 pages (`pages/`) / 主窗口壳与弹窗、自定义圆角托盘菜单、统一不抢焦点倒计时卡片、矿钴色阶 Token、界面状态、复用组件及 7 个业务页面 |
| `runtime.rs`, `paths.rs` | Config snapshots, serialized saves/validated reloads, logging, and `%LOCALAPPDATA%\CandyKit` migration (`IdleTrigger` → `CandyKit` & legacy EXE-adjacent) / 配置快照、串行保存与校验重载、日志及 AppData 迁移 |
| `automation/`, `idle_monitor.rs` | Rule runtime (`mod.rs`), rule pure helpers (`rules.rs`), process snapshot/picker backend (`processes.rs`), and idle clock / 自动任务运行态、规则纯函数、进程采集后端与空闲时钟 |
| `settings/` | Pure settings model (`model.rs`: idle action list, appearance change tracking) / 纯设置模型与外观变更计算 |
| `warning.rs`, `popups.rs`, `paint.rs`, `dpi.rs` | Idle/action countdown state machines (rendered by `ui/countdown.rs`), translucent SDF lock-key HUD (`UpdateLayeredWindow`), and GDI+ anti-aliased text rendering / 空闲与自动任务倒计时状态机（由 `ui/countdown.rs` 绘制）、半透明 SDF 锁定键浮层与 GDI+ 抗锯齿文字绘制 |
| `ctx/` | Current-user registry sync and STA local COM selection host (`menu.rs`), command expansion & execution (`exec.rs`), coordinator (`mod.rs`) / 当前用户注册表同步与 STA COM 选择宿主、命令展开执行 |
| `theme/`, `display_recovery.rs`, `iplocate.rs`, `gpu_activity.rs`, `display.rs` | Theme detection/scheduling/Win11 DWM repair (`mod.rs`, `engine.rs`, `repair.rs`, `com.rs`, `contrast.rs`, `refresh.rs`), display recovery, and platform detection / 主题检测调度修复、显示拓扑恢复与平台检测 |
| `appearance.rs`, `background_io.rs` | Wallpaper/pointer application and restore; bounded read-only preparation / 壁纸与指针应用、恢复及限时只读准备 |
| `net.rs`, `reg.rs` | Shared WinHTTP session/download transport and registry reads (optional 64-bit view) / 共享 WinHTTP 传输与注册表读取 |
| `system.rs`, `single_instance.rs`, `ipc.rs` | System actions, autostart migration (`IdleTrigger` → `CandyKit`), dual-lock single-instance guard, CLI and named-pipe IPC / 系统操作、开机自启迁移、双持单实例锁、CLI 与命名管道 |
| `selfupdate.rs` | Dual-channel GitHub-Releases self-update (`JeffioZ/CandyKit` primary + `JeffioZ/IdleTrigger` legacy fallback) / 双通道 GitHub Releases 自更新 |
| `devtools.rs` | Feature-gated developer diagnostics (`--features devtools`) / 特性门控开发者诊断开关 |
| `crates/core/` (`candykit-core`) | Config, rules, TOML document edits, and build-time packed bilingual locales (`locales/{en,zh-CN}.json`) / 配置、规则、TOML 编辑与构建期打包双语文案 |
| `build/` | Build/devtools scripts (`build.ps1`, `run-devtools.ps1`) and Windows manifest/icons (`windows/`, resource IDs 1/3/4/5) / 构建与诊断脚本及 Windows 清单与图标 |
| `.github/workflows/`, `.github/scripts/` | Lint/test CI, artifact verification, and draft releases / CI 检查、产物校验与发布草稿 |
| `DESIGN.md` | CandyKit v3.0 Mineral Cobalt design system and component guidelines / 矿钴设计规范与组件约定 |

Config writes are serialized and published only after successful saving. Workers post messages to the UI thread rather than mutating UI state directly. Runtime task state, window size/pin persistence, and occurrence bookkeeping stay in `state.json`, separate from user settings in `config.toml`. Lock-key polling (`GetKeyState`) runs strictly on the message-pumping hidden Win32 window thread (50ms timer).

配置写入串行执行，保存成功后才发布。后台线程通过消息通知 UI，不直接修改界面状态。任务运行态、窗口尺寸与置顶状态、触发记录独立保存在 `state.json`，与用户配置 `config.toml` 分离。锁定键采样（`GetKeyState`）严格保留在泵消息的隐藏 Win32 窗口线程（50ms 定时器）中执行。

Debug builds (`#[cfg(debug_assertions)]`) run in **coexistence mode**: they use separate `-Debug` single-instance mutex/event, named pipe, and wakeup message names, and skip autostart repair so developers can test a Debug EXE alongside an installed Release instance without conflicts.

Debug 构建（`#[cfg(debug_assertions)]`）默认启用**共存模式**：使用独立的 `-Debug` 单实例锁、命名管道与唤醒消息，并跳过开机自启修复，方便在不退出正式版托盘程序的前提下直接运行测试。

Explorer copying uses an STA local COM server inside the same EXE (`IExecuteCommand` / `IObjectWithSelection`); it receives the full selection and writes the clipboard once. Six fixed current-user CLSIDs serve the copy formats, with a seventh for custom rules; registration and cleanup follow the menu configuration, and `owned_keys()` cleans up both `CandyKit*` and pre-v3.0 `IdleTrigger*` registry keys.

资源管理器复制由同一 EXE 中的 STA 本地 COM 服务（`IExecuteCommand` / `IObjectWithSelection`）接收完整选择集，一次写入剪贴板。六个固定 CLSID 对应复制格式，第七个用于自定义规则，随菜单配置注册与清理，且 `owned_keys()` 会同时清理新 `CandyKit*` 与旧 `IdleTrigger*` 键。

## Build / 构建

Install Rust MSVC, Visual Studio C++ Build Tools, and Windows SDK. From the repository root / 安装对应工具后在仓库根目录执行：

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'
rustup toolchain install stable --profile minimal --component clippy,rustfmt --target x86_64-pc-windows-msvc,i686-pc-windows-msvc
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features --target x86_64-pc-windows-msvc -- -D warnings
cargo clippy --locked --workspace --all-targets --all-features --target i686-pc-windows-msvc -- -D warnings
cargo test --locked --workspace --all-features --target x86_64-pc-windows-msvc
cargo test --locked --workspace --all-features --target i686-pc-windows-msvc
pwsh -NoProfile -File build/build.ps1 -Architecture all
```

Use `pwsh -NoProfile -File build/build.ps1` for x64, `-Architecture x86` for x86, or `-Architecture all` for both. Run and deliver only `dist/CandyKit-x64.exe` and `dist/CandyKit-x86.exe`. Exit the executable in `dist` before replacing it.

日常执行 `pwsh -NoProfile -File build/build.ps1` 构建 x64；用 `-Architecture x86` 构建 x86，用 `-Architecture all` 构建双架构。统一交付 `dist/CandyKit-x64.exe`、`dist/CandyKit-x86.exe`，替换前先退出正在运行的程序。

`.cargo/config.toml` pins the default target to x64, the Cargo cache to `target/`, and enables static CRT linking. `CANDYKIT_VERSION` (or legacy `IDLETRIGGER_VERSION`) sets the displayed/resource version; local builds default to the workspace package version. Commit dependency changes with `Cargo.lock`.

`.cargo/config.toml` 固定默认 x64、缓存根目录 `target/` 和静态 CRT。`CANDYKIT_VERSION`（兼容旧 `IDLETRIGGER_VERSION`）设置显示及资源版本，本地默认包版本。依赖变更需同步提交 `Cargo.lock`。

CI uses stable Rust with `--locked`, runs Clippy and tests on both architectures with all features, verifies release artifacts with `.github/scripts/verify-windows-artifact.ps1` (PE architecture, GUI subsystem, version fields, manifest markers, reviewed Windows inbox DLL imports, and exclusion of diagnostic switches), and also checks MSRV (`1.95.0`) compilation.

CI 使用 stable Rust 与 `--locked`，双架构执行 Clippy 与全量测试，用 `.github/scripts/verify-windows-artifact.ps1` 校验正式产物（PE 架构、GUI 子系统、版本字段、manifest、已审阅的系统内置 DLL 导入表及诊断开关排除），并同时校验 MSRV（`1.95.0`）双架构编译。

## Diagnostics / 诊断

```powershell
cargo build --locked --release --features devtools --target x86_64-pc-windows-msvc
```

Only devtools builds recognize these switches, all requiring `CANDYKIT_DEVTOOLS=1` (legacy `IDLETRIGGER_DEVTOOLS=1` is also accepted). Run the diagnostic EXE directly from `target/x86_64-pc-windows-msvc/release/CandyKit.exe`, never copy it into `dist/`.

仅 devtools 构建识别以下开关，均要求 `CANDYKIT_DEVTOOLS=1`（兼容旧 `IDLETRIGGER_DEVTOOLS=1`）。直接运行 `target/x86_64-pc-windows-msvc/release/CandyKit.exe`，不要复制到 `dist/`。

| Variable | Purpose / 用途 |
| --- | --- |
| `CANDYKIT_DEVTOOLS_LOG=1` | Force logging / 强制写日志 |
| `CANDYKIT_DEVTOOLS_INPUT_TRACE=1` | Input-state changes / 输入变化跟踪 |
| `CANDYKIT_DEVTOOLS_THEME=dark\|light` | App-only theme override / 仅覆盖应用主题 |
| `CANDYKIT_DEVTOOLS_WARNING_PREVIEW=1` | Idle-warning preview / 空闲提醒预览 |
| `CANDYKIT_DEVTOOLS_ACTION_WARNING=1` | Automation action countdown preview / 自动任务动作倒计时预览 |
| `CANDYKIT_DEVTOOLS_IDLE_MONITOR_SECONDS=10..600` | Temporary test timeout / 临时测试时长 |
| `CANDYKIT_DEVTOOLS_UPDATE_PREVIEW=1` | Self-update UI preview (9.9.9, no network) / 自更新界面预览（不联网） |
| `CANDYKIT_DEVTOOLS_CONFIG_KV=key=val` | Runtime-only config override / 运行时临时配置覆盖（不落盘） |
| `CANDYKIT_DEVTOOLS_APPDATA=<dir>` | Override the data folder with AppData naming and rehearse migration (use a disposable directory) / 指定临时数据目录演练 AppData 迁移 |

For convenience, `pwsh -NoProfile -File build/run-devtools.ps1` launches the diagnostic EXE with switches such as `-Preview`, `-Log`, `-AppData`, and `-Extra`.

日常可通过 `pwsh -NoProfile -File build/run-devtools.ps1` 传入 `-Preview`、`-Log`、`-AppData`、`-Extra` 启动诊断 EXE。

Cover both languages and light/dark themes for UI changes; follow `cpui`-first native widget conventions documented in `DESIGN.md`. Config changes must update `crates/core/src/config.rs`, `CandyKit.example.toml`, tests, locales, and tooltips. Keep generated output, local config, and logs out of Git.

UI 修改需兼顾双语与深浅色，并遵循 `DESIGN.md` 中的 `cpui` 原生优先约定。配置变更需同步更新 `crates/core/src/config.rs`、`CandyKit.example.toml`、测试、双语文案及提示；生成物、本机配置与日志不提交到 Git。
