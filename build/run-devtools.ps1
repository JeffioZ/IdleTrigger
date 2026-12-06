# Devtools 诊断启动器：运行 target 中的诊断 EXE（不进 dist，符合仓库约定）。
# 用法示例：
#   pwsh -NoProfile -File build\run-devtools.ps1 -Preview -Log          # 更新预览 + 强制日志
#   pwsh -NoProfile -File build\run-devtools.ps1 -Preview -Log -AppData D:\scratch\ck   # 数据目录演练
#   pwsh -NoProfile -File build\run-devtools.ps1 -Capture -StepMs 800   # 截图序列
param(
    # 自更新 UI 预览：注入 9.9.9 模拟版本与发布说明（不联网）
    [switch]$Preview,
    # 强制写日志
    [switch]$Log,
    # 数据目录覆盖（AppData 命名方案 + 一次性迁移演练；不传则保持 EXE 旁旧模式）
    [string]$AppData = '',
    # 截图序列（面板/设置五页/任务管理器等 → EXE 旁 BMP，完成后退出）
    [switch]$Capture,
    # 截图步进间隔毫秒（200..10000）
    [int]$StepMs = 0,
    # 在第 N 步截图后冻结序列（供手工交互；传 $null 表示不冻结）
    [Nullable[int]]$StopAfter = $null,
    # 额外变量，形如 -Extra IDLETRIGGER_DEVTOOLS_THEME=dark,IDLETRIGGER_DEVTOOLS_WARNING_PREVIEW=1
    [string[]]$Extra = @()
)

$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $repo 'target\x86_64-pc-windows-msvc\release\IdleTrigger.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    Write-Host "诊断 EXE 不存在：$exe" -ForegroundColor Red
    Write-Host '先构建：cargo build --locked --release --features devtools --target x86_64-pc-windows-msvc'
    exit 1
}

$exeText = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
if (-not $exeText.Contains('IDLETRIGGER_DEVTOOLS')) {
    Write-Host "当前 EXE 不含 devtools 诊断特性（可能刚执行过普通 release 构建）：$exe" -ForegroundColor Red
    Write-Host '请重新构建诊断版：cargo build --locked --release --features devtools --target x86_64-pc-windows-msvc'
    exit 1
}

$envToSet = [ordered]@{
    IDLETRIGGER_DEVTOOLS = '1'
}
if ($Log) { $envToSet['IDLETRIGGER_DEVTOOLS_LOG'] = '1' }
if ($Preview) { $envToSet['IDLETRIGGER_DEVTOOLS_UPDATE_PREVIEW'] = '1' }
if ($AppData) { $envToSet['IDLETRIGGER_DEVTOOLS_APPDATA'] = $AppData }
if ($Capture) { $envToSet['IDLETRIGGER_DEVTOOLS_CAPTURE_PANEL'] = '1' }
if ($StepMs -gt 0) { $envToSet['IDLETRIGGER_DEVTOOLS_CAPTURE_STEP_MS'] = "$StepMs" }
if ($null -ne $StopAfter -and $StopAfter -ge 0) {
    $envToSet['IDLETRIGGER_DEVTOOLS_CAPTURE_STOP_AFTER'] = "$StopAfter"
}
foreach ($raw in $Extra) {
    foreach ($pair in ($raw -split ',')) {
        if ([string]::IsNullOrWhiteSpace($pair)) { continue }
        $kv = $pair -split '=', 2
        if ($kv.Length -ne 2 -or [string]::IsNullOrWhiteSpace($kv[0])) {
            Write-Host "无效的 -Extra 参数（期望 KEY=VALUE）：$pair" -ForegroundColor Red
            exit 1
        }
        $envToSet[$kv[0].Trim()] = $kv[1]
    }
}

$dataNote = if ($AppData) { "数据目录：$AppData" } else { '数据：EXE 旁旧模式（target\...\release\IdleTrigger.toml）' }
Write-Host "启动诊断实例：$exe" -ForegroundColor Cyan
Write-Host "  $dataNote"
if ($Log -and -not $AppData) {
    Write-Host '  日志：target\x86_64-pc-windows-msvc\release\IdleTrigger.log'
}

$savedEnv = @{}
try {
    foreach ($entry in $envToSet.GetEnumerator()) {
        $savedEnv[$entry.Key] = [Environment]::GetEnvironmentVariable($entry.Key, 'Process')
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
    }
    & $exe
} finally {
    foreach ($entry in $savedEnv.GetEnumerator()) {
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
    }
}
