<#
.SYNOPSIS
    Build Tom (static CRT release binary) and compile the Inno Setup installer.
#>
[CmdletBinding()]
param(
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    # Read version directly from Cargo.toml
    $cargoToml = Get-Content -Raw -Path (Join-Path $RepoRoot "Cargo.toml")
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "Could not parse version from Cargo.toml"
    }
    Write-Host "==> Building Tom v$Version (static CRT, release)..." -ForegroundColor Cyan

    # Stop any running tom.exe gracefully (restoring system cursors & tray icon)
    # so the linker can overwrite target\release\tom.exe.
    $running = @(Get-Process -Name tom -ErrorAction SilentlyContinue)
    if ($running.Count -gt 0) {
        Write-Host "    Stopping running tom.exe gracefully..." -ForegroundColor DarkGray
        if (-not ("TomWin32Close" -as [type])) {
            Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class TomWin32Close {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowW(string lpClassName, string lpWindowName);
    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
}
"@
        }
        $WM_CLOSE = [uint32]0x0010
        $hwnd = [TomWin32Close]::FindWindowW("TomControllerWindowClass", $null)
        if ($hwnd -ne [IntPtr]::Zero) {
            [void][TomWin32Close]::PostMessageW($hwnd, $WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            for ($i = 0; $i -lt 25; $i++) {
                Start-Sleep -Milliseconds 100
                if (-not (Get-Process -Name tom -ErrorAction SilentlyContinue)) {
                    break
                }
            }
        }
        $stillRunning = @(Get-Process -Name tom -ErrorAction SilentlyContinue)
        if ($stillRunning.Count -gt 0) {
            Write-Host "    tom.exe did not exit in time; forcing termination..." -ForegroundColor Yellow
            $stillRunning | Stop-Process -Force
            Start-Sleep -Milliseconds 300
        }
    }

    if (-not $SkipTests) {
        cargo test
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
    }

    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }

    $exePath = Join-Path $RepoRoot "target\release\tom.exe"
    $exeKB = [math]::Round((Get-Item $exePath).Length / 1KB, 1)
    Write-Host "    Built $exePath ($exeKB KB)" -ForegroundColor Green

    # Locate Inno Setup compiler (ISCC.exe)
    $isccCandidates = @(
        @(
            (Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source),
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe",
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
        ) | Where-Object { $_ -and (Test-Path $_) }
    )

    if ($isccCandidates.Count -eq 0) {
        Write-Host ""
        Write-Host "Inno Setup 6 (ISCC.exe) not found on this machine." -ForegroundColor Yellow
        Write-Host "Install it with one command, then re-run this script:" -ForegroundColor Yellow
        Write-Host "    winget install JRSoftware.InnoSetup" -ForegroundColor White
        exit 2
    }

    $iscc = $isccCandidates[0]
    $issPath = Join-Path $RepoRoot "installer\tom.iss"
    New-Item -ItemType Directory -Force -Path (Join-Path $RepoRoot "dist") | Out-Null

    Write-Host "==> Compiling Inno Setup installer via $iscc..." -ForegroundColor Cyan
    & $iscc "/DMyAppVersion=$Version" $issPath
    if ($LASTEXITCODE -ne 0) { throw "ISCC.exe failed with exit code $LASTEXITCODE" }

    $setupExe = Join-Path $RepoRoot "dist\Tom-Setup-$Version-x64.exe"
    $setupKB = [math]::Round((Get-Item $setupExe).Length / 1KB, 1)
    $hash = (Get-FileHash -Path $setupExe -Algorithm SHA256).Hash

    Write-Host ""
    Write-Host "==> Packaging complete!" -ForegroundColor Green
    Write-Host "    Installer : $setupExe ($setupKB KB)"
    Write-Host "    SHA256    : $hash"
}
finally {
    Pop-Location
}
