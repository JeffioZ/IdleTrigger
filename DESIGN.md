# CandyKit Desktop Design System Specification (`DESIGN.md`)

> **版本状态：** CandyKit v3.0 × `cpui` 桌面端设计系统基线（`feat/cpui-v3`）  
> **目标平台：** Windows 10 1607 / Windows Server 2016 及以上（`x86_64-pc-windows-msvc` / `i686-pc-windows-msvc`）  
> **UI 栈：** `cpui 0.3.0`（纯 Rust CPU 渲染 + 内置 `Motion` / `cpui-icons` / `FileDialog`）+ 轻量 Win32 系统托盘与分层浮卡  
> **家族对齐：** 视觉性格、色阶与动效语汇承接移动端兄弟产品 `CandyTick`（Mineral Cobalt + L0–L3 纯实底零玻璃）

---

## 1. 架构与交付硬约束

1. **单自包含 EXE，零 WebView / GPU 驱动强依赖：**
   - 运行时仅依赖 Windows 系统 DLL，不引入 WebView2、后台服务、安装器或 UPX。
   - 不内嵌中文字体，直接复用 Windows 系统字体栈（`Segoe UI Variable` / `Segoe UI` / `Microsoft YaHei UI` 与 `Cascadia Mono` / `Consolas`）。
2. **混合载体职责边界：**
   - **唯一固定尺寸主窗口（`700 × 540`，置顶状态记忆存入 `state.json`）：** 由 `cpui::run_in_background` 托管，无系统标题栏（`decorations(false).transparent(false).resizable(false)`），通过 `DwmSetWindowAttribute(DWMWCP_ROUND)` + `DWMWA_BORDER_COLOR`（Win10 回退 1px `DwmExtendFrameIntoClientArea`）实现原生抗锯齿圆角、真阴影与流畅高刷拖动；顶栏提供无底框原生置顶图钉开关（未置顶中性灰、已置顶低饱和矿钴蓝，含完整 hover/press 反馈）与 hover 浅红关闭按钮。
   - **系统托盘图标（`tray.rs`）与自绘 `cpui` 右键菜单（`ui/tray_menu.rs`）：** 托盘图标保留纯 Win32 `Shell_NotifyIconW`（随 `SystemUsesLightTheme` 热切换资源 ID 3/4）；左键/双击开关唯一主窗；右键弹出 `cpui` 独立无边框非透明圆角浮窗（`Window::named("candykit_tray_menu")`，`DWMWCP_ROUND` + `DWMWA_BORDER_COLOR` + 预同步 `L3` 类背景刷），行间 `2px` 呼吸间距 + `motion = 0` 脆切高亮 + 键盘 `↑/↓/Enter/Esc` 单焦同步，内联展开「限时保持唤醒」采用 `L0` 内凹分组容器，失焦/Esc/点击后立即销毁释放内存。
   - **两级托盘闲置资源回收策略：**
     1. **一级即时回收（0–2s）：** 托盘菜单关闭时立即 `close_window` 销毁其透明 `Layered` DIB 与视图（不驻留隐藏）；主窗隐藏至托盘后即停止绘制并进入 30s 热启动宽限期，2s 后 `cpui` 自动释放 `softbuffer` 帧缓冲。
     2. **二级深度回收（隐藏 30s 后 / 无活跃窗口时）：** 销毁 `Window::MAIN` 释放 `winit::Window`、`AccessKit`、`Touchpad`、`FrameClock` 与共享 `FontSystem`/字形图集，清理 UI 临时缓存，并调用 `SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX)` 通知 Windows 回收空闲工作集页；若仅通过右键托盘菜单操作且主窗未打开，菜单关闭后立即触发工作集回收。
   - **桌面非激活浮卡（`popups.rs` / `warning.rs`）：** 保留 Win32 `UpdateLayeredWindow` 锁定键胶囊 HUD 与非激活倒计时预警卡，锁定键 50ms `GetKeyState` 采样严格留在主线程消息泵中执行。
