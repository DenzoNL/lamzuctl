# Helper the lamzuctl installer and uninstaller run (packaging/windows/installer.nsi).
# Windows PowerShell 5.1 compatible; never prompts.
#
#   installer-helper.ps1 -Action Stop       -Dir <install dir>
#       Stop lamzud and lamzu-app running from <Dir> (nothing else):
#       1. if a lamzud.exe from <Dir> runs, ask it to quit with
#          "<Dir>\lamzuctl.exe agent stop" (it tells open apps not to restart it);
#       2. then stop whatever still runs from <Dir> by process ID, the app first
#          (so an older app can't restart a force-stopped agent), and wait.
#       Processes are matched by full executable path, never by name alone.
#
#   installer-helper.ps1 -Action PathAdd    -Dir <dir> [-ValueName Path]
#   installer-helper.ps1 -Action PathRemove -Dir <dir> [-ValueName Path]
#       Add <Dir> to, or remove it from, the user's PATH (HKCU\Environment).
#       Keeps the value's type and unexpanded %VARIABLES%. -ValueName exists for tests.
#
# Exit code 0 on success, 1 if something could not be done (the installer logs it
# and carries on).

param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('Stop', 'PathAdd', 'PathRemove')]
    [string]$Action,
    [Parameter(Mandatory = $true)]
    [string]$Dir,
    [string]$ValueName = 'Path'
)

$ErrorActionPreference = 'Stop'
$Dir = $Dir.TrimEnd('\')

function Get-ProcessesInDir([string]$dir) {
    $prefix = $dir + '\'
    @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
            $path = $null
            try { $path = $_.Path } catch { }
            $path -and $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
        })
}

function Stop-Installed([string]$dir) {
    $agentExe = Join-Path $dir 'lamzud.exe'
    $cli = Join-Path $dir 'lamzuctl.exe'
    $agentRunning = @(Get-ProcessesInDir $dir | Where-Object {
            $_.Path -ieq $agentExe
        }).Count -gt 0
    if ($agentRunning -and (Test-Path -LiteralPath $cli)) {
        Write-Output "Asking the agent to quit: $cli agent stop"
        try {
            # Older versions don't know "agent stop"; the fallback below handles them.
            $p = Start-Process -FilePath $cli -ArgumentList 'agent', 'stop' -WindowStyle Hidden -PassThru
            if (-not $p.WaitForExit(15000)) {
                Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
            }
        } catch {
            Write-Output "agent stop failed: $_"
        }
    }

    # Whatever still runs from the install folder: the app first, then the rest.
    $left = Get-ProcessesInDir $dir | Sort-Object { if ($_.Path -like '*\lamzu-app.exe') { 0 } else { 1 } }
    foreach ($p in $left) {
        Write-Output "Stopping $($p.Path) (pid $($p.Id))"
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    }
    foreach ($p in $left) {
        try { $p.WaitForExit(5000) | Out-Null } catch { }
    }
    $still = Get-ProcessesInDir $dir
    if ($still.Count -gt 0) {
        Write-Output ("Still running: " + (($still | ForEach-Object { $_.Path }) -join ', '))
        exit 1
    }
}

function Edit-UserPath([string]$dir, [bool]$add, [string]$name) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    if (-not $key) { $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment') }
    try {
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        $old = ''
        if ($key.GetValueNames() -contains $name) {
            $kind = $key.GetValueKind($name)
            $old = [string]$key.GetValue($name, '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        }
        $parts = @($old -split ';' | Where-Object { $_ -ne '' })
        $same = { param($p) $p.TrimEnd('\') -ieq $dir }
        $present = @($parts | Where-Object { & $same $_ }).Count -gt 0
        if ($add) {
            if ($present) { Write-Output "Already on PATH: $dir"; return }
            $parts += $dir
        } else {
            if (-not $present) { return }
            $parts = @($parts | Where-Object { -not (& $same $_) })
        }
        if ($parts.Count -eq 0) {
            $key.DeleteValue($name, $false)
        } else {
            $key.SetValue($name, ($parts -join ';'), $kind)
        }
        Write-Output ("PATH: " + $(if ($add) { "added" } else { "removed" }) + " $dir")
    } finally {
        $key.Close()
    }
}

try {
    switch ($Action) {
        'Stop' { Stop-Installed $Dir }
        'PathAdd' { Edit-UserPath $Dir $true $ValueName }
        'PathRemove' { Edit-UserPath $Dir $false $ValueName }
    }
    exit 0
} catch {
    Write-Output "installer-helper $Action failed: $_"
    exit 1
}
