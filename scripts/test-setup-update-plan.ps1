[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$planner = Join-Path $PSScriptRoot 'get-setup-update-plan.ps1'
$trialRoot = Join-Path $repositoryRoot ('target/tmp/update-plan-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $trialRoot | Out-Null
$utf8 = [Text.UTF8Encoding]::new($false)
function Assert-True([bool]$Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
function Write-Trial([string]$Path,[string]$Text) {
    Assert-True ([IO.Path]::GetFullPath($Path).StartsWith($trialRoot + '\',[StringComparison]::OrdinalIgnoreCase)) 'Fixture escaped scratch.'
    New-Item -ItemType Directory -Path (Split-Path -Parent $Path) -Force | Out-Null
    [IO.File]::WriteAllText($Path,$Text,$utf8)
}
function Set-Inventory([string]$Root,$Records) {
    Write-Trial (Join-Path $Root 'licenses/INSTALLED-FILES.json') ([ordered]@{schema_version=1;files=@($Records)} | ConvertTo-Json -Depth 6)
    return 'towavue-local-' + (Get-FileHash -LiteralPath (Join-Path $Root 'licenses/INSTALLED-FILES.json')).Hash.ToLowerInvariant()
}
function Set-Marker([string]$Root,[string]$Identity) {
    [IO.File]::WriteAllText((Join-Path $Root 'towavue-install.ini'),"[installation]`r`nid=$Identity`r`ndirectory=$Root`r`n",[Text.Encoding]::Unicode)
}
function New-Pair([string]$Name) {
    $root = Join-Path $trialRoot $Name
    $installed = Join-Path $root ('installed space & $ ' + [char]0x65e5 + [char]0x672c)
    $incoming = Join-Path $root 'incoming'
    foreach ($directory in @($installed,$incoming)) {
        $old = $directory -eq $installed
        Write-Trial (Join-Path $directory 'towavue.exe') $(if ($old) { 'old fixture, never executed' } else { 'new fixture, never executed' })
        Write-Trial (Join-Path $directory 'keep.dll') 'unchanged fixture'
        Write-Trial (Join-Path $directory $(if ($old) { 'libopenh264-7.dll' } else { 'added.dll' })) 'version-specific fixture'
        $records = @(Get-ChildItem -LiteralPath $directory -File | ForEach-Object { [pscustomobject]@{name=$_.Name;bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant()} })
        $identity = Set-Inventory $directory $records
        if ($old) { Set-Marker $directory $identity; Write-Trial (Join-Path $directory 'Uninstall.exe') 'uninstaller fixture, never executed' }
    }
    Write-Trial (Join-Path $installed 'user-media.txt') 'preserve user data'
    return @{InstallDirectory=$installed;IncomingPayloadDirectory=$incoming;IncomingOwnershipId=$identity}
}
function Get-Snapshot([hashtable]$Pair) {
    $snapshot = @{}
    foreach ($root in @($Pair.InstallDirectory,$Pair.IncomingPayloadDirectory)) {
        Get-ChildItem -LiteralPath $root -Recurse -File -Force | ForEach-Object { $snapshot.Add($_.FullName,(Get-FileHash -LiteralPath $_.FullName).Hash) }
    }
    $ordered = [ordered]@{}
    foreach ($name in @($snapshot.Keys | Sort-Object)) { $ordered[$name] = $snapshot[$name] }
    return $ordered | ConvertTo-Json -Compress
}
function Expect-Failure([hashtable]$Pair,[string]$Message) {
    $before = Get-Snapshot $Pair
    $rejected = $false
    try { & $planner @Pair | Out-Null }
    catch { if (-not $_.Exception.Message.Contains($Message)) { throw }; $rejected = $true }
    Assert-True $rejected "Unsafe update plan accepted: $Message"
    Assert-True ((Get-Snapshot $Pair) -ceq $before) 'Rejected plan modified files.'
}

. (Join-Path $PSScriptRoot 'setup-update-paths.ps1')
Add-Type @'
using System.IO;
using System.Threading;
public static class TransientUpdateReader {
    public static Thread Hold(string path) {
        var file = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        var thread = new Thread(() => { try { Thread.Sleep(300); } finally { file.Dispose(); } });
        thread.Start();
        return thread;
    }
}
'@
$transient = New-Pair 'transient-reopened-reader'
$before = Get-Snapshot $transient
foreach ($sharing in @([IO.FileShare]::None,[IO.FileShare]::Delete)) {
    $reader = [TransientUpdateReader]::Hold((Join-Path $transient.InstallDirectory 'towavue.exe'))
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $target = [TowavueUpdatePaths]::OpenTarget((Join-Path $transient.InstallDirectory 'towavue.exe'),$sharing)
    try { Assert-True ($timer.ElapsedMilliseconds -ge 200) 'Target protection bypassed the live reader.' }
    finally { $target.Dispose(); $reader.Join() }
}
Assert-True ((Get-Snapshot $transient) -ceq $before) 'Transient sharing wait changed file bytes.'
Write-Output 'PASS: transient reopened readers retire before exclusive planning and retained transaction handles are acquired.'
$pair = New-Pair 'baseline'
$before = Get-Snapshot $pair
$plan = & $planner @pair | ConvertFrom-Json
foreach ($case in @(@('towavue.exe','replace'),@('keep.dll','keep'),@('libopenh264-7.dll','remove'),@('added.dll','add'),@('licenses/INSTALLED-FILES.json','replace'))) {
    $action = @($plan.actions | Where-Object { $_.name -eq $case[0] })
    Assert-True ($action.Count -eq 1 -and $action[0].action -eq $case[1]) 'Wrong planned file action.'
}
Assert-True ($plan.actions.Count -eq 5 -and $plan.old_metadata.Count -eq 2 -and -not $plan.identical_payload) 'Wrong update coverage.'
Assert-True (-not @($plan.actions | Where-Object { $_.name -eq 'user-media.txt' }).Count) 'User file was claimed by updater.'
Assert-True ((Get-Snapshot $pair) -ceq $before) 'Successful plan modified files.'
$repeat = & $planner @pair
Assert-True ((& $planner @pair -AsObject | ConvertTo-Json -Depth 8) -ceq $repeat) 'Internal and exported update plans differ.'
$stream = @(& $planner @pair -Verbose 4>&1)
$progress = @($stream | Where-Object { $_ -is [System.Management.Automation.VerboseRecord] } | ForEach-Object { $_.Message })
Assert-True ($progress -contains 'Verified installed files: 3 of 3.' -and $progress -contains 'Verified incoming files: 3 of 3.') 'Missing inventory progress.'
Assert-True (($stream | Where-Object { $_ -is [string] }) -ceq $repeat) 'Progress changed the plan output.'
Push-Location $env:TEMP
try { Assert-True ((& $planner @pair) -ceq $repeat) 'Working directory changed the plan.' } finally { Pop-Location }
Copy-Item -LiteralPath (Join-Path $pair.IncomingPayloadDirectory 'towavue.exe') -Destination (Join-Path $pair.InstallDirectory 'towavue.exe')
Expect-Failure $pair 'differs from its recorded bytes'

foreach ($name in @('../escape.dll','C:/outside.dll','dir//x.dll','dir/../x.dll','bad:stream','bad*.dll','CON','LPT1.txt','dir/trailing.','Uninstall.exe','towavue-install.ini','licenses/INSTALLED-FILES.json')) {
    $pair = New-Pair ('unsafe-' + [guid]::NewGuid().ToString('N'))
    $inventory = Get-Content -LiteralPath (Join-Path $pair.IncomingPayloadDirectory 'licenses/INSTALLED-FILES.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $inventory.files[0].name = $name
    $pair.IncomingOwnershipId = Set-Inventory $pair.IncomingPayloadDirectory $inventory.files
    Expect-Failure $pair $(if ($name -in @('Uninstall.exe','towavue-install.ini','licenses/INSTALLED-FILES.json')) { 'reserved installer metadata' } else { 'Unsafe update inventory name' })
}
foreach ($kind in @('duplicate','case-duplicate','size','hash','no-app','file-directory','missing-file')) {
    $pair = New-Pair $kind
    $inventory = Get-Content -LiteralPath (Join-Path $pair.IncomingPayloadDirectory 'licenses/INSTALLED-FILES.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $message = switch ($kind) {
        'duplicate' { $inventory.files += $inventory.files[0]; 'Duplicate' }
        'case-duplicate' { $inventory.files += [pscustomobject]@{name='TOWAVUE.EXE';bytes=1;sha256=('a' * 64)}; 'Duplicate' }
        'size' { $inventory.files[0].bytes = '1'; 'file size' }
        'hash' { $inventory.files[0].sha256 = 'not-a-digest'; 'file identity' }
        'no-app' { $inventory.files = @($inventory.files | Where-Object { $_.name -ne 'towavue.exe' }); 'no application executable' }
        'file-directory' { $inventory.files[0].name = 'keep.dll/child'; 'file/directory collision' }
        'missing-file' { $inventory.files[0].name = 'missing.dll'; 'Missing update file' }
    }
    $pair.IncomingOwnershipId = Set-Inventory $pair.IncomingPayloadDirectory $inventory.files
    Expect-Failure $pair $message
}
$pair = New-Pair 'collision'
Write-Trial (Join-Path $pair.InstallDirectory 'added.dll') 'not owned by the installed version'
Expect-Failure $pair 'unowned path'
$pair = New-Pair 'extra-incoming'
Write-Trial (Join-Path $pair.IncomingPayloadDirectory 'unlisted.exe') 'not part of this candidate'
[IO.File]::SetAttributes((Join-Path $pair.IncomingPayloadDirectory 'unlisted.exe'),[IO.FileAttributes]::Hidden)
Expect-Failure $pair 'unlisted file'
$pair = New-Pair 'marker'
Set-Marker $pair.InstallDirectory ('towavue-local-' + ('b' * 64))
Expect-Failure $pair 'does not match its ownership identity'
Set-Marker $pair.InstallDirectory $pair.IncomingOwnershipId
$markerPath = Join-Path $pair.InstallDirectory 'towavue-install.ini'
[IO.File]::WriteAllText($markerPath,"[installation]`r`nid=$($pair.IncomingOwnershipId)`r`ndirectory=C:\elsewhere`r`n",[Text.Encoding]::Unicode)
Expect-Failure $pair 'another payload or directory'
Write-Trial $markerPath 'not a UTF16 marker'
Expect-Failure $pair 'UTF-16LE'
$pair = New-Pair 'locked'
$locked = [IO.File]::Open((Join-Path $pair.InstallDirectory 'towavue.exe'),[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
try {
    $rejected = $false
    try { & $planner @pair | Out-Null } catch { $rejected = $true }
    Assert-True $rejected 'Locked application was accepted for replacement.'
}
finally { $locked.Dispose() }
& $planner @pair | Out-Null
# A previously verified directory must not authorize a later link at the same path.
$recordsRoot = Join-Path $trialRoot 'record-checks'
$nested = Join-Path $recordsRoot 'nested'
$moved = Join-Path $recordsRoot 'moved'
Write-Trial (Join-Path $nested 'file.dll') 'verified'
$record = Get-Record $recordsRoot 'nested/file.dll'
Assert-True ($record.bytes -eq 8) 'Nested inventory file changed.'
function Expect-RecordFailure([string]$Name,[string]$Message) {
    $rejected = $false
    try { Get-Record $recordsRoot $Name | Out-Null }
    catch { if ($Message -and -not $_.Exception.Message.Contains($Message)) { throw }; $rejected = $true }
    Assert-True $rejected "Invalid inventory file was accepted: $Name"
}
Expect-RecordFailure 'nested' 'Missing update file'
Expect-RecordFailure 'nested/file.dll/child' ''
Expect-RecordFailure 'nested/missing.dll' 'Missing update file'
Expect-RecordFailure ('nested/' + ('x' * 260)) ''
Rename-Item -LiteralPath $nested -NewName 'moved'
New-Item -ItemType Junction -Path $nested -Target $moved | Out-Null
Expect-RecordFailure 'nested/file.dll' 'reparse points'
Expect-RecordFailure 'nested' 'reparse points'
$pair = New-Pair 'junction'
$junction = Join-Path (Split-Path -Parent $pair.InstallDirectory) 'junction'
New-Item -ItemType Junction -Path $junction -Target $pair.InstallDirectory | Out-Null
$pair.InstallDirectory = $junction
$rejected = $false
try { & $planner @pair | Out-Null } catch { if (-not $_.Exception.Message.Contains('reparse points')) { throw }; $rejected = $true }
Assert-True $rejected 'Junction was accepted.'
$pair = New-Pair 'overlap'
$overlap = $pair.Clone(); $overlap.IncomingPayloadDirectory = $pair.InstallDirectory
$rejected = $false
try { & $planner @overlap | Out-Null } catch { if (-not $_.Exception.Message.Contains('must not overlap')) { throw }; $rejected = $true }
Assert-True $rejected 'Overlapping directories were accepted.'
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class UpdatePlanAliasFixture {
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)]
    public static extern uint GetShortPathNameW(string path,StringBuilder output,uint size);
}
'@
$shortPath = [Text.StringBuilder]::new(32768)
$shortLength = [UpdatePlanAliasFixture]::GetShortPathNameW($pair.InstallDirectory,$shortPath,32768)
if ($shortLength -gt 0 -and $shortPath.ToString() -ne $pair.InstallDirectory) {
    $overlap.IncomingPayloadDirectory = $shortPath.ToString()
    $rejected = $false
    try { & $planner @overlap | Out-Null } catch { if (-not $_.Exception.Message.Contains('must not overlap')) { throw }; $rejected = $true }
    Assert-True $rejected 'DOS alias bypassed directory overlap protection.'
    $oldId = 'towavue-local-' + (Get-FileHash -LiteralPath (Join-Path $pair.InstallDirectory 'licenses/INSTALLED-FILES.json')).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText((Join-Path $pair.InstallDirectory 'towavue-install.ini'),"[installation]`r`nid=$oldId`r`ndirectory=$($shortPath.ToString())`r`n",[Text.Encoding]::Unicode)
    $aliasPlan = & $planner @pair | ConvertFrom-Json
    Assert-True ($aliasPlan.install_directory -eq $pair.InstallDirectory) 'A marker with an equivalent DOS directory alias was rejected.'
}
else { Write-Output 'SKIP: this fixture directory has no distinct DOS short path; alias normalization was not exercised.' }
Write-Output "PASS: read-only actions/metadata, replacement and user-file protection, repeat/cwd, twelve unsafe names, seven schema/identity cases, collision/extra payload, marker mismatch/encoding, lock/retry, overlap and junction refusal. Evidence: $trialRoot"

# Installed paths must survive insertions, removals and duplicate leaf names.
. (Join-Path $PSScriptRoot 'setup-companion-paths.ps1')
$slots = Read-TowavueCompanionSlots
$binding = Get-TowavueCompanionPath $slots 'BINDING.json'
Assert-True ($binding -ceq 'companion-records/0000-BINDING.json') 'Released binding moved.'
$added = Get-TowavueCompanionPath $slots 'catalog/new-material-v1/LICENSE'
$other = Get-TowavueCompanionPath $slots 'catalog/another-material-v1/LICENSE'
Assert-True ($added -cne $other -and $added -cmatch '^companion-records/p[0-9a-f]{16}-LICENSE$') 'New companion names collide.'
Assert-True ((Get-TowavueCompanionPath $slots 'catalog/new-material-v1/LICENSE') -ceq $added) 'Companion path depends on insertion order.'

# Exercise the final one-file batch as well as the parallel failure path.
$pair = New-Pair 'multi-batch'
$root = $pair.IncomingPayloadDirectory
for ($n = 0; $n -lt 248; $n++) { [IO.File]::WriteAllText((Join-Path $root "$n.txt"), 'test', $utf8) }
$records = @(Get-ChildItem -LiteralPath $root -File | ForEach-Object { Get-Record $root $_.Name })
Assert-True ($records.Count -eq 251) 'Unexpected batch fixture size.'
$pair.IncomingOwnershipId = Set-Inventory $root $records
& $planner @pair | Out-Null
Write-Trial (Join-Path $root '245.txt') 'changed'
Expect-Failure $pair 'differs from its recorded bytes'
Write-Output 'PASS: stable companion names, multi-batch inventory and changed-file rejection.'
