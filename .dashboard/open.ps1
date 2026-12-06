param([switch]$NoBrowser)
$ErrorActionPreference = 'Stop'
$arguments = @('-X', 'utf8', (Join-Path $PSScriptRoot 'app.py'), 'open')
if ($NoBrowser) { $arguments += '--no-browser' }
& python @arguments
exit $LASTEXITCODE