3. **`cpui` 优先原则：**
   - 凡 `cpui` 原生提供的能力（`Switch`、`Checkbox`、`Select`、`Segmented`、`NumberInput`、`DatePicker`、`TimeInput`、`TextInput`、`DropdownMenu`、`Collapsible`、`Sheet`、`Dialog`、`AlertDialog`、`Toast`、`Tooltip`、`FileDialog`、`Canvas` 与 `IconName`），均直接使用原生实现并映射 CandyKit 主题 Token。

---

## 2. 配色体系：Mineral Cobalt（L0–L3 纯实底零玻璃）

全应用停用实时模糊与液态玻璃，以四级中性实底表面、1px 细描边与克制主色（全屏彩色占比 ≤ 10%）建立清晰层次。

| 类别 | Token | 浅色模式 (Light) | 深色模式 (Dark) | 用途 |
|---|---|---|---|---|
| **表面阶梯** | `L0` | `#F4F6F9` | `#0F1115` | 主窗画布、自定义标题栏、左侧 `68px` 导轨、输入框静息底 |
| | `L1` | `#FFFFFF` | `#171A20` | 分组卡片、首页 Bento 卡、抽屉内分组卡、下拉触发器 |
| | `L2` | `#EAEFF5` | `#20242D` | 分段器轨道、开关底槽、未选中标签、悬停底、预览盒 |
| | `L3` | `#FFFFFF` | `#252A34` | 浮层菜单、右侧 Sheet、确认/更新弹窗、Toast、桌面浮卡（原生无边框 `Tooltip` 使用温和冷石板浮层色 `#2E3646` / `#3B4457` + `#F4F6FA` 白字） |
| **品牌主色** | `Primary` | `#2558D4` | `#6B96FF` | 主按钮、开关激活态、选中胶囊、太阳时间轴指针 |
| | `OnPrimary` | `#FFFFFF` | `#0B152E` | 主色上的前景文字与图标 |
| | `PrimaryVariant` | `#1D47B0` | `#87AAFF` | 幽灵按钮、文本链接、选中下拉项文字 |
| | `PrimaryContainer` | `#E8EFFD` | `#1C2A4A` | 导轨选中底、顶栏状态胶囊、更新胶囊、聚焦光环 |
| | `OnPrimaryContainer` | `#1A3E99` | `#C7DAFF` | `PrimaryContainer` 上的前景文字与图标 |
| **文字对比** | `Text1` | `#111622` | `#EEF1F6` | 页面标题、行标题、正文（≥ 13:1） |
| | `Text2` | `#4E586B` | `#A4AEBF` | 副文案、表单标签、未选中导轨/页签（≥ 6.5:1） |
| | `Text3` | `#616D82` | `#8993A6` | 分组小标题、占位符、刻度标签（≥ 4.5:1） |
| **描边遮罩** | `Outline` | `#DCE2EC` | `#2D3340` | 卡片、输入框、按钮、弹窗 `1px` 细描边及 Win11 窗口外框 |
| | `OutlineHover` | `#C0CADB` | `#424B5F` | 交互控件悬停描边 |
| | `Divider` | `#E6EBF2` | `#252B36` | 卡片行分割线、导轨竖线、抽屉顶/底分割线 |
| | `WindowDim` | `rgba(11,15,25,0.28)` | `rgba(5,7,11,0.56)` | 抽屉与覆盖式弹窗遮罩 |
| **语义色** | `Success` / `Bg` | `#137A55` / `#E5F5EE` | `#4DD19D` / `#172B26` | 启用态标签、成功 Toast、锁定键开启徽章 |
| | `Warning` / `Bg` | `#965405` / `#FDF3E3` | `#F0B44C` / `#2D2518` | 互斥自动停用提醒、测试版（Pre-release）标签、冲突提示 |
| | `Error` / `Bg` | `#C42B37` / `#FCEBEC` | `#F57680` / `#331D22` | 危险确认按钮、关机倒计时、校验错误 |
| **太阳时间轴** | `Night / Dawn / Day` | `#D9E1EE` / `#B9CCF5` / `#F2D6A2` | `#232938` / `#324675` / `#8A6E3D` | 24h 只读昼夜进度轨渐变色 |

