<#
.SYNOPSIS
  Builds the Release Native Windows Desktop App (`Biro.exe`, powered by Rust core +
  embedded cinema-server + WebGL 2.0 5-Pass Lossless Purification & 4K Super-Res/MEMC) and
  packages a spotless NSIS installer (`Biro_<version>_x64-setup.exe`) inside
  `dist-release/<full-version>/`.
  Strictly preserves ONLY the clean installer inside `dist-release/<full-version>/`.
.EXAMPLE
  .\scripts\package-windows-installer.ps1 -Version "1.0.15"
#>
param(
    [string]$Version = "1.0.16",
    [string]$WorkRoot = "",
    [switch]$EmitPortablePayload
)

$ErrorActionPreference = "Stop"
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Invalid build version" }
$RepoRoot = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).ProviderPath
$OutVersionDir = Join-Path $RepoRoot "dist-release\$Version"
$InstallerName = "Biro_${Version}_x64-setup.exe"
$InstallerOutPath = Join-Path $OutVersionDir $InstallerName
$IconPath = Join-Path $RepoRoot "assets\icons\biro.ico"

# 1. Locate NSIS makensis.exe
$makensis = @(
    (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source,
    "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe",
    "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
    "$env:ProgramFiles\NSIS\makensis.exe"
) | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1

if (-not $makensis) {
    throw "makensis.exe not found. Please install NSIS or ensure Tauri NSIS cache is present."
}

# 2. Build Release Biro.exe via MSVC toolchain
Write-Host "[1/3] Building Biro.exe (Release, x86_64-pc-windows-msvc)..."
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = Join-Path $RepoRoot "target"
}
Push-Location $RepoRoot
try {
    cargo build --locked --release -p cinema-desktop --bin Biro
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
if (-not $WorkRoot) {
    $WorkRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { Join-Path $RepoRoot ".biro-build-temp" }
}
New-Item -ItemType Directory -Path $WorkRoot -Force | Out-Null
$ResolvedWorkRoot = (Resolve-Path -LiteralPath $WorkRoot).ProviderPath
$UniqueName = "biro-nsis-$Version-$([Guid]::NewGuid().ToString('N'))"
$TempBuildDir = Join-Path $ResolvedWorkRoot $UniqueName
$StageDir = Join-Path $TempBuildDir "payload"
if (Test-Path -LiteralPath $TempBuildDir) { throw "Unexpected installer temp collision" }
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
# Optional artifact-only QA payload. Exact staged installer input before
# NSIS, with no installed user profile, and without running the installer.
if ($EmitPortablePayload) {
    $PortableName = "Biro_${Version}_x64-portable-test.zip"
    $PortablePath = Join-Path $OutVersionDir $PortableName
    $PortableTemp = Join-Path $TempBuildDir $PortableName
    $StageRoot = (Resolve-Path -LiteralPath $StageDir).ProviderPath.TrimEnd('\')
    $Files = @(Get-ChildItem -LiteralPath $StageRoot -File -Recurse | Sort-Object FullName)
    if ($Files.Count -lt 4) { throw "Unexpectedly empty portable payload" }
    $Rows = @($Files | ForEach-Object {
        $FullName = $_.FullName
        if (-not $FullName.StartsWith("$StageRoot\",[StringComparison]::OrdinalIgnoreCase)) { throw "Unexpected portable item path" }
        $Rel = $FullName.Substring($StageRoot.Length+1).Replace('\','/')
        if ($Rel -ne 'Biro.exe' -and -not $Rel.StartsWith('web/') -and -not $Rel.StartsWith('assets/shaders/')) { throw "Unexpected portable item $Rel" }
        [ordered]@{ path=$Rel; bytes=$_.Length; sha256=(Get-FileHash -LiteralPath $FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
    })
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($StageRoot,$PortableTemp,[IO.Compression.CompressionLevel]::Optimal,$false)
    $Meta = [ordered]@{ version=$Version; purpose="same staged installer payload; QA only"; artifact=$PortableName; sha256=(Get-FileHash -LiteralPath $PortableTemp -Algorithm SHA256).Hash.ToLowerInvariant(); files=$Rows }
    Move-Item -LiteralPath $PortableTemp -Destination $PortablePath -Force
    [IO.File]::WriteAllText((Join-Path $OutVersionDir "Biro_${Version}_x64-portable-test.manifest.json"),($Meta | ConvertTo-Json -Depth 5),(New-Object Text.UTF8Encoding($false)))
}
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

Move-Item -LiteralPath $TempOutInstaller -Destination $InstallerOutPath -Force
# Only remove our newly allocated temporary child after verifying its resolved parent and name.
if (Test-Path -LiteralPath $TempBuildDir) {
    $ResolvedTemp = (Resolve-Path -LiteralPath $TempBuildDir).ProviderPath
    if ((Split-Path -Parent $ResolvedTemp) -eq $ResolvedWorkRoot -and (Split-Path -Leaf $ResolvedTemp) -eq $UniqueName) {
        Remove-Item -LiteralPath $ResolvedTemp -Recurse -Force
    } else { throw "Refusing to clean unexpected NSIS staging path" }
}
# Leave all unrelated prior artifacts/data intact. Upload workflow selects the exact installer path.

$artifact = Get-Item $InstallerOutPath
Write-Host ""
Write-Host "Build complete:"
Write-Host "  Version:   $Version"
Write-Host "  Platform:  Windows x64"
Write-Host "  Installer: $($artifact.FullName) ($([math]::Round($artifact.Length / 1MB, 2)) MB)"
