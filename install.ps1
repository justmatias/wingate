<#
.SYNOPSIS
Installs Wingate for the current user. Run it again to update.

.PARAMETER NoGuard
Do not start the memory guard at login.

.PARAMETER ClaudeHook
Add the hook to Claude Code's settings, after backing them up.

.PARAMETER CodexHook
Add the hook to Codex's settings, after backing them up.

.PARAMETER GeminiHook
Add the hook to Gemini CLI's settings, after backing them up.

.PARAMETER ClaudeConfigDir
More Claude settings folders that get the hook.

.PARAMETER CodexHome
More Codex settings folders that get the hook.

.PARAMETER GeminiConfigDir
More Gemini CLI settings folders that get the hook.

.PARAMETER ProgramFolder
The folder that holds the built programs. Without it, the script uses the `bin` folder
beside it, which a release has, or else builds the programs with Cargo.

.PARAMETER TaskName
The name of the login task. Tests change it.

.PARAMETER EnvironmentKey
The registry key that holds the user's PATH. Tests change it.
#>
[CmdletBinding()]
param(
    [switch]$NoGuard,
    [switch]$ClaudeHook,
    [switch]$CodexHook,
    [switch]$GeminiHook,
    [string[]]$ClaudeConfigDir = @(),
    [string[]]$CodexHome = @(),
    [string[]]$GeminiConfigDir = @(),
    [string]$ProgramFolder,
    [string]$TaskName = 'Wingate guard',
    [string]$EnvironmentKey = 'HKCU:\Environment'
)

$ErrorActionPreference = 'Stop'
$destination = Join-Path $env:LOCALAPPDATA 'wingate'
$binFolder = Join-Path $destination 'bin'
$setup = Join-Path $binFolder 'wingate-setup.exe'
$programs = 'wingate.exe', 'wingate-hook.exe', 'wingate-guard.exe', 'wingate-guardw.exe', 'wingate-setup.exe'
$stateFolder = if ($env:WINGATE_HOME) { $env:WINGATE_HOME } else { Join-Path $env:USERPROFILE '.wingate' }

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

function Find-Programs {
    if ($ProgramFolder) { return $ProgramFolder }
    $released = Join-Path $PSScriptRoot 'bin'
    if (Test-Path $released) { return $released }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw 'There are no built programs here. Download a release, or install Rust from https://rustup.rs to build them.'
    }
    $target = Join-Path $PSScriptRoot 'target'
    Invoke-Checked cargo @('build', '--release', '--locked', '--manifest-path', (Join-Path $PSScriptRoot 'Cargo.toml'), '--target-dir', $target) | Out-Host
    return Join-Path $target 'release'
}

function Stop-Guard {
    $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    if ($task) { Stop-ScheduledTask -InputObject $task }
}

function Install-Programs([string]$Source) {
    New-Item -ItemType Directory -Force $binFolder | Out-Null
    Get-ChildItem $binFolder -Filter '*.old' | Remove-Item -ErrorAction SilentlyContinue
    foreach ($name in $programs) {
        $target = Join-Path $binFolder $name
        # Windows can rename a running program, but not overwrite it.
        if (Test-Path $target) { Move-Item $target "$target.$(Get-Random).old" }
        Copy-Item (Join-Path $Source $name) $target
    }
    Get-ChildItem $binFolder -Filter '*.old' | Remove-Item -ErrorAction SilentlyContinue
}

function Remove-PythonVersion {
    # Up to version 0.3, Wingate was a Python program. A running command may still use it.
    $venv = Join-Path $destination 'venv'
    if (Test-Path $venv) { Remove-Item $venv -Recurse -Force -ErrorAction SilentlyContinue }
}

function Add-ToPath {
    if (-not (Test-Path $EnvironmentKey)) { New-Item $EnvironmentKey -Force | Out-Null }
    $current = (Get-Item $EnvironmentKey).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    $folders = @($current -split ';' | Where-Object { $_ })
    if ($folders -contains $binFolder) { return }
    $updated = ($folders + $binFolder) -join ';'
    Set-ItemProperty $EnvironmentKey -Name Path -Value $updated -Type ExpandString
}

function Save-StateFolder {
    # A new terminal must use the same folder as the guard. Otherwise `wingate` never
    # sees that the guard stopped its command.
    if ($env:WINGATE_HOME) { Set-ItemProperty $EnvironmentKey -Name WINGATE_HOME -Value $stateFolder -Type String }
}

function Publish-Environment {
    # Setting any variable tells running programs that the environment changed.
    [Environment]::SetEnvironmentVariable('WINGATE_INSTALLER', $null, 'User')
}

function Add-Settings {
    Invoke-Checked $setup @('add-settings', (Join-Path $stateFolder 'config.json')) | Out-Null
}

function Initialize-Queue {
    # A sandboxed command cannot create the queue's files, so create them now.
    Invoke-Checked (Join-Path $binFolder 'wingate.exe') @('status') | Out-Null
}

function Set-GuardTask {
    if ($NoGuard) {
        Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue |
            Unregister-ScheduledTask -Confirm:$false
        return
    }
    $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $task = @{
        TaskName  = $TaskName
        Action    = New-ScheduledTaskAction -Execute (Join-Path $binFolder 'wingate-guardw.exe') -Argument "--home `"$stateFolder`""
        Trigger   = New-ScheduledTaskTrigger -AtLogOn -User $user
        Principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive
        # The default priority, 7, is below that of the tests that the guard has to stop.
        Settings  = New-ScheduledTaskSettingsSet -Priority 3 -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
            -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
    }
    Register-ScheduledTask @task -Force | Out-Null
    Start-ScheduledTask -TaskName $TaskName
}

function Add-Hook([string]$Agent, [string]$File) {
    $hook = Join-Path $binFolder 'wingate-hook.exe'
    Invoke-Checked $setup @('add-hook', $Agent, $File, $hook)
}

# If this fails, the installed version keeps working.
$source = Find-Programs
Stop-Guard
Install-Programs $source
Add-ToPath
Save-StateFolder
Publish-Environment
Add-Settings
Initialize-Queue
Set-GuardTask
Remove-PythonVersion
if ($ClaudeHook) {
    $ClaudeConfigDir += if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $env:USERPROFILE '.claude' }
}
if ($CodexHook) {
    $CodexHome += if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $env:USERPROFILE '.codex' }
}
if ($GeminiHook) {
    $geminiRoot = if ($env:GEMINI_CLI_HOME) { $env:GEMINI_CLI_HOME } else { $env:USERPROFILE }
    $GeminiConfigDir += Join-Path $geminiRoot '.gemini'
}
foreach ($folder in $ClaudeConfigDir) { Add-Hook 'claude' (Join-Path $folder 'settings.json') }
foreach ($folder in $CodexHome) { Add-Hook 'codex' (Join-Path $folder 'hooks.json') }
foreach ($folder in $GeminiConfigDir) { Add-Hook 'gemini' (Join-Path $folder 'settings.json') }
if ($CodexHome) {
    Write-Output 'Codex ignores a new hook until you trust it. Start Codex, type /hooks, review the wingate hook and trust it.'
}
Write-Output "Installed in $destination. Open a new terminal, then try: wingate status"
