<#
.SYNOPSIS
  Safely removes the 11 verified orphaned/duplicate Visual Studio Uninstall registry keys
  and the 2 verified-empty leftover folders while strictly preserving the active
  Visual Studio 生成工具 2022 (17.14.47, instanceId: 39af4e41).
.DESCRIPTION
  Run in an Administrator PowerShell window.
  Pass -WhatIf to preview without making any changes.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param()

$ErrorActionPreference = "Stop"

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator
)
if (-not $isAdmin) {
    Write-Error "此脚本需要清理 HKLM 注册表与管理员权限目录，请右键「以管理员身份运行」PowerShell 后再执行。"
    exit 1
}

# Active instance strictly preserved (verified via vswhere & flutter doctor).
$KeepInstanceId = "39af4e41"

$OrphanUninstallKeys = @(
    "0560e953", # Visual Studio Community 2026 18.6.2 (D:\Tool\VisualStudio - empty)
    "7240f273", # Visual Studio Community 2026 18.6.2 (D:\Tool\VisualStudio - empty)
    "10cdd2fa", # Visual Studio Community 2026 18.6.2 (C:\Program Files\Microsoft Visual Studio\18\Community - empty)
    "2c711233", # Visual Studio Professional 2022 17.14.33 (D:\Tool\VisualStudio - empty)
    "74f9f8c1", # Visual Studio Professional 2022 17.14.33 (D:\Tool\VisualStudio - empty)
    "0bce255e", # Duplicate old VS BuildTools 17.14.37
    "2d22cf92", # Duplicate old VS BuildTools 17.14.37
    "45b1afd4", # Duplicate old VS BuildTools 17.14.37
    "9589c535", # Duplicate old VS BuildTools 17.14.33
    "a1ee00c5", # Orphan VS BuildTools 17.14.37 (C:\BuildTools - missing)
    "eae698f4"  # Orphan VS BuildTools 17.14.37 (C:\BuildTools - missing)
)

$UninstallBase = "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"

Write-Host "=== 1. 清理 11 条重复/幽灵 Visual Studio 注册表卸载项（严格保留 $KeepInstanceId） ==="
foreach ($id in $OrphanUninstallKeys) {
    if ($id -eq $KeepInstanceId) { continue }
    $regPath = Join-Path $UninstallBase $id
    if (Test-Path $regPath) {
        $info = Get-ItemProperty $regPath -ErrorAction SilentlyContinue
        $label = "$($info.DisplayName) $($info.DisplayVersion) [$id]"
        if ($PSCmdlet.ShouldProcess($regPath, "Remove orphaned registry key ($label)")) {
            Remove-Item -Path $regPath -Recurse -Force
            Write-Host "  [已删除] $label"
        }
    } else {
        Write-Host "  [已跳过] $id 不存在"
    }
}

Write-Host "`n=== 2. 清理 2 个已确认 0 文件的空残留目录 ==="
$EmptyFolders = @(
    "D:\Tool\VisualStudio",
    "C:\Program Files\Microsoft Visual Studio\18"
)
foreach ($dir in $EmptyFolders) {
    if (Test-Path $dir) {
        $fileCount = (Get-ChildItem $dir -Recurse -Force -File -ErrorAction SilentlyContinue | Measure-Object).Count
        if ($fileCount -eq 0) {
            if ($PSCmdlet.ShouldProcess($dir, "Remove empty leftover VS folder")) {
                Remove-Item -Path $dir -Recurse -Force
                Write-Host "  [已删除空目录] $dir"
            }
        } else {
            Write-Warning "  [跳过非空目录] $dir 含 $fileCount 个文件，未自动删除"
        }
    } else {
        Write-Host "  [已跳过] $dir 不存在"
    }
}

Write-Host "`n=== 3. 校验当前保留的唯一有效 Visual Studio 实例 ==="
$kept = Get-ItemProperty (Join-Path $UninstallBase $KeepInstanceId) -ErrorAction SilentlyContinue
if ($kept) {
    Write-Host "  [保留有效] $($kept.DisplayName) $($kept.DisplayVersion) -> $($kept.InstallLocation)"
} else {
    Write-Warning "未找到 $KeepInstanceId，请检查 Visual Studio Installer。"
}
