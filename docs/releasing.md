# Releases / 发布

1. Run the development checks, build both architectures, and inspect PE imports with `.github/scripts/verify-windows-artifact.ps1`.
2. Verify startup, second-instance activation, window resize/pin persistence, task editing, inline process selection, context-menu rules, lock-key HUD preview, both themes/languages, and keyboard navigation. Record the actual Windows/display environments tested.
3. Confirm diagnostic previews and forced themes are unavailable in the release build. Use a disposable test environment for real system actions, theme repair, and upgrade migration (`v2.8.0` IdleTrigger → `v3.0.0` CandyKit).
4. Review changes and version before tagging. Tags follow `vMAJOR.MINOR.PATCH` with optional SemVer prerelease/build metadata. The three core components must each fit 0..65535; the fixed Windows version is `MAJOR.MINOR.PATCH.0`. ProductVersion retains the complete version, including labels and metadata.
5. The workflow validates, builds and inspects x64/x86 artifacts, calculates checksums, and creates a **draft** release. A prerelease label also sets GitHub's prerelease flag; build metadata alone does not. Review artifacts and write concise English and Chinese notes before publishing.
6. After the draft is created, the workflow runs the **Verify updater metadata** gate: every `SHA256SUMS.txt` line is cross-checked against the asset digests GitHub computed on upload, and a mismatch fails the release. The in-app self-updater (Settings → About & Updates → Check for Updates) treats `SHA256SUMS.txt` as its primary digest source; this gate is its integrity anchor. Do not skip or bypass a failed gate.

1. 执行开发检查、双架构构建，并使用 `.github/scripts/verify-windows-artifact.ps1` 检查 PE 导入表与产物完整性。
2. 验证启动、第二实例激活、窗口尺寸与置顶记忆、任务编辑、进程选择、右键规则、锁定键浮层预览、双主题与双语及键盘导航，并记录实际测试环境。
3. 确认发布版不启用诊断预览与强制主题；真实系统操作、主题修复及升级迁移（`v2.8.0` IdleTrigger → `v3.0.0` CandyKit）使用独立测试环境验证。
4. 审查差异和版本后再打 tag。格式为 `vMAJOR.MINOR.PATCH`，可附 SemVer 预发布/构建信息；三个主版本分量各在 0..65535 内，Windows 固定版本为 `MAJOR.MINOR.PATCH.0`，ProductVersion 保留完整版本及附加信息。
5. 工作流完成验证、双架构构建、产物检查和校验和计算后创建**发布草稿**。有预发布标签时同时标记为 GitHub 预发布，只有构建信息时不标记。检查产物，填写简洁双语说明后发布。
6. 草稿创建后，工作流会执行 **Verify updater metadata** 校验步骤：逐行核对 `SHA256SUMS.txt` 与 GitHub 上传时计算的产物摘要，不一致则发布失败。应用内自更新（设置 → 关于与更新 → 检查更新）以 `SHA256SUMS.txt` 作为首要校验来源，该步骤是其完整性保障，失败时不得跳过或绕过。

Files: `CandyKit-x64.exe`, `CandyKit-x86.exe`, `SHA256SUMS.txt`. Describe user-visible changes and known limitations. Successful builds cannot replace unperformed hardware/UI checks.

For context-menu changes, include actual Explorer checks in a disposable Windows environment: all six copy formats with Unicode/spaced paths and multiple selections, quoting/separators, single/per-item/batch rules, folder backgrounds, legacy `IdleTrigger*` key cleanup, and EXE relocation. Check the confirmed Windows 11 classic-menu restart and recovery separately. For task-template changes, verify that opening or cancelling a template does not save or execute it. Keep both READMEs, the user guide, and [screenshots](screenshots.md) aligned with the released UI.

右键功能变更需在独立 Windows 环境实际检查资源管理器：六种复制格式、含空格及 Unicode 路径、多选、引号及分隔方式、单选/逐项/整批规则、文件夹空白处、旧版 `IdleTrigger*` 注册表清理与 EXE 迁移。Windows 11 经典菜单确认后的重启及恢复另行验收。任务模板变更需验证打开或取消模板不会保存或执行。两份 README、使用指南及[截图](screenshots.md)应与发布界面一致。

Release notes use `## 更新重点` / `## Highlights` headings, group longer lists under bold subheadings (for example 行为变更 / 修复 / 改进), and end with the standard downloads line plus a Full Changelog compare link to the previous released tag. A release with no earlier tag omits the compare link.

发布产物包括 `CandyKit-x64.exe`、`CandyKit-x86.exe` 和 `SHA256SUMS.txt`。发布说明需写明用户可见变化与已知限制；构建通过不能替代未执行的硬件或 UI 验证。

发布说明使用“更新重点 / Highlights”标题；条目较多时用加粗小节（如行为变更 / 修复 / 改进）分组；结尾附统一下载说明行，以及指向上一个已发布 tag 的完整变更比较链接。没有更早 tag 的首发版本省略比较链接。
