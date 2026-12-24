<#
.SYNOPSIS
Removes what install.ps1 added. Keeps settings and logs unless -Purge is used.

.PARAMETER Purge
Delete the settings and logs too.

.PARAMETER ClaudeConfigDir
More Claude settings folders to remove the hook from.

.PARAMETER CodexHome
More Codex settings folders to remove the hook from.

.PARAMETER GeminiConfigDir
More Gemini CLI settings folders to remove the hook from.

.PARAMETER TaskName
The name of the login task. Tests change it.

.PARAMETER EnvironmentKey
The registry key that holds the user's PATH. Tests change it.
#>
[CmdletBinding()]
param(
    [switch]$Purge,
    [string[]]$ClaudeConfigDir = @(),
    [string[]]$CodexHome = @(),
    [string[]]$GeminiConfigDir = @(),
    [string]$TaskName = 'Wingate guard',
    [string]$EnvironmentKey = 'HKCU:\Environment'
)

$ErrorActionPreference = 'Stop'
$destination = Join-Path $env:LOCALAPPDATA 'wingate'
$binFolder = Join-Path $destination 'bin'
$setup = Join-Path $binFolder 'wingate-setup.exe'
$stateFolder = if ($env:WINGATE_HOME) { $env:WINGATE_HOME } else { Join-Path $env:USERPROFILE '.wingate' }

function Remove-Hook([string]$File) {
    & $setup remove-hook $File
    if ($LASTEXITCODE -ne 0) { throw "Cannot remove the hook from $File" }
}

function Remove-FromPath {
    if (-not (Test-Path $EnvironmentKey)) { return }
    $current = (Get-Item $EnvironmentKey).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    $folders = @($current -split ';' | Where-Object { $_ })
    if ($folders -notcontains $binFolder) { return }
    $updated = @($folders | Where-Object { $_ -ne $binFolder }) -join ';'
    Set-ItemProperty $EnvironmentKey -Name Path -Value $updated -Type ExpandString
    # Setting any variable tells running programs that the environment changed.
    [Environment]::SetEnvironmentVariable('WINGATE_INSTALLER', $null, 'User')
}

# Hooks go first: an agent must never call a program that is gone.
if ((Test-Path $destination) -and -not (Test-Path $setup)) {
    throw 'This installation is from an older version. Run install.ps1 first, then try again.'
}
if (Test-Path $setup) {
    $claudeDefault = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $env:USERPROFILE '.claude' }
    $codexDefault = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $env:USERPROFILE '.codex' }
    $geminiRoot = if ($env:GEMINI_CLI_HOME) { $env:GEMINI_CLI_HOME } else { $env:USERPROFILE }
    $geminiDefault = Join-Path $geminiRoot '.gemini'
    foreach ($folder in @($claudeDefault) + $ClaudeConfigDir) { Remove-Hook (Join-Path $folder 'settings.json') }
    foreach ($folder in @($codexDefault) + $CodexHome) { Remove-Hook (Join-Path $folder 'hooks.json') }
    foreach ($folder in @($geminiDefault) + $GeminiConfigDir) { Remove-Hook (Join-Path $folder 'settings.json') }
}
$task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
if ($task) {
    Stop-ScheduledTask -InputObject $task
    Unregister-ScheduledTask -InputObject $task -Confirm:$false
}
if ($Purge -and (Test-Path $EnvironmentKey)) {
    Remove-ItemProperty $EnvironmentKey -Name WINGATE_HOME -ErrorAction SilentlyContinue
}
Remove-FromPath
if (Test-Path $destination) {
    # The guard needs a moment to end before its files can be deleted.
    for ($attempt = 1; Test-Path $destination; $attempt++) {
        try {
            Remove-Item $destination -Recurse -Force
        }
        catch {
            if ($attempt -ge 20) { throw "Cannot delete $destination. Close every wingate command and try again. $_" }
            Start-Sleep -Milliseconds 250
        }
    }
}
if ($Purge) {
    # WINGATE_HOME could be a folder that holds other files too.
    foreach ($name in 'slots', 'waiting', 'line', 'config.json', 'log.jsonl', 'guard.jsonl', 'guard.lock') {
        $item = Join-Path $stateFolder $name
        if (Test-Path $item) { Remove-Item $item -Recurse -Force }
    }
    if ((Test-Path $stateFolder) -and -not (Get-ChildItem $stateFolder -Force)) { Remove-Item $stateFolder }
    Write-Output 'Removed Wingate, its settings and its logs.'
}
else {
    Write-Output "Removed Wingate. Settings and logs are still in $stateFolder."
}
