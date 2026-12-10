# Development / 开发

IdleTrigger uses Rust 1.95+ (the workspace `rust-version`), native Win32 controls, and GDI+ drawing. MSVC runtime code is linked statically; runtime imports are Windows system DLLs. Supported targets are x64 and x86 MSVC, with Windows 10 1607 / Server 2016 as the API baseline.

IdleTrigger 使用 Rust 1.95+（见 workspace `rust-version`）、原生 Win32 控件和 GDI+ 绘制。MSVC 运行库静态链接，运行时依赖 Windows 系统 DLL。支持 x64、x86 MSVC，API 基线为 Windows 10 1607 / Server 2016。

## Layout / 目录

| Path | Responsibility / 职责 |
| --- | --- |
| `apps/idletrigger/src/main.rs`, `tray.rs`, `messages.rs` | Event loop, panel, tray, power state, and shared window messages / 事件循环、面板、托盘、电源状态与共享窗口消息 |
| `runtime.rs`, `paths.rs` | Config snapshots, serialized saves/validated reloads, logging, and AppData path migration / 配置快照、串行保存与校验重载、日志及 AppData 路径迁移 |
| `automation/`, `idle_monitor.rs` | Rule runtime (`mod.rs`), task manager/editor (`ui.rs`), process picker (`picker.rs`), rule logic (`rules.rs`), and idle clock / 自动任务运行态、管理与编辑、进程选择器、规则逻辑与空闲时钟 |
| `kit/` | Window shell, control creation, declarative page specs, flow layout, fonts, and live-window registry / 窗口壳、控件创建、声明式页面、流式布局、字体与活窗口注册表 |
| `settings/` | Settings window (`ui.rs`), page specifications (`pages.rs`), and independent draft/validation/merge model (`model.rs`) / 设置窗口、页面规格与独立的草稿、校验、合并模型 |
| `panel_ui.rs`, `panel_controls.rs`, `warning.rs`, `popups.rs` | Panel layout/painting, panel control specs, idle warnings, action countdowns, and lock-key notices / 面板布局绘制、控件规格、空闲预警、动作倒计时与锁定键提示 |
| `ctx/` | Context-menu manager (`ui.rs`), current-user registration and Shell selection host (`menu.rs`), command expansion (`exec.rs`) / 右键管理窗口、当前用户注册与 Shell 选择宿主、命令展开 |
| `paint.rs`, `nativeform.rs`, `choice.rs`, `list_style.rs`, `dpi.rs`, `viewport.rs`, `accessibility.rs`, `tooltips.rs` | Shared native controls and accessibility / 共享原生控件及辅助功能 |
| `theme/`, `display_recovery.rs`, `iplocate.rs`, `gpu_activity.rs`, `display.rs` | Themes (`mod.rs`, `engine.rs`, `repair.rs`, `com.rs`, `contrast.rs`, `refresh.rs`), display recovery, and platform detection / 主题、显示拓扑恢复及平台检测 |
| `appearance.rs`, `background_io.rs` | Wallpaper/pointer application and restore; bounded read-only preparation / 壁纸与指针应用、恢复，以及有等待上限的只读准备工作 |
| `net.rs`, `reg.rs` | Shared WinHTTP session/download transport and registry reads (optional 64-bit view) / 共享 WinHTTP 会话与下载传输、注册表读取（可选 64 位视图） |
| `system.rs`, `single_instance.rs`, `ipc.rs` | System actions, instance ownership, CLI and named-pipe IPC / 系统操作、单实例、CLI 与命名管道通信 |
| `selfupdate.rs` | GitHub-Releases self-update (check, verify, replace, restart) / 基于 GitHub Releases 的自更新（检查、校验、替换与重启） |
| `devtools.rs`, `capture.rs`, `render_tests/` | Feature-gated diagnostics/captures and UI regression tests / 特性门控诊断截图与 UI 回归测试 |
| `crates/core/` | Config, rules, TOML document edits, locales / 配置、规则、TOML 编辑与文案 |
| `build/` | Build/devtools scripts (`build.ps1`, `run-devtools.ps1`) and Windows manifest/icons (`windows/`) / 构建与诊断脚本及 Windows 清单与图标 |
| `.github/workflows/`, `.github/scripts/` | Verification, artifact checks, and draft releases / 验证、产物检查及发布草稿 |

