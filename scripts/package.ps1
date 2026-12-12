# Builds the Windows release artifacts into dist\ (SPEC §15 M6).
#
# Usage, from anywhere (PowerShell 7 or Windows PowerShell 5.1):
#   .\scripts\package.ps1
#
# Writes, with <version> = [workspace.package] version in Cargo.toml:
#   dist\lamzuctl-<version>-setup.exe                   per-user NSIS installer
#   dist\lamzuctl-<version>-windows-x64.zip             portable: the three exes, README.txt, LICENSE.txt
#   dist\lamzuctl-streamdeck-<version>.streamDeckPlugin Stream Deck plugin (build-plugin.ps1)
#   dist\SHA256SUMS.txt                                 "<sha256 hex>  <file name>" per artifact
#
# The release workflow calls this script; keep those names stable. Exits non-zero on
# any failure. Needs only Rust; cargo-packager (pinned below) is installed if missing,
# and it downloads its own NSIS toolchain on first use. The installer is unsigned.
#
# Installer sources: packaging\windows\installer.nsi (a cargo-packager NSIS template)
# and packaging\windows\installer-helper.ps1 (stop the agent, edit PATH).

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

$CargoPackagerVersion = '0.11.8'
$Root = Split-Path -Parent $PSScriptRoot
$PackagingDir = Join-Path $Root 'packaging\windows'
$Dist = Join-Path $Root 'dist'

# Run a native command. Its stderr is passed through untouched (cargo reports progress
# there, and Windows PowerShell 5.1 would otherwise turn it into errors under
# $ErrorActionPreference = 'Stop'); only the exit code decides success.
function Invoke-Native {
    param([string]$Exe, [string[]]$Arguments)
    Write-Host "> $Exe $($Arguments -join ' ')" -ForegroundColor Yellow
    $saved = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Exe @Arguments
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $saved
    }
    if ($code -ne 0) { throw "$Exe exited with code $code" }
}

# Capture a native command's stdout (stderr passes through).
function Get-NativeOutput {
    param([string]$Exe, [string[]]$Arguments)
    $saved = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $out = & $Exe @Arguments
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $saved
    }
    if ($code -ne 0) { throw "$Exe exited with code $code" }
    return ($out -join "`n")
}

# Zip with '/' entry separators on every PowerShell (5.1's Compress-Archive can't be
# trusted to). $Entries maps entry name -> source file.
function New-Zip {
    param([string]$Path, [System.Collections.IDictionary]$Entries)
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Force }
    $zip = [System.IO.Compression.ZipFile]::Open($Path, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($name in $Entries.Keys) {
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $zip, [string]$Entries[$name], ($name -replace '\\', '/'),
                [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
        }
    } finally {
        $zip.Dispose()
    }
}

function Write-Utf8NoBom([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding $false))
}

