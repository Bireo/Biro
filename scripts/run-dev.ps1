<#
.SYNOPSIS
  Local Windows build & test wrapper for Personal Cinema Rust Workspace.
  Uses ASCII target directory + local MinGW/UCRT toolchain cleanly.
.EXAMPLE
  .\scripts\run-dev.ps1 test
  .\scripts\run-dev.ps1 probe
  .\scripts\run-dev.ps1 scan "D:\Movies"
#>
param(
    [Parameter(Position = 0)]
    [ValidateSet("test", "probe", "scan", "check", "build-dll")]
    [string]$Action = "test",
    [Parameter(Position = 1)]
    [string]$Arg = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot

if (Test-Path "D:\Tool\binutils\mingw64\bin") {
    $env:PATH = "D:\Tool\binutils\mingw64\bin;$env:PATH"
}
if (Test-Path "D:\Tool\Windhawk\Compiler\bin") {
    $env:PATH = "D:\Tool\Windhawk\Compiler\bin;$env:PATH"
}
if (Test-Path "D:\Tool\Windhawk\Compiler\include") {
    $env:C_INCLUDE_PATH = "D:\Tool\Windhawk\Compiler\include"
}
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = "E:\AI\cinema-target"
}

$toolchain = if ((rustup toolchain list) -match "^gnu-d") { "+gnu-d" } else { "" }

Push-Location $RepoRoot
try {
    switch ($Action) {
        "test"      { & cargo $toolchain test --workspace }
        "check"     { & cargo $toolchain check --workspace }
        "build-dll" { & cargo $toolchain build --release -p core-bridge --lib }
        "probe"     { & cargo $toolchain run -p core-bridge --bin cinema-cli -- probe }
        "scan"  {
            if (-not $Arg) { throw "Please pass a directory path: .\scripts\run-dev.ps1 scan <dir>" }
            & cargo $toolchain run -p core-bridge --bin cinema-cli -- scan $Arg
        }
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}
