# Preserve the short installed names shipped in 1.1.0. Each token is the
# first 16 hex digits of SHA-256 of the UTF-8 companion path, in original
# slot order. This is a naming table only. Never use it for authentication.
function Read-TowavueCompanionSlots {
    $path = Join-Path $PSScriptRoot '../packaging/windows/companion-slots.txt'
    $keys = [IO.File]::ReadAllText($path, [Text.Encoding]::UTF8).Trim() -split '\s+'
    if ($keys.Count -ne 2594) { throw 'Invalid companion slot count.' }
    $slots = @{}
    for ($i = 0; $i -lt $keys.Count; $i++) {
        if ($keys[$i] -cnotmatch '^[0-9a-f]{16}$') { throw 'Invalid companion slot.' }
        $slots.Add($keys[$i], ('{0:D4}' -f $i))
    }
    return $slots
}

function Get-TowavueCompanionPath([hashtable]$Slots, [string]$Name) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $bytes = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($Name))
        $key = [BitConverter]::ToString($bytes, 0, 8).Replace('-', '').ToLowerInvariant()
    } finally { $sha.Dispose() }
    # The separate prefix reserves every legacy number. The builder uses
    # create-new extraction, so a filename collision always stops the build.
    $prefix = if ($Slots.ContainsKey($key)) { $Slots[$key] } else { 'p' + $key }
    'companion-records/' + $prefix + '-' + [IO.Path]::GetFileName($Name)
}
