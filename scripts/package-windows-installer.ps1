<#
.SYNOPSIS
  Builds the Release Native Windows Desktop App (`Biro.exe`, powered by Rust core +
  embedded cinema-server + WebGL 2.0 5-Pass Lossless Purification & 4K Super-Res/MEMC) and
  packages a spotless NSIS installer (`Biro_<version>_x64-setup.exe`) inside
  `dist-release/<full-version>/`.
  Strictly preserves ONLY the clean installer inside `dist-release/<full-version>/`.
.EXAMPLE
  .\scripts\package-windows-installer.ps1 -Version "1.0.12"
#>
param(
    [string]$Version = "1.0.12"
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$OutVersionDir = Join-Path $RepoRoot "dist-release\$Version"
$InstallerName = "Biro_${Version}_x64-setup.exe"
$InstallerOutPath = Join-Path $OutVersionDir $InstallerName
$IconPath = Join-Path $RepoRoot "assets\icons\biro.ico"

# 1. Locate NSIS makensis.exe
$makensis = @(
    "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe",
    "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
    "$env:ProgramFiles\NSIS\makensis.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $makensis) {
    throw "makensis.exe not found. Please install NSIS or ensure Tauri NSIS cache is present."
}

# 2. Build Release Biro.exe via MSVC toolchain
Write-Host "[1/3] Building Biro.exe (Release, x86_64-pc-windows-msvc)..."
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = "E:\AI\cinema-target-msvc"
}
Push-Location $RepoRoot
try {
    cargo build --release -p cinema-desktop --bin Biro
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}

$ExePath = Join-Path $env:CARGO_TARGET_DIR "release\Biro.exe"
if (-not (Test-Path $ExePath)) {
    throw "Biro.exe not found at $ExePath"
}

# 3. Stage clean application payload strictly inside a pure-ASCII temp dir
Write-Host "[2/3] Staging clean Windows application bundle..."
$TempBuildDir = "E:\AI\biro-nsis-tmp-$Version"
$StageDir = Join-Path $TempBuildDir "payload"
if (Test-Path $TempBuildDir) {
    Remove-Item $TempBuildDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "web") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "assets\shaders") | Out-Null

Copy-Item $ExePath (Join-Path $StageDir "Biro.exe") -Force
Copy-Item (Join-Path $RepoRoot "apps\cinema_web\*") (Join-Path $StageDir "web") -Recurse -Force
Copy-Item (Join-Path $RepoRoot "assets\shaders\*.glsl") (Join-Path $StageDir "assets\shaders") -Force

$StageIconPath = Join-Path $TempBuildDir "biro.ico"
if (Test-Path $IconPath) {
    Copy-Item $IconPath $StageIconPath -Force
}
$TempOutInstaller = Join-Path $TempBuildDir $InstallerName

# 4. Package spotless NSIS installer (*-setup.exe)
Write-Host "[3/3] Packaging $InstallerName via NSIS..."
New-Item -ItemType Directory -Force -Path $OutVersionDir | Out-Null
$NsiPath = Join-Path $TempBuildDir "installer.nsi"
$iconDefines = if (Test-Path $StageIconPath) {
@"
!define MUI_ICON "$StageIconPath"
!define MUI_UNICON "$StageIconPath"
"@
} else { "" }

$nsiContent = @"
Unicode true
!include "MUI2.nsh"

Name "Biro $Version"
OutFile "$TempOutInstaller"
InstallDir "`$LOCALAPPDATA\Programs\Biro"
InstallDirRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show

$iconDefines
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "`$INSTDIR\Biro.exe"
!define MUI_FINISHPAGE_RUN_TEXT "立即启动 Biro"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Section "Install"
  nsExec::ExecToStack 'taskkill /F /IM Biro.exe'
  Pop `$0
  Pop `$1
  nsExec::ExecToStack 'taskkill /F /IM Vela.exe'
  Pop `$0
  Pop `$1
  nsExec::ExecToStack 'taskkill /F /IM PersonalCinema.exe'
  Pop `$0
  Pop `$1

  SetOutPath "`$INSTDIR"
  File /r "$StageDir\*.*"

  ; Clear transient WebView2 GPU/Shader caches on upgrade (preserves cinema.db & user localStorage)
  RMDir /r "`$LOCALAPPDATA\Biro\webview2\EBWebView\ShaderCache"
  RMDir /r "`$LOCALAPPDATA\Biro\webview2\EBWebView\GrShaderCache"
  RMDir /r "`$LOCALAPPDATA\Biro\webview2\EBWebView\GPUPersistentCache"
  RMDir /r "`$LOCALAPPDATA\Biro\webview2\EBWebView\Default\Cache"

  ; Remove legacy old-name shortcuts cleanly if upgrading
  Delete "`$DESKTOP\Personal Cinema.lnk"
  Delete "`$DESKTOP\曜影.lnk"
  RMDir /r "`$SMPROGRAMS\Personal Cinema"
  RMDir /r "`$SMPROGRAMS\曜影"

  CreateDirectory "`$SMPROGRAMS\Biro"
  CreateShortcut "`$SMPROGRAMS\Biro\Biro.lnk" "`$INSTDIR\Biro.exe" "" "`$INSTDIR\Biro.exe" 0
  CreateShortcut "`$SMPROGRAMS\Biro\卸载 Biro.lnk" "`$INSTDIR\Uninstall.exe"
  CreateShortcut "`$DESKTOP\Biro.lnk" "`$INSTDIR\Biro.exe" "" "`$INSTDIR\Biro.exe" 0

  WriteUninstaller "`$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "DisplayName" "Biro"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "DisplayVersion" "$Version"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "Publisher" "Biro"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "DisplayIcon" "`$INSTDIR\Biro.exe,0"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "InstallLocation" "`$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "UninstallString" '"`$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro" "NoRepair" 1

  IfSilent 0 +2
    Exec '"`$INSTDIR\Biro.exe"'
SectionEnd

Section "Uninstall"
  nsExec::ExecToStack 'taskkill /F /IM Biro.exe'
  Pop `$0
  Pop `$1

  Delete "`$DESKTOP\Biro.lnk"
  RMDir /r "`$SMPROGRAMS\Biro"
  RMDir /r "`$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Biro"
SectionEnd
"@

[System.IO.File]::WriteAllText($NsiPath, $nsiContent, (New-Object System.Text.UTF8Encoding($true)))
& $makensis /INPUTCHARSET UTF8 $NsiPath
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Move-Item -Path $TempOutInstaller -Destination $InstallerOutPath -Force
Remove-Item $TempBuildDir -Recurse -Force -ErrorAction SilentlyContinue

# Strictly retain ONLY clean installers inside dist-release/<version>/
Get-ChildItem $OutVersionDir -Force | Where-Object {
    $_.Name -notmatch '(-setup\.exe|\.msi|\.apk|\.ipa)$'
} | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue

$artifact = Get-Item $InstallerOutPath
Write-Host ""
Write-Host "Build complete:"
Write-Host "  Version:   $Version"
Write-Host "  Platform:  Windows x64"
Write-Host "  Installer: $($artifact.FullName) ($([math]::Round($artifact.Length / 1MB, 2)) MB)"
