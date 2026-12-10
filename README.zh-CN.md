<div align="center">

<h1>IdleTrigger</h1>

<p><strong>轻量、原生的 Windows 电源自动化托盘工具，一个 EXE 即可使用。</strong></p>

<p>让任务持续运行，在检测到真实的键盘、鼠标空闲后执行电源动作，<br>并按时间或进程自动管理电源状态与 Windows 主题。</p>

<p>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/JeffioZ/IdleTrigger?display_name=tag&amp;sort=semver&amp;style=flat&amp;color=37BFF3"></a>
  <a href="https://github.com/JeffioZ/IdleTrigger/actions/workflows/ci.yml"><img alt="Lint 状态" src="https://img.shields.io/github/actions/workflow/status/JeffioZ/IdleTrigger/ci.yml?branch=master&amp;style=flat&amp;logo=github&amp;label=Lint"></a>
  <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/github/license/JeffioZ/IdleTrigger?style=flat&amp;color=7C3AED"></a>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases"><img alt="累计下载" src="https://img.shields.io/github/downloads/JeffioZ/IdleTrigger/total?style=flat&amp;label=downloads&amp;color=0F9D7A"></a>
</p>

<p>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases/latest/download/IdleTrigger-x64.exe"><img alt="下载适用于 64 位 Windows 的 x64 版本" src="https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD-x64-0078D4?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
  <a href="https://github.com/JeffioZ/IdleTrigger/releases/latest/download/IdleTrigger-x86.exe"><img alt="下载适用于 32 位 Windows 的 x86 版本" src="https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD-x86-64748B?style=flat&amp;logo=windows11&amp;logoColor=white"></a>
</p>

<p><a href="README.md">English</a></p>

</div>

## 🪟 原生控制面板

<p align="center"><sub>左键点击托盘图标即可打开。<br>
原生适配 Windows 深浅色、高分屏缩放与完整键盘导航。</sub></p>

<p align="center"><img src="docs/images/panel-zh-light.png" alt="IdleTrigger 简体中文浅色控制面板" width="420"></p>

<details>
<summary>更多主题与语言</summary>

| 简体中文深色 | 英文浅色 | 英文深色 |
| --- | --- | --- |
| <img src="docs/images/panel-zh-dark.png" alt="IdleTrigger 简体中文深色控制面板" width="260"> | <img src="docs/images/panel-en-light.png" alt="IdleTrigger 英文浅色控制面板" width="260"> | <img src="docs/images/panel-en-dark.png" alt="IdleTrigger 英文深色控制面板" width="260"> |

</details>

左键点击托盘图标即可快速开关常用选项；持久生效的选项请进入“设置”调整。

中英文深浅色面板及右键增强窗口见[界面截图](docs/screenshots.md)。

## ✨ 核心能力

| | 能力 | 适用场景 |
| --- | --- | --- |
| ⚡ | **保持唤醒** | 防止下载、渲染、备份或远程连接期间自动睡眠；支持限时预设，到期自动恢复。 |
| ⏱️ | **空闲动作** | 键盘、鼠标持续无操作后，自动锁定、睡眠、休眠、关机、重启或关闭显示器。 |
| 🔁 | **自动任务** | 直接在主面板通过模板新建进程、定时或低电量任务，确认保存后生效。 |
| 📂 | **右键增强** | 支持六种格式，一次复制完整多选；可按单选、逐项或整批运行自定义规则（[右键增强指南](docs/user-guide.zh-CN.md#右键增强)）。 |
| 🌗 | **昼夜主题** | 按固定时间或日出日落切换系统主题，支持壁纸与指针联动、临时推迟及全屏暂停。 |
| 🔄 | **自动更新** | 支持后台静默检查和手动检查，一次确认后自动下载、完成 SHA-256 校验并重启更新。 |

IdleTrigger 是免安装的单文件原生 Win32 程序，支持 Windows 10 / Windows Server 2016 及以上系统，无需安装器、服务、WebView、模拟输入或额外运行时。设置以可读的 TOML 文件保存在用户数据文件夹内。

> **系统要求：** Windows 10 1607 / Server 2016 及以上（x64 或 x86）。
> 实际下限为 1607（per-monitor DPI API 要求）；主题标题栏深色在 20H1+ 使用新 DWM 属性，
> 1809–1909 自动回退旧属性。

## 🚀 三步开始

1. 大多数电脑下载 **x64**；32 位 Windows 下载 **x86**。
2. 将 EXE 放入准备长期保留的可写目录（用于原地自动更新），然后运行。
3. 左键点击 IdleTrigger 托盘图标，完成常用设置。

## 📚 文档

| | 说明 |
| --- | --- |
| 📖 | [使用指南](docs/user-guide.zh-CN.md)——功能说明、自动任务、右键增强与命令行用法 |
| 📝 | [配置参考](IdleTrigger.example.toml)——所有 TOML 字段的中英文说明 |
| 🛠️ | [开发指南](docs/development.md)——架构说明、构建验证与诊断开关 |
| 🔒 | [隐私说明](docs/privacy.md)——仅有的两项联网行为，以及留在本机的数据 |
| 🗂️ | [文档索引](docs/README.md)——全部文档、界面截图与发布清单 |

## 🤝 致谢

IdleTrigger 使用 [windows-rs](https://crates.io/crates/windows)、[toml_edit](https://crates.io/crates/toml_edit)、[serde](https://crates.io/crates/serde) 等 crate；托盘图标及原生菜单直接使用 `Shell_NotifyIconW` 与 `TrackPopupMenu` 实现。Go 版的托盘代码基于 [getlantern/systray v1.2.2](https://github.com/getlantern/systray) 调整（Apache-2.0 声明保留在 git 历史中）。保持唤醒功能受到 [NoSleep](https://github.com/CHerSun/NoSleep) 启发。Windows 11 主题修复为独立实现，其行为参考了 [Auto Dark Mode 的 DWM 刷新策略](https://github.com/AutoDarkMode/Windows-Auto-Night-Mode/blob/master/AutoDarkModeSvc/Handlers/DwmRefreshHandler.cs)。

## 📄 许可证

[MIT](LICENSE)
