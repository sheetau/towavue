# Launch the existing development binary with a local, process-only update source.
[CmdletBinding()]
param([string]$Media)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$viewer = (Resolve-Path -LiteralPath (Join-Path $root 'target/release/towavue.exe')).Path
if (Get-Process -Name towavue -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $viewer }) {
    throw 'Close the running development copy before starting the update preview.'
}
$prefix = & (Join-Path $PSScriptRoot 'setup-ffmpeg.ps1')
$start = [Diagnostics.ProcessStartInfo]::new($viewer)
$start.UseShellExecute = $false
$start.WorkingDirectory = $root
$start.EnvironmentVariables['PATH'] = (Join-Path $prefix 'bin') + ';' + $env:PATH
$start.EnvironmentVariables['TOWAVUE_UPDATE_PREVIEW'] = '1'
$start.EnvironmentVariables.Remove('TOWAVUE_UPDATE_RESULT')
$start.EnvironmentVariables.Remove('TOWAVUE_RESTART_SESSION')
if ($Media) {
    $file = Get-Item -LiteralPath $Media
    if ($file.PSIsContainer) { throw 'Provide a media file.' }
    $start.Arguments = '-- "' + $file.FullName + '"'
}
$process = [Diagnostics.Process]::Start($start)
$process.Dispose()