---

## 3. 排版与 6 档同心圆角

### 3.1 6 档字号与防抖规则
- `18px / 600`：页面主标题（`电源管理 / 昼夜主题 / 自动任务 / 右键增强 / 屏幕提示 / 应用设置`）
- `13.5px / 600`：首页 Bento 卡片标题、时间轴主标题
- `13px / 500`：设置行主标签、正文
- `12px / 500`：按钮、输入框、下拉框、折叠条、Toast 正文
- `11.5px / 400–500`：辅助说明副文案、页签/胶囊（页签/胶囊/导轨在默认/悬停/选中态恒定 `500` 字重）
- `11px / 500`：左导轨标签、状态角标、元信息
- 所有动态计时、电量百分比、时间刻度均启用 `tabular_nums(true)`。

### 3.2 6 档同心圆角（$R_{\text{外}} = R_{\text{内}} + \text{padding}$）
- 主窗口：Win11 原生 `DWMWCP_ROUND`（`8px`）+ 同步 `DWMWA_BORDER_COLOR`
- `L1` 卡片 / Bento 卡：`14px`；抽屉内次级卡 / Toast：`12px`
- 浮层菜单 / 左导轨项 / 预览盒：`10px`
- 按钮 / 输入框 / 下拉触发器 / 分段器轨道 / 徽章：`8px`
- 小图标按钮 / 同心子项：`6px`
- 开关 / 胶囊芯片 / 标签 / 锁定键浮卡 / 进度轨：`99px`

---

## 4. 品牌标识（方案 A · 方圆缺口框）与 ICO 资产

承接 CandyTick 瓷白/炭墨底 + 亮钴清芯血统，采用 **方圆缺口框 + 居中圆角方核 + 右上亮圆触点**：
- `build/windows/icons/app.ico`（资源 ID 1）：9 帧（`16, 20, 24, 32, 40, 48, 64, 128, 256`），固定浅色瓷白底 + `≤24px` 光学补偿 + `≥32px` 羽化微浮影。
- `build/windows/icons/app-dark.ico`（资源 ID 5）：6 帧（`16, 20, 24, 32, 40, 48`），炭墨底 + 11% 钴蓝中心托光 + 冰钴前景，与 ID 1 随 `SystemUsesLightTheme` 通过 `WM_SETICON` 热切换。
- `build/windows/icons/tray-dark.ico`（ID 3，浅色任务栏 `#111622`）与 `tray-light.ico`（ID 4，深色任务栏 `#EEF1F6`）：各 7 帧（`16..64`），透明底单色剪影，`16×16` 严格按 `1+2+3+4+3+2+1=16px` 整像素落格。
- 主窗左导轨 `28×28dp` Logo：通过 `cpui::Canvas` 矢量直绘并随深浅色同步更新。

---

## 5. 动效、反馈与双态更新弹窗

- **无回弹 `Decelerate` 曲线**：映射 `Theme::motion = 0.125s`（全应用深浅色 `2 * motion = 250ms` 同步插值过渡），监听 Windows `SPI_GETCLIENTAREAANIMATION` 在「减弱动画」开启时将 `Theme::motion` 降为 `0.0s`。
- **克制语义 Toast（`ToastPosition::BottomRight` + `set_toast_insets(left: 68, top: 40)`）**：采用 `cpui` 原生固定宽度卡片式 Toast（支持叠放与悬停展开），仅用于互斥自动停用提醒（`Warning`）、可撤销删除（`Info` + `撤销` 按钮，停留 `4.5s`）、异步结果（定位/更新/修复/恢复）与校验/保存错误（`Error`）。普通开关、下拉选择、限时胶囊、添加分隔线不弹 Toast。
- **正式版 / 测试版统一骨架更新弹窗**：共享 4 段骨架（标题+版本徽章 / 副文案 / 说明与进度卡片 / 查看发布说明+稍后再说+主按钮），仅保留 3 处克制差异（蓝/琥珀徽章、测试版稳定性提示、主按钮文案），测试版关闭后绝不污染顶栏常驻更新胶囊。