Config writes are serialized and published only after successful saving. Settings merge changed fields against their opening baseline, preserving unrelated live changes. Coupled schedule, wallpaper, and notification fields merge as groups. Conflicting groups require confirmation, checked again against the latest values before writing. A disk change not yet loaded still blocks saving. Rule editors retain their own conflict checks. Workers post messages to the UI thread rather than directly changing controls. Runtime task state and occurrence bookkeeping are separate from user settings.

配置写入串行执行，保存成功后才发布。设置保存时以窗口打开时的基线为准，仅合并已编辑字段，保留无关的运行态修改；相互依赖的计划、壁纸、提示按键字段按组处理。冲突组须经确认，并在写入前再次核对最新值；磁盘上尚未载入的更改仍会阻止保存。规则编辑器保留各自的冲突检测。后台线程通过消息通知 UI，不直接修改控件。任务运行态、触发记录和用户设置分别维护。

New windows and controls go through `kit` or delegate to its primitives. Dependencies flow from windows to `kit` to painting/theme/choice utilities; `kit` does not read window-specific globals. Page specs own geometry and captions, while window modules own draft values. DPI scaling retains original geometry/font metrics to avoid cumulative rounding drift. Theme switching, appearance application/restoration, and repair share one worker queue; completion messages update the UI after background operations release their locks.

新窗口与控件通过 `kit` 创建或委托其原语；依赖方向为窗口 → `kit` → 绘制、主题、选项控件内核，`kit` 不读取窗口级全局状态。页面规格管理布局与文案，窗口模块管理草稿值。DPI 缩放保留原始几何与字体度量，避免反复缩放累积舍入误差。主题切换、外观应用与恢复、主题修复共用后台队列，操作释放锁后通过完成消息更新 UI。

Settings validation and merging live in `settings::model`, without control IDs or runtime globals. Successful transactions compute side-specific appearance changes, so unrelated saves do not reapply wallpaper or pointers. DPI utilities notify the owning window after scaling; theme operations return typed completion data to the main UI dispatcher. Configuration internals are private in production; snapshots, initialization, saves, and validated reloads go through `runtime`.

设置校验与合并位于 `settings::model`，不依赖控件 ID 或运行态全局变量。成功保存后按浅/深色及壁纸/指针分别计算变化，无关保存不重新应用外观。DPI 工具缩放后通知所属窗口；主题操作返回明确的完成结果，由主消息分发层更新 UI。生产代码中的配置内部状态不可直接访问，快照、初始化、保存与校验重载统一通过 `runtime` 处理。

`background_io` bounds read-only preparation to ten seconds and stops waiting promptly on exit. Only one outstanding read is allowed, including after a timeout; a late result is discarded and may not publish config or change the system. Native mutations remain on the serial worker and are not forcibly interrupted. Exit retains the tray status until theme/Explorer recovery has completed.

`background_io` 将只读准备工作的等待限制为 10 秒，退出时及时停止等待；超时后仍只允许存在一个未完成的读取，迟到的结果会被丢弃，不得发布配置或修改系统。系统修改仍由串行工作线程执行，不强行中断。退出期间保留托盘状态，直到主题或 Explorer 的恢复完成。

Cursor schemes combine current-user and built-in Windows entries, with current-user names taking precedence. Windows stores comma-separated paths in a different role order from the original restore snapshot; the conversion is explicit. New snapshots preserve all 17 roles. Existing 15-role snapshots retain their original values and capture the two extra roles before the first application that can change them.

指针方案同时读取当前用户和 Windows 内置方案，同名时优先使用用户方案。Windows 存储的逗号分隔路径顺序与原有恢复快照不同，读取时会做显式转换。新快照保存全部 17 个角色；已有的 15 角色快照保留原值，在首次可能修改新增两个角色前补齐它们的原始状态。

