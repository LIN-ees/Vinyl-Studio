# Vinyl Studio One-Click Portable Release Packager (Windows PowerShell 5.1)
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$OutDir = Join-Path $Root "release\VinylStudio"

Write-Host "[package] 1/4 Building Web Studio dist..." -ForegroundColor Cyan
Set-Location $Root
pnpm build
if ($LASTEXITCODE -ne 0) { throw "pnpm build failed (exit $LASTEXITCODE)" }

Write-Host "[package] 2/4 Building vinyl-studio-host (embedding dist)..." -ForegroundColor Cyan
Set-Location (Join-Path $Root "crates\vinyl-studio-host")
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "vinyl-studio-host build failed (exit $LASTEXITCODE)" }

Write-Host "[package] 3/4 Building vinyl-widget..." -ForegroundColor Cyan
Set-Location (Join-Path $Root "crates\vinyl-widget")
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "vinyl-widget build failed (exit $LASTEXITCODE)" }

Write-Host "[package] 4/4 Assembling clean release folder: $OutDir" -ForegroundColor Cyan
if (Test-Path $OutDir) {
    Remove-Item $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

$WidgetExe = Join-Path $Root "crates\vinyl-widget\target\release\vinyl-widget.exe"
$StudioExe = Join-Path $Root "crates\vinyl-studio-host\target\release\vinyl-studio-host.exe"
Copy-Item $WidgetExe (Join-Path $OutDir "vinyl-widget.exe") -Force
Copy-Item $StudioExe (Join-Path $OutDir "vinyl-studio-host.exe") -Force

$Readme = @"
Vinyl Studio — Portable Desktop Release
=======================================

Files:
  vinyl-widget.exe       Native Rust + wgpu + DirectComposition vinyl widget (0 WebView2 DLLs)
  vinyl-studio-host.exe  On-demand WebView2 Studio UI host (UI assets embedded; no dist/ folder needed)

Usage:
  1. Double-click vinyl-widget.exe to place the vinyl widget on your desktop.
  2. Drag to move; double-click or right-click to play/pause, switch finish/plinth/speed/size.
  3. Hover + Ctrl+Wheel adjusts widget size (160-520 px logical).
  4. Right-click -> "Appearance Studio..." launches the muted appearance preview window (closing it exits WebView2 completely).
  5. Right-click -> "Start with Windows" toggles opt-in startup via HKCU\...\Run.
  6. Right-click -> "Lock Click-Through" locks mouse pass-through; unlock from the system tray icon.

Portable Mode (optional):
  Create an empty file named `portable.flag` next to vinyl-widget.exe.
  Both executables will store settings and WebView2 cache inside .\data\ instead of %LOCALAPPDATA%\VinylStudio\.

Requirements:
  - Windows 10/11 (x64) with DirectX 12 support
  - Microsoft Edge WebView2 Runtime (only needed when opening "Open Studio...")
"@
Set-Content -Path (Join-Path $OutDir "README.txt") -Value $Readme -Encoding UTF8

Write-Host "`n[package] DONE -> $OutDir" -ForegroundColor Green
Get-ChildItem $OutDir -File | ForEach-Object {
    $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
    Write-Host ("  {0,-24} {1,10:N0} B   SHA256={2}" -f $_.Name, $_.Length, $hash)
}
