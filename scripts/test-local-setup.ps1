[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BuildDirectory,
    [Parameter(Mandatory)][string]$SourceCompanion,
    [Parameter(Mandatory)][string]$NsisArchive,
    [string]$InputManifest
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'application-license.ps1')
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$BuildDirectory = (Resolve-Path -LiteralPath $BuildDirectory).Path
$SourceCompanion = (Resolve-Path -LiteralPath $SourceCompanion).Path
$NsisArchive = (Resolve-Path -LiteralPath $NsisArchive).Path
$build = Get-Content -LiteralPath (Join-Path $BuildDirectory 'BUILD.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$manifestPath = if ($InputManifest) { (Resolve-Path -LiteralPath $InputManifest).Path } else { Join-Path $repositoryRoot 'docs/setup-inputs.json' }
$pins = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
$production = $pins.schema_version -eq 2
$payload = Join-Path $BuildDirectory 'payload'
$licenses = Join-Path $payload 'licenses'
$inventoryPath = Join-Path $licenses 'INSTALLED-FILES.json'
$inventory = Get-Content -LiteralPath $inventoryPath -Raw -Encoding UTF8 | ConvertFrom-Json
$trialRoot = Join-Path $repositoryRoot ('target/tmp/local-setup-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $trialRoot | Out-Null
function Assert-True([bool]$Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-File([string]$Path,$Record) {
    Assert-True ((Get-Item -LiteralPath $Path).Length -eq $Record.bytes -and (Get-FileHash -LiteralPath $Path).Hash -eq $Record.sha256) "File identity mismatch: $Path"
}
Assert-File $SourceCompanion $pins.companion
$setup = Join-Path $BuildDirectory $build.setup.name
Assert-File $setup $build.setup
if ($production) {
    Assert-True ($inventory.schema_version -eq 2 -and $inventory.product_version -ceq $pins.release_version -and $inventory.source_commit -ceq $pins.source_commit -and $inventory.channel -ceq 'stable' -and $inventory.platform -ceq 'windows-x64') 'Production inventory identity differs.'
    Assert-True ([Diagnostics.FileVersionInfo]::GetVersionInfo($setup).ProductVersion -ceq $pins.release_version) 'Production Setup version differs.'
    Assert-True ($build.setup.name -ceq ('towavue-' + $pins.release_version + '-windows-x64-setup.exe')) 'Production Setup filename differs.'
}
$actual = @(Get-ChildItem -LiteralPath $payload -File -Recurse -Force)
Assert-True ($actual.Count -eq $inventory.files.Count + 1 -and $actual.Count -eq $build.payload_files) 'Installed payload coverage mismatch.'
$names = @{}
foreach ($file in $inventory.files) { $names.Add($file.name,$true); Assert-File (Join-Path $payload $file.name) $file }
$names.Add('licenses/INSTALLED-FILES.json',$true)
foreach ($file in $actual) { Assert-True ($names.ContainsKey($file.FullName.Substring($payload.Length + 1).Replace('\','/'))) 'Unexpected payload file.' }
foreach ($file in $inventory.build_sources) {
    $sourcePath = if ($production -and $file.name -eq 'docs/release-setup-inputs.json') { $manifestPath } else { Join-Path $repositoryRoot $file.name }
    Assert-File $sourcePath $file
}
Assert-File (Join-Path $BuildDirectory 'operation-lock.ps1') @($inventory.build_sources | Where-Object { $_.name -eq 'packaging/windows/operation-lock.ps1' })[0]
foreach ($name in @('scripts/get-setup-update-plan.ps1','scripts/setup-update-paths.ps1','scripts/setup-update-native.cs','scripts/setup-update-registration.ps1','scripts/setup-update-transaction.ps1','scripts/setup-registered-update.ps1','packaging/windows/registration-state.ps1','packaging/windows/operation-lock.ps1','packaging/windows/update.ps1')) {
    Assert-File (Join-Path $BuildDirectory "update/$name") @($inventory.build_sources | Where-Object { $_.name -eq $name })[0]
}
foreach ($name in @('registration.ps1','registration-state.ps1','UnicodeShellLink.cs')) {
    $record = @($inventory.build_sources | Where-Object { $_.name -eq "packaging/windows/$name" })[0]
    Assert-File (Join-Path $BuildDirectory "registration/$name") $record
}
$bindingEntry = @($inventory.companion_entries | Where-Object { $_.companion -eq 'BINDING.json' })
Assert-True ($bindingEntry.Count -eq 1) 'Missing original candidate binding.'
$bindingPath = Join-Path $licenses $bindingEntry[0].installed
Assert-File $bindingPath $pins.binding
$binding = Get-Content -LiteralPath $bindingPath -Raw -Encoding UTF8 | ConvertFrom-Json
Assert-TowavueCodecPolicy $pins.release_version $binding.files
Assert-True ($binding.files.Count -eq (1 + (Get-TowavueRuntimeCount $pins.release_version))) 'Wrong binary count.'
foreach ($file in $binding.files) { Assert-File (Join-Path $payload $file.name) $file }

Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
$installerSourcePath = Join-Path $licenses 'INSTALLER-SOURCES.zip'
Assert-True ($build.installer_sources.name -eq 'INSTALLER-SOURCES.zip') 'Missing installer source binding.'
Assert-File $installerSourcePath $build.installer_sources
function Assert-SourceArchive([string]$Path) {
    $sources = @{}
    foreach ($record in $inventory.build_sources) { $sources.Add($record.name,$record) }
    $zip = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        Assert-True ($zip.Entries.Count -eq $sources.Count + 1) 'Installer source coverage mismatch.'
        $seen = @{}
        foreach ($entry in $zip.Entries) {
            Assert-True (-not $seen.ContainsKey($entry.FullName)) 'Duplicate installer source.'
            $seen.Add($entry.FullName,$true)
            if ($entry.FullName -eq 'SOURCES.json') {
                $reader = [IO.StreamReader]::new($entry.Open(),[Text.Encoding]::UTF8)
                try { $manifest = $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
                Assert-True (($manifest | ConvertTo-Json -Depth 5 -Compress) -eq ($inventory.build_sources | ConvertTo-Json -Depth 5 -Compress)) 'Installer source manifest differs.'
                continue
            }
            Assert-True ($sources.ContainsKey($entry.FullName)) 'Unknown installer source.'
            $record = $sources[$entry.FullName]
            $stream = $entry.Open()
            $sha = [Security.Cryptography.SHA256]::Create()
            try { $hash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') }
            finally { $sha.Dispose(); $stream.Dispose() }
            Assert-True ($entry.Length -eq $record.bytes -and $hash -eq $record.sha256) 'Installer source bytes differ.'
        }
        Assert-True ($seen.ContainsKey('SOURCES.json')) 'Installer source manifest missing.'
    }
    finally { $zip.Dispose() }
}
Assert-SourceArchive $installerSourcePath
foreach ($mutation in @('missing','changed','duplicate','manifest')) {
    $changedArchive = Join-Path $trialRoot "sources-$mutation.zip"
    Copy-Item -LiteralPath $installerSourcePath -Destination $changedArchive
    $zip = [IO.Compression.ZipFile]::Open($changedArchive,[IO.Compression.ZipArchiveMode]::Update)
    try {
        $name = if ($mutation -eq 'manifest') { 'SOURCES.json' } else { 'packaging/windows/setup.nsi' }
        if ($mutation -ne 'duplicate') { $zip.GetEntry($name).Delete() }
        if ($mutation -ne 'missing') {
            $writer = [IO.StreamWriter]::new($zip.CreateEntry($name).Open())
            try { $writer.Write('[]') } finally { $writer.Dispose() }
        }
    }
    finally { $zip.Dispose() }
    $rejected = $false
    try { Assert-SourceArchive $changedArchive } catch { $rejected = $true }
    Assert-True $rejected "Invalid installer source archive accepted: $mutation"
}
$profile = Get-TowavueLicenseProfile $pins.release_version
$policyName = 'catalog/materials/app-materials-v2/CODEC-PATENTS.txt'
$archive = [IO.Compression.ZipFile]::OpenRead($SourceCompanion)
try {
    if ('CODEC-PATENTS.txt' -in $profile.materials) {
        $reader = [IO.StreamReader]::new($archive.GetEntry('START-HERE.html').Open(),[Text.Encoding]::UTF8)
        try { $guide = $reader.ReadToEnd() } finally { $reader.Dispose() }
        Assert-True ($guide.Contains('href="' + $policyName + '">codec patent position</a>')) 'Source guide omits the codec patent position.'
    }
    $selected = @{}
    foreach ($entry in $archive.Entries) {
        if (($entry.FullName -eq 'BINDING.json' -or $entry.FullName.StartsWith('catalog/')) -and
            $entry.FullName -notmatch '\.(tar|gz|xz|tgz|lz|zst|crate)$') { $selected.Add($entry.FullName,$entry) }
    }
    Assert-True ($selected.Count -eq $inventory.companion_entries.Count) 'Missing non-archive original.'
    $originalNames = @{}
    foreach ($mapping in $inventory.companion_entries) {
        Assert-True ($selected.ContainsKey($mapping.companion)) 'Unknown companion mapping.'
        $originalNames.Add($mapping.companion,$true)
        $entry = $selected[$mapping.companion]
        $stream = $entry.Open()
        $sha = [Security.Cryptography.SHA256]::Create()
        try { $hash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') }
        finally { $sha.Dispose(); $stream.Dispose() }
        Assert-File (Join-Path $licenses $mapping.installed) @{bytes=$entry.Length;sha256=$hash}
    }
    Assert-True ($originalNames.ContainsKey('catalog/materials/app-materials-v2/TOWAVUE-RUST-RUNTIME-NOTICES.zip')) 'Required Rust runtime notice ZIP was omitted.'
}
finally { $archive.Dispose() }
$html = Get-Content -LiteralPath (Join-Path $licenses 'START-HERE.html') -Raw -Encoding UTF8
foreach ($name in $profile.materials) {
    $original = 'catalog/materials/app-materials-v2/' + $name
    Assert-True ($originalNames.ContainsKey($original)) "Required application license material was omitted: $name"
    $mapping = @($inventory.companion_entries | Where-Object companion -ceq $original)[0]
    Assert-True ($html.Contains('href="' + $mapping.installed + '"')) "Application license material has no guide link: $name"
    if ($original -ceq $policyName) {
        Assert-True ($html.Contains('href="' + $mapping.installed + '">codec patent position</a>')) 'Installed guide omits the codec patent position.'
        $policy = @($inventory.build_sources | Where-Object name -ceq $name)
        Assert-True ($policy.Count -eq 1) 'Installer sources must contain one codec patent statement.'
        Assert-File (Join-Path $licenses $mapping.installed) $policy[0]
    }
}
if ($profile.id -eq 'Apache-2.0') {
    Assert-True (-not $originalNames.ContainsKey('catalog/materials/app-materials-v2/LICENSE-MIT')) 'Current application kit includes the historical MIT option.'
    Assert-True ($html.Contains('towavue is Apache-2.0.') -and -not $html.Contains('towavue is MIT OR Apache-2.0.')) 'Installed application license is stale.'
    $sourceNames = @($inventory.build_sources | ForEach-Object name)
    Assert-True ('NOTICE' -in $sourceNames -and 'scripts/application-license.ps1' -in $sourceNames) 'Installer source archive omits current notice or license helper.'
}
$links = [regex]::Matches($html,'href="([^"]+)"')
foreach ($link in $links) {
    $relative = [uri]::UnescapeDataString($link.Groups[1].Value)
    if ($production -and $relative.StartsWith('https://')) {
        Assert-True ($relative -ceq ('https://github.com/sheetau/towavue/releases/download/v' + $pins.release_version + '/' + $pins.companion.name)) 'Wrong public source URL.'
        continue
    }
    $path = [IO.Path]::GetFullPath((Join-Path $licenses $relative))
    Assert-True ($path.StartsWith($licenses + '\',[StringComparison]::OrdinalIgnoreCase) -and (Test-Path -LiteralPath $path -PathType Leaf)) 'Guide link is missing or escapes installed licenses.'
}
Assert-True ($html.Contains($pins.companion.name) -and $html.Contains($pins.companion.sha256)) 'Source companion identity is not visible.'
Assert-True ($html.Contains('href="INSTALLER-SOURCES.zip"') -and $html.Contains($build.installer_sources.sha256)) 'Installer source identity/link is not visible.'
$include = Get-Content -LiteralPath (Join-Path $BuildDirectory 'payload.nsh') -Raw -Encoding UTF8
$installed = [regex]::Matches($include,'(?m)^  File "\$\{TRIAL_ROOT\}\\payload\\([^"]+)"$')
$removed = [regex]::Matches($include,'(?m)^  Delete "\$INSTDIR\\([^"]+)"$')
Assert-True ($installed.Count -eq $names.Count -and $removed.Count -eq $names.Count) 'Installer/deletion inventory count differs.'
foreach ($matches in @($installed,$removed)) {
    $seen = @{}
    foreach ($match in $matches) {
        $name = $match.Groups[1].Value.Replace('\','/')
        Assert-True ($names.ContainsKey($name)) 'Generated installer owns an unexpected path.'
        $seen.Add($name,$true)
    }
}
$ownershipPrefix = if ($production) { 'towavue-release-' } else { 'towavue-local-' }
Assert-True ($include.Contains($ownershipPrefix + (Get-FileHash -LiteralPath $inventoryPath).Hash.ToLowerInvariant())) 'Ownership marker is not bound to this payload inventory.'
if ($production) { Assert-True ($html.Contains('Windows 11 x64') -and -not $html.Contains('no public download URL')) 'Production source guide is stale.' }

function Invoke-Probe([string]$Arguments,[int]$Expected) {
    $process = Start-Process -FilePath $setup -ArgumentList $Arguments -WorkingDirectory $trialRoot -WindowStyle Hidden -PassThru
    [void]$process.Handle
    if (-not $process.WaitForExit(15000)) { throw "Read-only Setup probe still running; do not restart: PID $($process.Id), start UTC $($process.StartTime.ToUniversalTime().ToString('o'))." }
    Assert-True ($process.ExitCode -eq $Expected) "Wrong read-only Setup result: $($process.ExitCode), expected $Expected : $Arguments"
}
$destination = Join-Path $trialRoot 'must-not-be-installed'
Invoke-Probe "/S /CHECKONLY /CHECKPATH=$destination" 0
Invoke-Probe ('/S /CHECKONLY /CHECKPATH=' + [IO.Path]::GetPathRoot($trialRoot)) 2
Invoke-Probe '/S /CHECKONLY /CHECKPATH=\\localhost\not-a-towavue-test' 2
Invoke-Probe ('/S /CHECKONLY /CHECKPATH=' + (Join-Path $trialRoot ('x' * 100))) 2
Invoke-Probe "/S /D=$destination" 2
Assert-True (-not (Test-Path -LiteralPath $destination)) 'Read-only/silent-refusal probe installed application files.'
# Inspect the packaged reader/package only. Never pass Install on the host.
$package = Join-Path $BuildDirectory 'prerequisite/vc_redist.x64.exe'
$readerPath = Join-Path $BuildDirectory 'prerequisite/scripts/get-vc-redist-status.ps1'
$before = & $readerPath -PackagePath $package | ConvertFrom-Json
Assert-True $before.package_verified 'Packaged Microsoft binary was not verified.'
function Start-SetupInspection([string]$HostPath, [string]$Arguments, [string]$Stdout, [string]$Stderr) {
    # Match Setup: let each Windows PowerShell host find its own built-in
    # modules. PowerShell 7's search path can hide Get-FileHash from 5.1.
    $saved = [Environment]::GetEnvironmentVariable('PSModulePath','Process')
    try {
        [Environment]::SetEnvironmentVariable('PSModulePath',$null,'Process')
        Start-Process -FilePath $HostPath -ArgumentList $Arguments -WorkingDirectory $trialRoot -WindowStyle Hidden -PassThru -RedirectStandardOutput $Stdout -RedirectStandardError $Stderr
    } finally {
        [Environment]::SetEnvironmentVariable('PSModulePath',$saved,'Process')
    }
}
foreach ($relative in @('System32','SysWOW64')) {
    $powershell = Join-Path $env:SystemRoot "$relative/WindowsPowerShell/v1.0/powershell.exe"
    $wrapper = Join-Path $BuildDirectory 'prerequisite/scripts/prerequisite.ps1'
    $arguments = '-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "{0}" -Mode Inspect -PackagePath "{1}"' -f $wrapper,$package
    $process = Start-SetupInspection $powershell $arguments (Join-Path $trialRoot "$relative-inspect.txt") (Join-Path $trialRoot "$relative-error.txt")
    [void]$process.Handle
    if (-not $process.WaitForExit(15000)) { throw "Read-only prerequisite still running; do not restart: PID $($process.Id), start UTC $($process.StartTime.ToUniversalTime().ToString('o'))." }
    $expected = if ($before.state -eq 'satisfied') { 0 } elseif ($before.state -eq 'required') { 10 } else { 20 }
    Assert-True ($process.ExitCode -eq $expected) 'Packaged prerequisite wrapper differs from the registry reader.'
    $registrationWrapper = Join-Path $BuildDirectory 'registration/registration.ps1'
    $ownership = $ownershipPrefix + (Get-FileHash -LiteralPath $inventoryPath).Hash.ToLowerInvariant()
    $sizeKiB = [int][Math]::Ceiling($build.payload_bytes / 1024)
    $registrationArguments = '-STA -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "{0}" -Mode Inspect -InstallDirectory "{1}" -OwnershipId {2} -SizeKiB {3}' -f $registrationWrapper,$payload,$ownership,$sizeKiB
    if ($production) { $registrationArguments += ' -ProductVersion ' + $pins.release_version }
    $registrationOutput = Join-Path $trialRoot "$relative-registration.txt"
    $process = Start-SetupInspection $powershell $registrationArguments $registrationOutput (Join-Path $trialRoot "$relative-registration-error.txt")
    [void]$process.Handle
    if (-not $process.WaitForExit(15000)) { throw "Read-only registration still running; do not restart: PID $($process.Id), start UTC $($process.StartTime.ToUniversalTime().ToString('o'))." }
    if ($process.ExitCode -eq 20 -and (Get-Content -LiteralPath $registrationOutput -Raw -Encoding UTF8).Contains('existing registration or shortcut')) {
        Write-Output 'SKIP: the real per-user registration destination is occupied; its read-only refusal is expected. No registration was changed.'
    }
    else { Assert-True ($process.ExitCode -eq 0) 'Packaged read-only registration preflight failed.' }
}
$after = & $readerPath -PackagePath $package | ConvertFrom-Json
Assert-True (($before | ConvertTo-Json -Compress) -eq ($after | ConvertTo-Json -Compress)) 'Live prerequisite state changed during read-only inspection.'
foreach ($name in @('get-vc-redist-status.ps1','vc-redist-state.ps1','prerequisite.ps1')) {
    $original = if ($name -eq 'prerequisite.ps1') { Join-Path $repositoryRoot 'packaging/windows/prerequisite.ps1' } else { Join-Path $PSScriptRoot $name }
    Assert-True ((Get-FileHash -LiteralPath $original).Hash -eq (Get-FileHash -LiteralPath (Join-Path $BuildDirectory "prerequisite/scripts/$name")).Hash) 'Staged prerequisite script differs from its source.'
}
# Reject altered/missing inputs before output, without compiling another installer.
$runtime = Join-Path $trialRoot 'runtime'
New-Item -ItemType Directory -Path $runtime | Out-Null
foreach ($file in $binding.files) {
    if ($file.name -ne 'towavue.exe') { Copy-Item -LiteralPath (Join-Path $payload $file.name) -Destination (Join-Path $runtime $file.name) }
}
$badInput = Join-Path $trialRoot 'invalid-input.bin'
[IO.File]::WriteAllText($badInput,'Deliberately invalid local Setup input.',[Text.UTF8Encoding]::new($false))
$builder = Join-Path $PSScriptRoot 'build-local-setup.ps1'
$arguments = @{Executable=(Join-Path $payload 'towavue.exe');RuntimeDirectory=$runtime;SourceCompanion=$SourceCompanion;VcRedist=$package;NsisArchive=$NsisArchive;OutputDirectory=(Join-Path $trialRoot 'rejected-output')}
if ($InputManifest) { $arguments.InputManifest = $manifestPath }
$failures = @(
    @{field='OutputDirectory';value=$BuildDirectory;message='Use a fresh Setup output directory.'},
    @{field='OutputDirectory';value=(Join-Path $runtime 'nested-output');message='Setup output overlaps an input.'},
    @{field='SourceCompanion';value=(Join-Path $trialRoot 'missing.zip');message='Missing Setup input:'},
    @{field='SourceCompanion';value=$badInput;message='Setup input identity mismatch:'},
    @{field='NsisArchive';value=$badInput;message='Setup input identity mismatch:'},
    @{field='Executable';value=$badInput;message=$(if ($production) { 'Production Setup and executable versions differ.' } else { 'Setup input identity mismatch:' })},
    @{field='VcRedist';value=$badInput;message='VC redistributable package identity mismatch.'}
)
foreach ($failure in $failures) {
    $invocation = $arguments.Clone()
    $invocation[$failure.field] = $failure.value
    $rejected = $false
    try { & $builder @invocation | Out-Null }
    catch { if (-not $_.Exception.Message.StartsWith($failure.message)) { throw }; $rejected = $true }
    Assert-True $rejected "Bad Setup input accepted: $($failure.field)"
    Assert-True (-not (Test-Path -LiteralPath $arguments.OutputDirectory)) 'Rejected input produced an output directory.'
}
$extra = Join-Path $runtime 'unlisted-user-file.txt'
[IO.File]::WriteAllText($extra,'Preserve this extra file.',[Text.UTF8Encoding]::new($false))
$rejected = $false
try { & $builder @arguments | Out-Null }
catch { if ($_.Exception.Message -ne 'Setup runtime coverage mismatch.') { throw }; $rejected = $true }
Assert-True ($rejected -and -not (Test-Path -LiteralPath $arguments.OutputDirectory)) 'Extra runtime entry accepted or output created.'
Assert-True ([IO.File]::ReadAllText($extra) -eq 'Preserve this extra file.') 'Rejected runtime input was changed.'
foreach ($file in $binding.files) { Assert-File (Join-Path $payload $file.name) $file }
Assert-File $setup $build.setup
Assert-File $SourceCompanion $pins.companion
Write-Output "PASS: $($binding.files.Count) binary hashes, $($selected.Count) original mappings/bytes, $($links.Count) guide links (local targets and exact source URL, no network fetch), $($names.Count) explicit install/delete paths, eight input rejections, five non-installing Setup probes and read-only packaged prerequisite inspection. Evidence: $trialRoot"
Write-Output "PASS: $($inventory.build_sources.Count) exact installer source files, source manifest, installed archive link/hash and four archive mutation refusals."
Write-Output 'SKIP: actual application installation, native prerequisite UI/UAC/reboot and self-copy uninstall require an isolated supported-Windows environment. No application or redistributable was installed.'