Explorer copying uses an STA local COM server inside the same EXE (`IExecuteCommand` / `IObjectWithSelection`); it receives the full selection and writes the clipboard once. Six fixed current-user CLSIDs serve the copy formats, with a seventh for custom rules; registration and cleanup follow the menu configuration. Folder-background commands use the direct command entry. Copy helpers query the running tray's last valid settings through `ctx:copy-settings`; an IPC failure is not permission to fall back to potentially invalid disk settings. Custom rules share the selection handler for batch execution and validate scope, filters, and expanded command length before launch.

资源管理器复制由同一 EXE 中的 STA 本地 COM 服务（`IExecuteCommand` / `IObjectWithSelection`）接收完整选择集，一次写入剪贴板。六个固定的当前用户 CLSID 对应复制格式，第七个用于自定义规则，随菜单配置注册与清理；文件夹空白处仍走直接命令入口。复制辅助进程通过 `ctx:copy-settings` 查询托盘最近的有效设置；IPC 失败不能回退读取可能无效的磁盘配置。自定义规则的批量执行复用选择处理器，启动前校验范围、过滤条件及展开后的命令行长度。

## Build / 构建

Install Rust MSVC, Visual Studio C++ Build Tools, and Windows SDK. From the repository root / 安装对应工具后在仓库根目录执行：

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'
rustup toolchain install stable --profile minimal --component clippy,rustfmt --target x86_64-pc-windows-msvc,i686-pc-windows-msvc
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features --target x86_64-pc-windows-msvc
cargo test --locked --workspace --all-features --target i686-pc-windows-msvc
pwsh -NoProfile -File build/build.ps1 -Architecture all
```

Use `pwsh -NoProfile -File build/build.ps1` for x64, `-Architecture x86` for x86, or `-Architecture all` for both. Run and deliver only `dist/IdleTrigger-x64.exe` and `dist/IdleTrigger-x86.exe`. The script works from any working directory. Exit the executable in `dist` before replacing it.

日常执行 `pwsh -NoProfile -File build/build.ps1` 构建 x64；用 `-Architecture x86` 构建 x86，用 `-Architecture all` 构建双架构。统一运行和交付 `dist/IdleTrigger-x64.exe`、`dist/IdleTrigger-x86.exe`，不要从缓存目录运行。脚本可从任意工作目录调用；替换前退出 `dist` 中正在运行的程序。

`.cargo/config.toml` pins the default target to x64, the Cargo cache to `target/`, and enables static CRT linking. Plain `cargo build --release` shares the explicit x64 build directory. Architecture, profile, `deps`, `build`, and `.fingerprint` subdirectories are Cargo-managed caches. Do not create tool-specific output directories or override `CARGO_TARGET_DIR` / `--target-dir`. Diagnostic builds stay in `target/`; the build script copies only normal Release executables into `dist/`.

`.cargo/config.toml` 固定默认 x64、缓存根目录 `target/` 和静态 CRT；不带 `--target` 的构建也会进入同一个 x64 缓存目录。架构、debug/release、deps、build、.fingerprint 等目录由 Cargo 管理，不是不同 AI 工具另建的产物目录。不要按工具名新建目录，也不要覆盖 `CARGO_TARGET_DIR` / `--target-dir`。诊断版保留在 `target/`；统一脚本只向 `dist/` 输出正常 Release。

`IDLETRIGGER_VERSION` sets the displayed/resource version; local builds default to the package version. Commit dependency changes with `Cargo.lock`.

`IDLETRIGGER_VERSION` 设置显示及资源版本，本地默认包版本。依赖变化需同步提交 `Cargo.lock`。

Release size is measured on the normal `dist` executables with the same compiler and features. The release profile uses `opt-level = "z"`, ThinLTO, one codegen unit, and stripped symbols. Keep unwinding: window and worker guards depend on `catch_unwind`. Build dependencies and unused Windows bindings do not imply equivalent code in the linked EXE; inspect a linker map before removing functionality or dependencies.

比较 Release 体积时，应使用相同编译器和功能集构建出的 `dist` 正式 EXE。Release 已采用 `opt-level = "z"`、ThinLTO、单代码生成单元和符号剥离。窗口与工作线程通过 `catch_unwind` 恢复异常，因此保留栈展开。构建依赖和未使用的 Windows 绑定不等于最终 EXE 中的代码体积；精简前应结合链接映射判断。

Keep the Windows binding crates' default features disabled; the application uses explicit API features and does not need their optional standard-library/async extensions. Full COM error information remains enabled. Runtime JSON uses the string reader consistently to avoid linking both string and byte-slice parser instances. Automation and context-menu rules share `toml_rules` for table preservation and field patches; their validation policies remain separate.

Windows 绑定关闭默认功能，仅启用需要的 API，不引入其可选标准库/异步扩展；COM 完整错误信息仍保留。运行时 JSON 统一使用字符串解析入口，避免链接字符串和字节切片两套解析器实例。自动任务与右键规则通过 `toml_rules` 共用表格式保留和字段补丁实现，各自的校验策略保持独立。

Locale JSON files remain the editable source. `crates/core/build.rs` validates matching string-map keys and generates sorted byte offsets plus UTF-8 text in Cargo's `OUT_DIR`. The EXE shares keys between languages and looks up text without parsing JSON or allocating a translation map. Generated files stay in `target`; `serde_json` is reused as a build dependency and remains needed at runtime for IPC, update metadata, and automation state.

双语 JSON 仍是文案维护入口。`crates/core/build.rs` 校验字符串映射及双语键名，向 Cargo 的 `OUT_DIR` 生成有序偏移表和 UTF-8 文本。EXE 中双语共用键名，查询无需解析 JSON 或分配翻译哈希表。生成文件保留在 `target`；构建阶段复用 `serde_json`，运行时的 IPC、更新元数据和自动任务状态仍需要该依赖。

CI follows stable Rust and uses `--locked` to prevent implicit dependency changes. It runs tests on both architectures with all features, checks normal release artifacts with `.github/scripts/verify-windows-artifact.ps1`, then builds the diagnostic variant. The artifact check covers PE architecture, GUI subsystem, version fields, manifest markers, imported DLLs, and exclusion of diagnostic switches. It does not replace testing on the oldest supported Windows version.

CI 使用 stable Rust，通过 `--locked` 阻止隐式依赖变更；双架构启用全部功能运行测试，用 `.github/scripts/verify-windows-artifact.ps1` 检查正式产物，再构建诊断版。产物检查覆盖 PE 架构、GUI 子系统、版本字段、manifest 标记、DLL 导入及诊断开关排除，不能替代最低支持 Windows 版本上的运行验证。

CI also checks both architectures with Rust 1.95.0, the declared minimum version. Resolver 3 prefers compatible dependencies during updates; `Cargo.lock` still pins actual versions. Stable CI and releases share dependency caches, written only by the master branch. CI disables incremental compilation to avoid caching disposable incremental state. Releases use the stable compiler available at build time, so byte-identical output across compiler updates is not guaranteed.

CI 另用声明的最低版本 Rust 1.95.0 检查双架构编译。Resolver 3 在更新依赖时优先选择兼容最低 Rust 版本的依赖，实际版本仍由 `Cargo.lock` 锁定。stable CI 和发布共用依赖缓存，仅 master 分支写入；CI 关闭增量编译以减少无效缓存。发布使用构建当时的 stable 编译器，跨编译器版本不保证产物字节完全一致。

## Diagnostics / 诊断

```powershell
cargo build --locked --release --features devtools --target x86_64-pc-windows-msvc
```

Only devtools builds recognize these switches, all requiring `IDLETRIGGER_DEVTOOLS=1`. Run the diagnostic EXE directly from `target/x86_64-pc-windows-msvc/release/`, with a separate configuration beside it and automatic features disabled. Do not copy it into `dist/`. Preview modes must not execute real system actions.

仅 devtools 构建识别以下开关，均要求 `IDLETRIGGER_DEVTOOLS=1`。直接运行 `target/x86_64-pc-windows-msvc/release/` 下的诊断 EXE，在旁边使用独立配置并关闭自动功能，不复制到 `dist/`。预览不得执行真实系统操作。

| Variable | Purpose / 用途 |
| --- | --- |
| `IDLETRIGGER_DEVTOOLS_LOG=1` | Logging / 日志 |
| `IDLETRIGGER_DEVTOOLS_INPUT_TRACE=1` | Input-state changes / 输入变化 |
| `IDLETRIGGER_DEVTOOLS_THEME=dark\|light` | App-only theme override / 仅覆盖应用主题 |
| `IDLETRIGGER_DEVTOOLS_CAPTURE_PANEL=1` | Capture client areas and exit / 捕获客户区序列后退出 |
| `IDLETRIGGER_DEVTOOLS_CAPTURE_STEP_MS=200..10000` | Capture interval / 捕获步进间隔 |
| `IDLETRIGGER_DEVTOOLS_CAPTURE_STOP_AFTER=N` | Freeze after a capture step for manual interaction / 在指定步骤后停留，供手动交互 |
| `IDLETRIGGER_DEVTOOLS_WARNING_PREVIEW=1` | Idle-warning preview / 空闲提醒预览 |
| `IDLETRIGGER_DEVTOOLS_ACTION_WARNING=1` | Automation action countdown preview / 自动任务动作倒计时预览 |
| `IDLETRIGGER_DEVTOOLS_IDLE_MONITOR_SECONDS=10..600` | Temporary test timeout / 临时测试时长 |
| `IDLETRIGGER_DEVTOOLS_UPDATE_PREVIEW=1` | Self-update UI preview (9.9.9, no network) / 自更新界面预览（不联网） |
| `IDLETRIGGER_DEVTOOLS_APPDATA=<dir>` | Override the data folder with AppData naming and rehearse one-time migration (use a disposable directory) / 指定数据目录以走 AppData 命名并演练一次性迁移（请用临时目录） |

For convenience, `pwsh -NoProfile -File build/run-devtools.ps1` launches the diagnostic EXE with switches such as `-Preview`, `-Log`, `-AppData`, `-Capture`, and `-Extra`. Other switches are defined in `devtools.rs`. Window-DC/BitBlt captures do not prove physical mouse interaction or desktop compositing. Native-message tests cover control states; real input, high contrast, text scaling, mixed-DPI monitors, resume, and actual system actions require a suitable Windows test environment.

日常可通过 `pwsh -NoProfile -File build/run-devtools.ps1` 传入 `-Preview`、`-Log`、`-AppData`、`-Capture`、`-Extra` 等参数启动诊断 EXE；其他开关见 `devtools.rs`。窗口 DC/BitBlt 捕获不能代表真实的鼠标交互与桌面合成效果。原生消息测试覆盖控件状态；真实输入、高对比、文本缩放、混合 DPI、恢复及实际系统操作需在合适的 Windows 环境验证。

The current capture sequence covers the panel, five settings pages, the task manager and editor, a choice popup, and the context-menu manager. Curated documentation PNGs live in `docs/images/` and are indexed in [Screenshots](screenshots.md); temporary BMPs remain beside the diagnostic EXE. Refresh documentation images when the visible UI changes, without treating a screenshot refresh as a full regression run.

当前截图序列包含主面板、设置五页、任务管理器及编辑器、下拉弹层和右键增强管理器。用于文档的 PNG 保存在 `docs/images/`，入口见[界面截图](screenshots.md)；临时 BMP 保留在诊断 EXE 旁。界面变化后更新文档配图，截图更新本身不等于完整回归验证。

Cover both languages/themes for UI changes; preserve drafts across DPI/theme changes and reuse shared controls. Config changes must update the model, example, tests, locales, and tooltips. Keep generated output, local config, logs, and diagnostic captures out of Git.

UI 修改需兼顾双语和深浅色，DPI 或主题变化时保留草稿并复用共享控件。配置变更时需同步更新模型、示例、测试、文案及提示。生成物、本机配置、日志和诊断截图不要提交到 Git。
