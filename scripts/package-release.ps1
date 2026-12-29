# Vinyl Studio One-Click Portable Release Packager (Windows PowerShell 5.1 & PowerShell 7+)
param(
    [string]$Tag = ""
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Write-Utf8Lf([string]$Path, [string]$Content) {
    $lf = $Content.Replace("`r`n", "`n").Replace("`r", "`n")
    [System.IO.File]::WriteAllText($Path, $lf, $Utf8NoBom)
}

$Root = Split-Path -Parent $PSScriptRoot
$ReleaseRoot = Join-Path $Root "release"
$StagingDir = Join-Path $ReleaseRoot "_staging"
$OutDir = Join-Path $ReleaseRoot "VinylStudio"

if ([string]::IsNullOrWhiteSpace($Tag)) {
    $cargoToml = Get-Content (Join-Path $Root "crates\vinyl-widget\Cargo.toml") -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Tag = "v$($Matches[1])"
    } else {
        throw "Could not determine version from crates/vinyl-widget/Cargo.toml"
    }
}
$Version = $Tag.TrimStart("v")

Write-Host "[package] 1/5 Building Web Studio dist..." -ForegroundColor Cyan
Set-Location $Root
pnpm build
if ($LASTEXITCODE -ne 0) { throw "pnpm build failed (exit $LASTEXITCODE)" }

Write-Host "[package] 2/5 Building vinyl-studio-host (embedding dist)..." -ForegroundColor Cyan
Set-Location (Join-Path $Root "crates\vinyl-studio-host")
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "vinyl-studio-host build failed (exit $LASTEXITCODE)" }

Write-Host "[package] 3/5 Building vinyl-widget..." -ForegroundColor Cyan
Set-Location (Join-Path $Root "crates\vinyl-widget")
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "vinyl-widget build failed (exit $LASTEXITCODE)" }

Write-Host "[package] 4/5 Staging portable release ($Tag)..." -ForegroundColor Cyan
New-Item -ItemType Directory -Path $ReleaseRoot -Force | Out-Null
if (Test-Path $StagingDir) {
    Remove-Item $StagingDir -Recurse -Force
}
New-Item -ItemType Directory -Path $StagingDir -Force | Out-Null

$WidgetExe = Join-Path $Root "crates\vinyl-widget\target\release\vinyl-widget.exe"
$StudioExe = Join-Path $Root "crates\vinyl-studio-host\target\release\vinyl-studio-host.exe"
$LicenseFile = Join-Path $Root "LICENSE"
Copy-Item $WidgetExe (Join-Path $StagingDir "vinyl-widget.exe") -Force
Copy-Item $StudioExe (Join-Path $StagingDir "vinyl-studio-host.exe") -Force
if (Test-Path $LicenseFile) {
    Copy-Item $LicenseFile (Join-Path $StagingDir "LICENSE") -Force
}

$Readme = @"
Vinyl Studio - Portable Desktop Release ($Tag)
==============================================

Files:
  vinyl-widget.exe       Native Rust + wgpu + DirectComposition vinyl widget (0 WebView2 DLLs)
  vinyl-studio-host.exe  On-demand WebView2 Studio UI host (UI assets embedded; no dist/ folder needed)
  LICENSE                MIT License

Usage:
  1. Double-click vinyl-widget.exe to place the vinyl widget on your desktop.
  2. Drag to move; double-click or right-click to play/pause, switch finish/plinth/speed/size.
  3. Hover + Ctrl+Wheel adjusts widget size (160-520 px logical).
  4. Right-click -> "Appearance Studio..." launches the muted appearance preview window (closing it exits WebView2 completely).
  5. Right-click -> "Start with Windows" toggles opt-in startup via HKCU\...\Run.
  6. Right-click -> "Lock Click-Through" locks mouse pass-through; unlock from the system tray icon.

Portable Mode (optional):
  Create an empty file named portable.flag next to vinyl-widget.exe.
  Both executables will store settings and WebView2 cache inside .\data\ instead of %LOCALAPPDATA%\VinylStudio\.

Requirements:
  - Windows 10/11 (x64) with DirectX 12 support
  - Microsoft Edge WebView2 Runtime (only needed when opening "Appearance Studio...")
"@
Write-Utf8Lf (Join-Path $StagingDir "README.txt") ($Readme + "`n")

# Guard against deleting sibling files when an instance in release\VinylStudio is running.
$locked = Get-Process vinyl-widget, vinyl-studio-host -ErrorAction SilentlyContinue | Where-Object {
    $_.Path -and ($_.Path -like "$OutDir\*")
}
if ($locked) {
    $pids = ($locked | ForEach-Object { "$($_.Name) ($($_.Id))" }) -join ", "
    Remove-Item $StagingDir -Recurse -Force -ErrorAction SilentlyContinue
    throw "Existing release instance is running: $pids. Exit it first before packaging."
}

if (Test-Path $OutDir) {
    Remove-Item $OutDir -Recurse -Force
}
Move-Item -Path $StagingDir -Destination $OutDir

Write-Host "[package] 5/5 Creating portable zip, SHA256SUMS.txt, and Scoop manifest..." -ForegroundColor Cyan
$ZipName = "VinylStudio-$Tag-win64-portable.zip"
$ZipPath = Join-Path $ReleaseRoot $ZipName
if (Test-Path $ZipPath) {
    Remove-Item $ZipPath -Force
}
Compress-Archive -Path (Join-Path $OutDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal

$ZipHash = (Get-FileHash $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
$WidgetHash = (Get-FileHash (Join-Path $OutDir "vinyl-widget.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
$StudioHash = (Get-FileHash (Join-Path $OutDir "vinyl-studio-host.exe") -Algorithm SHA256).Hash.ToLowerInvariant()

$SumsPath = Join-Path $ReleaseRoot "SHA256SUMS.txt"
$SumsText = "$ZipHash  $ZipName`n$WidgetHash  vinyl-widget.exe`n$StudioHash  vinyl-studio-host.exe`n"
Write-Utf8Lf $SumsPath $SumsText

$ScoopTplPath = Join-Path $Root "packaging\scoop\vinyl-studio.template.json"
$ScoopOutPath = Join-Path $ReleaseRoot "vinyl-studio.json"
if (Test-Path $ScoopTplPath) {
    $tpl = Get-Content $ScoopTplPath -Raw
    $rendered = $tpl.Replace("{{VERSION}}", $Version).Replace("{{TAG}}", $Tag).Replace("{{ZIP_SHA256}}", $ZipHash)
    Write-Utf8Lf $ScoopOutPath $rendered
}

Write-Host "`n[package] DONE -> $OutDir" -ForegroundColor Green
Get-ChildItem $OutDir -File | ForEach-Object {
    $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host ("  {0,-24} {1,10:N0} B   SHA256={2}" -f $_.Name, $_.Length, $hash)
}
Write-Host ("  {0,-36} {1,10:N0} B" -f $ZipName, (Get-Item $ZipPath).Length)
Write-Host "  SHA256SUMS.txt written -> $SumsPath"
if (Test-Path $ScoopOutPath) {
    Write-Host "  vinyl-studio.json written -> $ScoopOutPath"
}