try {
    Set-Location $Root

    # --- Version -------------------------------------------------------------------
    $cargoToml = Get-Content -Raw -LiteralPath (Join-Path $Root 'Cargo.toml')
    $m = [regex]::Match($cargoToml, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { throw 'cannot find [workspace.package] version in Cargo.toml' }
    $Version = $m.Groups[1].Value
    # Four numbers for the installer's Windows version resource.
    $nums = @([regex]::Match($Version, '^(\d+)\.(\d+)\.(\d+)').Groups | Select-Object -Skip 1 | ForEach-Object { $_.Value })
    if ($nums.Count -ne 3 -or -not $nums[0]) { throw "version '$Version' is not semver" }
    $FileVersion = "$($nums[0]).$($nums[1]).$($nums[2]).0"
    Write-Host "lamzuctl $Version" -ForegroundColor Cyan

    # --- Tools ---------------------------------------------------------------------
    $packagerOk = $false
    if (Get-Command cargo-packager -ErrorAction SilentlyContinue) {
        $v = Get-NativeOutput 'cargo-packager' @('--version')
        $packagerOk = $v -match [regex]::Escape($CargoPackagerVersion)
    }
    if (-not $packagerOk) {
        Invoke-Native 'cargo' @('install', 'cargo-packager', '--version', $CargoPackagerVersion, '--locked', '--force')
    }

    # --- Build ---------------------------------------------------------------------
    Invoke-Native 'cargo' @('build', '--release', '--locked', '-p', 'lamzud', '-p', 'lamzu-app', '-p', 'lamzuctl')
    $meta = Get-NativeOutput 'cargo' @('metadata', '--format-version', '1', '--no-deps') | ConvertFrom-Json
    $TargetDir = $meta.target_directory
    $Release = Join-Path $TargetDir 'release'
    foreach ($exe in 'lamzud.exe', 'lamzu-app.exe', 'lamzuctl.exe') {
        if (-not (Test-Path -LiteralPath (Join-Path $Release $exe))) { throw "missing $Release\$exe" }
    }

    & (Join-Path $Root 'build-plugin.ps1')
    if ($LASTEXITCODE -ne 0) { throw "build-plugin.ps1 exited with code $LASTEXITCODE" }
    $plugin = Join-Path $Root 'io.github.denzonl.lamzuctl.streamDeckPlugin'
    if (-not (Test-Path -LiteralPath $plugin)) { throw "build-plugin.ps1 did not produce $plugin" }

    if (Test-Path -LiteralPath $Dist) { Remove-Item -LiteralPath $Dist -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Dist | Out-Null

    # --- Installer (cargo-packager + our NSIS template) -----------------------------
    $work = Join-Path $TargetDir 'packaging'
    if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    $config = [ordered]@{
        # Set explicitly: without it cargo-packager 0.11.8 tries to chdir into the
        # config file to look for a Cargo.toml, and fails.
        name         = 'lamzuctl'
        productName  = 'lamzuctl'
        version      = $Version
        identifier   = 'io.github.denzonl.lamzuctl'
        publisher    = 'DenzoNL'
        description  = 'Unofficial configurator for Lamzu mice'
        homepage     = 'https://github.com/DenzoNL/lamzuctl'
        licenseFile  = (Join-Path $Root 'LICENSE')
        formats      = @('nsis')
        outDir       = (Join-Path $work 'out')
        binariesDir  = $Release
        # The main binary is the app (Start Menu shortcut, Apps & features icon).
        binaries     = @(@{ path = 'lamzu-app'; main = $true })
        resources    = @(
            @{ src = (Join-Path $Release 'lamzud.exe'); target = 'lamzud.exe' },
            @{ src = (Join-Path $Release 'lamzuctl.exe'); target = 'lamzuctl.exe' }
        )
        nsis         = [ordered]@{
            template      = (Join-Path $PackagingDir 'installer.nsi')
            installerIcon = (Join-Path $Root 'assets\lamzuctl.ico')
            installMode   = 'currentUser'
        }
    }
    $configPath = Join-Path $work 'packager.json'
    Write-Utf8NoBom $configPath ($config | ConvertTo-Json -Depth 6)
    # Read by installer.nsi at compile time ($%NAME%).
    $env:LAMZUCTL_PACKAGING = $PackagingDir
    $env:LAMZUCTL_FILE_VERSION = $FileVersion
    Invoke-Native 'cargo' @('packager', '--config', $configPath, '--formats', 'nsis')
    $setup = @(Get-ChildItem -LiteralPath (Join-Path $work 'out') -Filter '*-setup.exe')
    if ($setup.Count -ne 1) { throw "expected one *-setup.exe from cargo-packager, found $($setup.Count)" }
    Copy-Item -LiteralPath $setup[0].FullName -Destination (Join-Path $Dist "lamzuctl-$Version-setup.exe")

    # --- Portable zip ---------------------------------------------------------------
    $readme = Join-Path $work 'README.txt'
    $readmeText = (Get-Content -Raw -LiteralPath (Join-Path $PackagingDir 'README.txt')).Replace('{{VERSION}}', $Version)
    Write-Utf8NoBom $readme ($readmeText -replace "`r?`n", "`r`n")
    $entries = [ordered]@{
        'lamzud.exe'    = (Join-Path $Release 'lamzud.exe')
        'lamzu-app.exe' = (Join-Path $Release 'lamzu-app.exe')
        'lamzuctl.exe'  = (Join-Path $Release 'lamzuctl.exe')
        'README.txt'    = $readme
        'LICENSE.txt'   = (Join-Path $Root 'LICENSE')
    }
    New-Zip -Path (Join-Path $Dist "lamzuctl-$Version-windows-x64.zip") -Entries $entries

    # --- Stream Deck plugin ---------------------------------------------------------
    Copy-Item -LiteralPath $plugin -Destination (Join-Path $Dist "lamzuctl-streamdeck-$Version.streamDeckPlugin")

    # --- Checksums ------------------------------------------------------------------
    $lines = Get-ChildItem -LiteralPath $Dist -File | Where-Object { $_.Name -ne 'SHA256SUMS.txt' } |
        Sort-Object Name | ForEach-Object {
            $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLowerInvariant()
            "$hash  $($_.Name)"
        }
    Write-Utf8NoBom (Join-Path $Dist 'SHA256SUMS.txt') (($lines -join "`n") + "`n")

    Write-Host ''
    Write-Host 'dist:' -ForegroundColor Green
    Get-ChildItem -LiteralPath $Dist -File | ForEach-Object {
        Write-Host ('  {0,-48} {1,12:N0} bytes' -f $_.Name, $_.Length)
    }
    exit 0
} catch {
    Write-Host "package.ps1 failed: $_" -ForegroundColor Red
    if ($_.ScriptStackTrace) { Write-Host $_.ScriptStackTrace }
    exit 1
}
