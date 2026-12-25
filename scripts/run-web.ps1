<#
.SYNOPSIS
  Builds (if needed) and starts the Personal Cinema Rust Web Server on http://127.0.0.1:8787
  and opens it in your default browser.
#>
param(
    [int]$Port = 8787,
    [switch]$Rebuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$BinPath = "E:\AI\cinema-target\debug\cinema-server.exe"

if ($Rebuild -or -not (Test-Path $BinPath)) {
    if (Test-Path "D:\Tool\binutils\mingw64\bin") { $env:PATH = "D:\Tool\binutils\mingw64\bin;$env:PATH" }
    if (Test-Path "D:\Tool\Windhawk\Compiler\bin") { $env:PATH = "D:\Tool\Windhawk\Compiler\bin;$env:PATH" }
    if (Test-Path "D:\Tool\Windhawk\Compiler\include") { $env:C_INCLUDE_PATH = "D:\Tool\Windhawk\Compiler\include" }
    $env:CARGO_TARGET_DIR = "E:\AI\cinema-target"
    Push-Location $RepoRoot
    try {
        cargo +gnu-d build -p cinema-server
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
}

$env:CINEMA_PORT = "$Port"
$env:CINEMA_WEB_ROOT = Join-Path $RepoRoot "apps\cinema_web"
Write-Host "Starting Personal Cinema Web at http://127.0.0.1:$Port ..."
Start-Process "http://127.0.0.1:$Port"
& $BinPath
