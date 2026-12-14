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

.PARAMETER Python
The Python to use. It must be 3.11 or newer.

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
    [string]$Python,
    [string]$TaskName = 'Wingate guard',
    [string]$EnvironmentKey = 'HKCU:\Environment'
)

$ErrorActionPreference = 'Stop'
$destination = Join-Path $env:LOCALAPPDATA 'wingate'
$binFolder = Join-Path $destination 'bin'
$venv = Join-Path $destination 'venv'
$venvPython = Join-Path $venv 'Scripts\python.exe'
$stateFolder = if ($env:WINGATE_HOME) { $env:WINGATE_HOME } else { Join-Path $env:USERPROFILE '.wingate' }

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

function Find-Python {
    $candidates = if ($Python) { @($Python) } else { @('python', 'py', 'python3') }
    foreach ($candidate in $candidates) {
        if (-not (Get-Command $candidate -ErrorAction SilentlyContinue)) { continue }
        # A broken shim writes errors, which must not stop the search.
        $ErrorActionPreference = 'Continue'
        $path = & $candidate -I -c 'import sys; print(sys.executable if sys.version_info >= (3, 11) else 0)' 2>$null
        $ErrorActionPreference = 'Stop'
        if ($LASTEXITCODE -eq 0 -and $path -and (Test-Path "$path")) { return "$path" }
    }
    throw 'Wingate needs Python 3.11 or newer. Pass its path with -Python.'
}

function Stop-Guard {
    $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    if ($task) { Stop-ScheduledTask -InputObject $task }
}

function Install-Program {
    if (-not (Test-Path $venvPython)) { Invoke-Checked (Find-Python) @('-I', '-m', 'venv', $venv) }
    $pip = @('-I', '-m', 'pip', '--disable-pip-version-check', 'install', '--quiet')
    Invoke-Checked $venvPython ($pip + @('--no-deps', '--force-reinstall', $PSScriptRoot))
    New-Item -ItemType Directory -Force $binFolder | Out-Null
    Get-ChildItem $binFolder -Filter '*.old' | Remove-Item -ErrorAction SilentlyContinue
    foreach ($name in 'wingate.exe', 'wingate-hook.exe', 'wingate-guard.exe') {
        $target = Join-Path $binFolder $name
        # Windows can rename a running program, but not overwrite it.
        if (Test-Path $target) { Move-Item $target "$target.$(Get-Random).old" }
        Copy-Item (Join-Path $venv "Scripts\$name") $target
    }
    Get-ChildItem $binFolder -Filter '*.old' | Remove-Item -ErrorAction SilentlyContinue
}

function Add-ToPath {
    if (-not (Test-Path $EnvironmentKey)) { New-Item $EnvironmentKey -Force | Out-Null }
    $current = (Get-Item $EnvironmentKey).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    $folders = @($current -split ';' | Where-Object { $_ })
    if ($folders -contains $binFolder) { return }
    $updated = ($folders + $binFolder) -join ';'
    Set-ItemProperty $EnvironmentKey -Name Path -Value $updated -Type ExpandString
    # Setting any variable tells running programs that the environment changed.
    [Environment]::SetEnvironmentVariable('WINGATE_INSTALLER', $null, 'User')
}

function Add-Settings {
    New-Item -ItemType Directory -Force $stateFolder | Out-Null
    $config = Join-Path $stateFolder 'config.json'
    if (Test-Path $config) { return }
    Invoke-Checked $venvPython @('-I', '-c', @'
import dataclasses, json, pathlib, sys
from wingate.core.state import Settings
text = json.dumps(dataclasses.asdict(Settings()), indent=2) + chr(10)
pathlib.Path(sys.argv[1]).write_text(text, newline=chr(10))
'@, $config)
}

function Initialize-Queue {
    # A sandboxed command cannot create the queue's files, so create them now.
    Invoke-Checked $venvPython @('-I', '-m', 'wingate.runner.cli', 'status') | Out-Null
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
        Action    = New-ScheduledTaskAction -Execute (Join-Path $venv 'Scripts\pythonw.exe') -Argument "-I -m wingate.guard.cli --home `"$stateFolder`""
        Trigger   = New-ScheduledTaskTrigger -AtLogOn -User $user
        Principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive
        Settings  = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
            -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
    }
    Register-ScheduledTask @task -Force | Out-Null
    Start-ScheduledTask -TaskName $TaskName
}

function Add-Hook([string]$Agent, [string]$File) {
    $hook = Join-Path $binFolder 'wingate-hook.exe'
    Invoke-Checked $venvPython @('-I', '-m', 'wingate.installer.agent_settings', 'add', $Agent, $File, $hook)
}

Stop-Guard
Install-Program
Add-ToPath
Add-Settings
Initialize-Queue
Set-GuardTask
if ($ClaudeHook) {
    $default = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $env:USERPROFILE '.claude' }
    foreach ($folder in @($default) + $ClaudeConfigDir) { Add-Hook 'claude' (Join-Path $folder 'settings.json') }
}
if ($CodexHook) {
    $default = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $env:USERPROFILE '.codex' }
    foreach ($folder in @($default) + $CodexHome) { Add-Hook 'codex' (Join-Path $folder 'hooks.json') }
    Write-Output 'Codex ignores a new hook until you trust it. Start Codex, type /hooks, review the wingate hook and trust it.'
}
if ($GeminiHook) {
    $geminiRoot = if ($env:GEMINI_CLI_HOME) { $env:GEMINI_CLI_HOME } else { $env:USERPROFILE }
    $default = Join-Path $geminiRoot '.gemini'
    foreach ($folder in @($default) + $GeminiConfigDir) { Add-Hook 'gemini' (Join-Path $folder 'settings.json') }
}
Write-Output "Installed in $destination. Open a new terminal, then try: wingate status"
