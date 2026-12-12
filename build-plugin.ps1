# Build script for Lamzu Stream Deck Plugin
# Usage: .\build-plugin.ps1 [-Debug]
#
# Builds with the size-optimised `plugin` profile (see Cargo.toml) by default.
# Debug builds panic on integer overflow and are much larger, so only use -Debug
# when you are actively debugging the plugin.
#
# The plugin is a thin client of the lamzuctl agent: it needs lamzud installed
# and does not bundle it.

param(
    [switch]$Debug
)

$ErrorActionPreference = "Stop"

# Run from the workspace root regardless of the caller's directory
Set-Location $PSScriptRoot

# Stream Deck manifest, icons and property inspector
$assetsDir = "crates/lamzu-streamdeck/assets"

Write-Host "Building Lamzu Stream Deck Plugin..." -ForegroundColor Cyan

# Build the binary
$buildArgs = @("build", "-p", "lamzu-streamdeck")
if ($Debug) {
    $targetDir = "target/debug"
} else {
    $buildArgs += @("--profile", "plugin")
    $targetDir = "target/plugin"
}

if ($env:CARGO_TARGET_DIR) {
    $targetDir = Join-Path $env:CARGO_TARGET_DIR (Split-Path -Leaf $targetDir)
}

Write-Host "Running: cargo $($buildArgs -join ' ')" -ForegroundColor Yellow
# cargo reports progress on stderr. Under Windows PowerShell 5.1 with
# $ErrorActionPreference = "Stop" (and stderr redirected, as in CI) each of
# those lines becomes a terminating error, so relax it for the call and
# judge by the exit code alone.
$ErrorActionPreference = "Continue"
cargo @buildArgs
$cargoExit = $LASTEXITCODE
$ErrorActionPreference = "Stop"
if ($cargoExit -ne 0) {
    Write-Host "Build failed!" -ForegroundColor Red
    exit 1
}

# Create plugin directory
$pluginDir = "io.github.denzonl.lamzuctl.sdPlugin"
Write-Host "Creating plugin directory: $pluginDir" -ForegroundColor Yellow

if (Test-Path $pluginDir) {
    Remove-Item -Recurse -Force $pluginDir
}

New-Item -ItemType Directory -Force -Path $pluginDir | Out-Null
New-Item -ItemType Directory -Force -Path "$pluginDir/bin" | Out-Null
New-Item -ItemType Directory -Force -Path "$pluginDir/icons" | Out-Null
New-Item -ItemType Directory -Force -Path "$pluginDir/property-inspector" | Out-Null

# Copy binary
Write-Host "Copying binary..." -ForegroundColor Yellow
Copy-Item "$targetDir/lamzu-streamdeck.exe" "$pluginDir/bin/"

# Copy manifest
Write-Host "Copying manifest and resources..." -ForegroundColor Yellow
Copy-Item "$assetsDir/manifest.json" "$pluginDir/"

# Copy icons (if they exist)
if (Test-Path "$assetsDir/icons/*") {
    Copy-Item "$assetsDir/icons/*" "$pluginDir/icons/"
}

# Copy property inspector
Copy-Item "$assetsDir/property-inspector/*" "$pluginDir/property-inspector/"

Write-Host ""
Write-Host "Plugin built successfully!" -ForegroundColor Green
Write-Host ""
Write-Host "To install:" -ForegroundColor Cyan
Write-Host "  1. Close Stream Deck application"
Write-Host "  2. Copy '$pluginDir' to:"
Write-Host "     %APPDATA%\Elgato\StreamDeck\Plugins\"
Write-Host "  3. Start Stream Deck application"
Write-Host "  The plugin requires the lamzuctl agent (lamzud) to be installed."
Write-Host ""

# Optionally create .streamDeckPlugin package
$zipName = "io.github.denzonl.lamzuctl.zip"
$packageName = "io.github.denzonl.lamzuctl.streamDeckPlugin"

if (Test-Path $zipName) { Remove-Item $zipName }
if (Test-Path $packageName) { Remove-Item $packageName }

Write-Host "Creating .streamDeckPlugin package..." -ForegroundColor Yellow
# A zip with the .sdPlugin folder at its root, built entry by entry so the
# separators are '/' on every PowerShell version (Compress-Archive on 5.1
# can't be relied on for that).
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$base = (Resolve-Path $pluginDir).Path
$zip = [System.IO.Compression.ZipFile]::Open((Join-Path $PSScriptRoot $zipName), [System.IO.Compression.ZipArchiveMode]::Create)
try {
    Get-ChildItem -LiteralPath $base -Recurse -File | ForEach-Object {
        $entry = "$pluginDir/" + $_.FullName.Substring($base.Length + 1).Replace('\', '/')
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $zip, $_.FullName, $entry, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
    }
} finally {
    $zip.Dispose()
}
Rename-Item $zipName $packageName

Write-Host ""
Write-Host "Package created: $packageName" -ForegroundColor Green
Write-Host "Double-click to install via Stream Deck installer."
