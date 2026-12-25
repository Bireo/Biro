<#
.SYNOPSIS
  Checks Visual Studio Desktop C++ workload (required by Flutter Windows builds)
  and launches the Personal Cinema Windows desktop app wired to Rust core_bridge.dll.
.EXAMPLE
  .\scripts\run-windows-app.ps1
  .\scripts\run-windows-app.ps1 -InstallVsBuildTools
#>
param(
    [switch]$InstallVsBuildTools
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$env:PATH = "D:\Tool\flutter\bin;$env:PATH"

if ($InstallVsBuildTools) {
    Write-Host "Installing Visual Studio 2022 Build Tools (Desktop development with C++) via winget (requires UAC)..."
    winget install Microsoft.VisualStudio.2022.BuildTools `
        --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
    exit $LASTEXITCODE
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$hasVs = (Test-Path $vswhere) -and ((& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Out-String).Trim().Length -gt 0)
if (-not $hasVs) {
    Write-Warning "Visual Studio 'Desktop development with C++' workload is not installed yet."
    Write-Host "Run once in an Administrator PowerShell:"
    Write-Host "  .\scripts\run-windows-app.ps1 -InstallVsBuildTools"
    exit 2
}

# Ensure latest Rust core_bridge.dll is compiled.
& "$RepoRoot\scripts\run-dev.ps1" build-dll

Push-Location "$RepoRoot\apps\cinema_app"
try {
    flutter pub get
    flutter run -d windows
} finally {
    Pop-Location
}
