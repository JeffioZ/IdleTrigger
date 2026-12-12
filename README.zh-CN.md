<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/images/logo-light.svg">
    <img alt="CandyKit 徽标" src="docs/images/logo-light.svg" width="80" height="80">
  </picture>
  <br>
  CandyKit
</h1>

<p><strong>轻量级原生 Windows 桌面效率与电源自动化工具，一个 EXE 即可使用。</strong></p>

<p>防止电脑在工作期间自动睡眠，在键鼠真实空闲后执行电源动作，<br>按日出日落或定时切换 Windows 昼夜主题，按进程/计划/电量运行自动任务，并增强资源管理器右键菜单。</p>

<p>
  <a href="https://github.com/JeffioZ/CandyKit/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/JeffioZ/CandyKit?display_name=tag&amp;sort=semver&amp;style=flat&amp;color=2558D4"></a>
  <a href="https://github.com/JeffioZ/CandyKit/actions/workflows/ci.yml"><img alt="Lint 状态" src="https://img.shields.io/github/actions/workflow/status/JeffioZ/CandyKit/ci.yml?branch=master&amp;style=flat&amp;logo=github&amp;label=Lint"></a>
  <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/github/license/JeffioZ/CandyKit?style=flat&amp;color=7C3AED"></a>
  <a href="https://github.com/JeffioZ/CandyKit/releases"><img alt="累计下载" src="https://img.shields.io/github/downloads/JeffioZ/CandyKit/total?style=flat&amp;label=downloads&amp;color=0F9D7A"></a>
</p>

<p>
  <a href="https://github.com/JeffioZ/CandyKit/releases/latest/download/CandyKit-x64.exe"><img alt="下载适用于 64 位 Windows 的 x64 版本" src="https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD-x64-2558D4?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
  <a href="https://github.com/JeffioZ/CandyKit/releases/latest/download/CandyKit-x86.exe"><img alt="下载适用于 32 位 Windows 的 x86 版本" src="https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD-x86-64748B?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
</p>

<p><a href="README.md">English</a></p>

</div>

> **v3.0 品牌更名说明（原 IdleTrigger）：** 从 IdleTrigger v2.8.0 升级完全无损——首次启动时会自动迁移数据目录（`%LOCALAPPDATA%\IdleTrigger` → `%LOCALAPPDATA%\CandyKit`）、开机自启注册项以及资源管理器右键菜单注册表键。

## ✨ 核心能力

| 能力 | 适用场景 |
| --- | --- |
| ⚡&nbsp;**保&#8288;持&#8288;唤&#8288;醒** | 防止下载、渲染、备份或远程连接期间自动睡眠；支持 30 分钟 / 1 小时 / 2 小时限时预设，到期自动恢复。 |
| ⏱️&nbsp;**空&#8288;闲&#8288;监&#8288;测** | 键盘、鼠标持续无操作后，自动锁定、睡眠、休眠、关机、重启或关闭显示器。 |
| 🌗&nbsp;**昼&#8288;夜&#8288;主&#8288;题** | 按固定时间或日出日落切换系统深浅色，内置 24 小时日照时间轴、壁纸与指针联动、临时推迟、全屏暂停及 Win11 主题修复。 |
| 🔁&nbsp;**自&#8288;动&#8288;任&#8288;务** | 按进程、计划、锁屏/解锁、睡眠恢复或低电量自动控制电源与系统动作，提供多组内置模板与抽屉式进程选择器。 |
| 📂&nbsp;**右&#8288;键&#8288;增&#8288;强** | 支持六种路径格式，一次复制全部选中项；可按单选、逐项或整批运行自定义规则（[右键增强指南](docs/user-guide.zh-CN.md#右键增强)）。 |
| ⌨️&nbsp;**屏&#8288;幕&#8288;提&#8288;示** | 轻量半透明桌面悬浮胶囊，实时提示 Caps / Num / Scroll Lock 状态变化，支持实时预览与全屏隐藏。 |
| 🔄&nbsp;**自&#8288;动&#8288;更&#8288;新** | 支持后台静默检查与手动检查，确认后自动下载、完成 SHA-256 校验并重启更新。 |

**原生轻量化设计：** CandyKit 基于 Rust 与 [`cpui`](https://github.com/DEEIX-AI/cpui) 构建，免安装单文件 EXE，仅使用 Windows 系统字体，无需安装器、后台服务、WebView、模拟键鼠或额外运行时。所有配置以可读的 TOML 文件保存在 `%LOCALAPPDATA%\CandyKit`。

> **系统要求：** Windows 10 1607 / Windows Server 2016 及以上（x64 或 x86）。

## 🚀 三步开始

1. 64 位 Windows 下载 **CandyKit-x64.exe**；32 位 Windows 下载 **CandyKit-x86.exe**。
2. 将 EXE 放入准备长期保留的可写目录（用于原地自动更新），然后运行。
3. **左键点击**托盘图标打开主窗口（支持自由缩放与顶栏图钉置顶），**右键点击**托盘图标进行快捷开关。

## 📚 文档

| | 说明 |
| --- | --- |
| 📖 | [使用指南](docs/user-guide.zh-CN.md)——功能说明、自动任务、右键增强、屏幕提示与命令行用法 |
| 📝 | [配置参考](CandyKit.example.toml)——所有 TOML 字段的中英文说明 |
| 🎨 | [设计规范](DESIGN.md)——CandyKit v3.0 矿钴色阶、布局与动效体系 |
| 🛠️ | [开发指南](docs/development.md)——架构说明、构建验证与诊断开关 |
| 🔒 | [隐私说明](docs/privacy.md)——仅有的两项联网行为，以及留在本机的数据 |
| 🗂️ | [文档索引](docs/README.md)——全部文档、界面截图与发布清单 |

## 🤝 致谢

CandyKit 使用 [cpui](https://github.com/DEEIX-AI/cpui)、[windows-rs](https://crates.io/crates/windows)、[toml_edit](https://crates.io/crates/toml_edit)、[serde](https://crates.io/crates/serde) 与 [serde_json](https://crates.io/crates/serde_json) 等开源库（完整开源协议清单可在应用内 **设置 → 开源许可** 查看）。保持唤醒功能受 [NoSleep](https://github.com/CHerSun/NoSleep) 启发；Windows 11 主题修复为独立实现，其刷新思路参考了 [Auto Dark Mode 的 DWM 刷新策略](https://github.com/AutoDarkMode/Windows-Auto-Night-Mode/blob/master/AutoDarkModeSvc/Handlers/DwmRefreshHandler.cs)。

## 📄 许可证

[MIT](LICENSE)
