[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$InstallDirectory,
    [Parameter(Mandatory)][string]$IncomingPayloadDirectory,
    [Parameter(Mandatory)][ValidatePattern('^towavue-(local|release)-[0-9a-f]{64}$')][string]$IncomingOwnershipId,
    [switch]$WaitForHandoff,
    [switch]$AsObject
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'setup-update-paths.ps1')
function Assert-InventoryVersion([string]$Version) {
    # Match the canonical three-component Windows resource version contract.
    if ($Version -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') { throw 'A canonical stable product version is required.' }
    foreach ($part in $Version.Split('.')) { if ([uint64]$part -gt 65535) { throw 'Product version exceeds Windows resource limits.' } }
}
foreach ($name in @('InstallDirectory','IncomingPayloadDirectory')) {
    $path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath((Get-Variable -Name $name -ValueOnly)).TrimEnd('\','/')
    Assert-LocalPath $path
    if (-not (Test-Path -LiteralPath $path -PathType Container)) { throw 'Both update directories must exist.' }
    $path = [TowavueUpdatePaths]::Expand($path)
    Set-Variable -Name $name -Value $path
}
if ($InstallDirectory -eq $IncomingPayloadDirectory -or
    $InstallDirectory.StartsWith($IncomingPayloadDirectory + '\',[StringComparison]::OrdinalIgnoreCase) -or
    $IncomingPayloadDirectory.StartsWith($InstallDirectory + '\',[StringComparison]::OrdinalIgnoreCase)) { throw 'Installed and incoming payload directories must not overlap.' }

# EXE and DLL mappings prevent exclusive access until the viewer exits.
$mapped = [Collections.Generic.List[object]]::new()
function Read-Inventory([string]$Root,[string]$OwnershipId,[string]$Label) {
    $record = Get-Record $Root 'licenses/INSTALLED-FILES.json'
    $inventory = Get-Content -LiteralPath (Join-Path $Root $record.name) -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($inventory.schema_version -notin @(1,2) -or -not $inventory.files -or $inventory.files -isnot [array]) { throw 'Invalid update inventory schema.' }
    $prefix = if ($inventory.schema_version -eq 2) { 'towavue-release-' } else { 'towavue-local-' }
    if ($prefix + $record.sha256 -cne $OwnershipId) { throw 'Update inventory does not match its ownership identity.' }
    $version = $null
    if ($inventory.schema_version -eq 2) {
        Assert-InventoryVersion $inventory.product_version
        if ($inventory.channel -cne 'stable' -or $inventory.platform -cne 'windows-x64') { throw 'Unsupported production inventory channel or platform.' }
        $version = $inventory.product_version
    }
    $files = @{}
    foreach ($file in $inventory.files) {
        Assert-Name $file.name
        if ($file.bytes -isnot [int] -and $file.bytes -isnot [long]) { throw 'Invalid update file size.' }
        if ($file.bytes -lt 0 -or $file.sha256 -isnot [string] -or $file.sha256 -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid update file identity.' }
        if ($files.ContainsKey($file.name)) { throw 'Duplicate update inventory name.' }
        $files.Add($file.name,$file)
    }
    if (-not $files.ContainsKey('towavue.exe')) { throw 'Update inventory has no application executable.' }
    $installed = $Label -eq 'installed'
    $visited = 0
    $verified = 0
    $batch = [Collections.Generic.List[object]]::new()
    foreach ($name in $files.Keys) {
        $parent = $name
        while ($parent.Contains('/')) {
            $parent = $parent.Substring(0,$parent.LastIndexOf('/'))
            if ($files.ContainsKey($parent)) { throw 'Update inventory contains a file/directory collision.' }
        }
        if ($WaitForHandoff -and $installed -and $name -match '\.(exe|dll)$') {
            $mapped.Add($files[$name])
        } else {
            $batch.Add($files[$name])
        }
        $visited++
        if ($batch.Count -eq 250 -or ($batch.Count -and $visited -eq $files.Count)) {
            [TowavueUpdatePaths]::VerifyBatch($Root,$batch.name,$batch.bytes,$batch.sha256,$installed)
            $verified += $batch.Count
            $batch.Clear()
            Write-Verbose "Verified $Label files: $verified of $($files.Count)."
        }
    }
    $files.Add($record.name,$record)
    if ($version -and [Diagnostics.FileVersionInfo]::GetVersionInfo((Join-Path $Root 'towavue.exe')).ProductVersion -cne $version) { throw 'Application version differs from its production inventory.' }
    return [pscustomobject]@{files=$files;version=$version}
}

$marker = Get-Record $InstallDirectory 'towavue-install.ini'
if ($marker.bytes -gt 65536) { throw 'Invalid installation marker size.' }
$markerBytes = [IO.File]::ReadAllBytes((Join-Path $InstallDirectory $marker.name))
if ($markerBytes.Length -lt 2 -or $markerBytes[0] -ne 255 -or $markerBytes[1] -ne 254) { throw 'Installation marker must be UTF-16LE with BOM.' }
$values = @{}
$inSection = $false
foreach ($line in ([Text.Encoding]::Unicode.GetString($markerBytes,2,$markerBytes.Length - 2) -split '\r?\n')) {
    if (-not $line) { continue }
    if ($line -eq '[installation]' -and -not $inSection) { $inSection = $true; continue }
    if (-not $inSection -or $line -notmatch '^(id|directory)=(.*)$' -or $values.ContainsKey($Matches[1])) { throw 'Ambiguous installation marker.' }
    $values.Add($Matches[1],$Matches[2])
}
$sameDirectory = $values.directory -eq $InstallDirectory
if (-not $sameDirectory -and $values.directory -match '^[A-Za-z]:\\' -and (Test-Path -LiteralPath $values.directory -PathType Container)) {
    Assert-LocalPath $values.directory
    $sameDirectory = [TowavueUpdatePaths]::Expand($values.directory) -eq $InstallDirectory
}
if ($values.id -cnotmatch '^towavue-(local|release)-[0-9a-f]{64}$' -or -not $sameDirectory) { throw 'Installation marker belongs to another payload or directory.' }
$oldInventory = Read-Inventory $InstallDirectory $values.id 'installed'
$newInventory = Read-Inventory $IncomingPayloadDirectory $IncomingOwnershipId 'incoming'
if ([bool]$oldInventory.version -ne [bool]$newInventory.version) { throw 'Production and evaluation payloads cannot replace each other.' }
if ($newInventory.version -and [version]$newInventory.version -le [version]$oldInventory.version) { throw 'Production updates must have a newer version.' }
$oldFiles = $oldInventory.files
$newFiles = $newInventory.files
# Incoming staging is owned build output: unlike the installed folder, extra files
# are not user data and would make the proposed replacement incomplete/ambiguous.
$pending = [Collections.Generic.Queue[string]]::new()
$pending.Enqueue($IncomingPayloadDirectory)
$seen = @{}
while ($pending.Count) {
    foreach ($item in [IO.DirectoryInfo]::new($pending.Dequeue()).EnumerateFileSystemInfos()) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Incoming payload contains a reparse point.' }
        if ($item -is [IO.DirectoryInfo]) { $pending.Enqueue($item.FullName); continue }
        $name = $item.FullName.Substring($IncomingPayloadDirectory.Length + 1).Replace('\','/')
        if (-not $newFiles.ContainsKey($name)) { throw "Incoming payload contains an unlisted file: $name" }
        $seen.Add($name,$true)
    }
}
if ($seen.Count -ne $newFiles.Count) { throw 'Incoming payload coverage mismatch.' }
$oldFiles.Add($marker.name,$marker)
$oldFiles.Add('Uninstall.exe',(Get-Record $InstallDirectory 'Uninstall.exe'))
$actions = [Collections.Generic.List[object]]::new()
$names = [string[]]@($newFiles.Keys + $oldFiles.Keys | Sort-Object -Unique)
[Array]::Sort($names,[StringComparer]::Ordinal)
foreach ($name in $names) {
    if ($name -in @('Uninstall.exe','towavue-install.ini')) { continue }
    $old = $oldFiles[$name]
    $next = $newFiles[$name]
    if (-not $old) {
        $destination = [IO.Path]::Combine($InstallDirectory,$name.Replace('/','\'))
        if ([TowavueUpdatePaths]::Inspect($destination)) { throw "New payload would overwrite an unowned path: $name" }
    }
    $action = if (-not $old) { 'add' } elseif (-not $next) { 'remove' } elseif ($old.sha256 -ceq $next.sha256 -and $old.bytes -eq $next.bytes) { 'keep' } else { 'replace' }
    $actions.Add([pscustomobject]@{name=$name;action=$action;before=$old;after=$next})
}
# Also check installer-owned metadata outside the list. Apply reacquires retained handles.
foreach ($name in @('licenses/INSTALLED-FILES.json','towavue-install.ini','Uninstall.exe')) {
    $stream = [TowavueUpdatePaths]::OpenTarget((Join-Path $InstallDirectory $name),[IO.FileShare]::None)
    $stream.Dispose()
}
$plan = [ordered]@{
    schema_version=1
    scope='Read-only update snapshot, not authorization or an executed update. Revalidate before a recoverable transaction; no old uninstaller was executed.'
    install_directory=$InstallDirectory
    incoming_directory=$IncomingPayloadDirectory
    installed_ownership_id=$values.id
    incoming_ownership_id=$IncomingOwnershipId
    identical_payload=($values.id -ceq $IncomingOwnershipId)
    actions=@($actions)
    old_metadata=@($oldFiles['towavue-install.ini'],$oldFiles['Uninstall.exe'])
    old_uninstaller_scope='Current bytes captured for backup only; original uninstaller identity was not recorded by this marker format.'
    backup_bytes=($oldFiles.Values | Measure-Object bytes -Sum).Sum
    incoming_bytes=($newFiles.Values | Measure-Object bytes -Sum).Sum
}
if ($newInventory.version) {
    $plan.schema_version = 2
    $plan.installed_version = $oldInventory.version
    $plan.incoming_version = $newInventory.version
}
# Only the authenticated helper holds the other end. A cancelled handoff
# closes it without granting permission. Do not open mapped binaries for
# exclusive access or create recovery files until the parent has exited.
if ($WaitForHandoff) {
    $name = $env:TOWAVUE_UPDATE_GATE
    if ($name -cnotmatch '\Atowavue-stage-[0-9a-f]{56}\z') { throw 'Missing update handoff.' }
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.', $name, [IO.Pipes.PipeDirection]::In)
    try {
        $pipe.Connect(3000)
        if ($pipe.ReadByte() -ne 1) { throw 'Update cancelled before installation.' }
    } finally { $pipe.Dispose() }
    [TowavueUpdatePaths]::VerifyBatch($InstallDirectory,$mapped.name,$mapped.bytes,$mapped.sha256,$true)
}

if ($AsObject) { return [pscustomobject]$plan }
[pscustomobject]$plan | ConvertTo-Json -Depth 8
