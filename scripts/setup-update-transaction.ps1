# Transaction primitive. The registered entry point persists the journal digest
# before Apply; callers retain recovery data until separately verified cleanup.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'setup-update-paths.ps1')
. (Join-Path $PSScriptRoot 'setup-update-registration.ps1')
if (-not ('TowavueUpdateFiles' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'setup-update-native.cs') }

function Get-UpdateStreamRecord($Stream) {
    $Stream.Position = 0
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $hash = [BitConverter]::ToString($sha.ComputeHash($Stream)).Replace('-','').ToLowerInvariant() }
    finally { $sha.Dispose(); $Stream.Position = 0 }
    return [pscustomobject]@{bytes=$Stream.Length;sha256=$hash}
}
function Test-UpdateRecord($Actual,$Expected) {
    if (-not $Actual -or -not $Expected) { return (-not $Actual -and -not $Expected) }
    return $Actual.bytes -eq $Expected.bytes -and $Actual.sha256 -ceq $Expected.sha256
}
function New-TowavueUpdateTransaction {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$InstallDirectory,
        [Parameter(Mandatory)][string]$IncomingPayloadDirectory,
        [Parameter(Mandatory)][string]$IncomingOwnershipId,
        [Parameter(Mandatory)][string]$NewUninstaller,
        [hashtable]$Registration,
        [switch]$WaitForHandoff
    )
    Write-Verbose 'Verifying installed and incoming file inventories. Large payloads can take several minutes.'
    $plan = & (Join-Path $PSScriptRoot 'get-setup-update-plan.ps1') -InstallDirectory $InstallDirectory -IncomingPayloadDirectory $IncomingPayloadDirectory -IncomingOwnershipId $IncomingOwnershipId -WaitForHandoff:$WaitForHandoff -AsObject
    $registrationRecord = if ($null -ne $Registration) { New-TowavueUpdateRegistrationRecord $plan $Registration } else { $null }
    if ($plan.schema_version -eq 2 -and -not $registrationRecord) { throw 'Production updates require a registered version transition.' }
    $NewUninstaller = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($NewUninstaller)
    # NSIS may inherit a DOS-short temporary directory. This caller-supplied
    # source is not an inventory name; expand it before the strict name check.
    Assert-LocalPath $NewUninstaller
    $NewUninstaller = [TowavueUpdatePaths]::Expand($NewUninstaller)
    $uninstaller = Get-Record (Split-Path -Parent $NewUninstaller) (Split-Path -Leaf $NewUninstaller)
    $uninstaller.name = 'Uninstall.exe'
    $directory = Join-Path (Split-Path -Parent $plan.install_directory) ('.towavue-update-' + [guid]::NewGuid().ToString('N'))
    Assert-LocalPath $directory
    New-Item -ItemType Directory -Path $directory | Out-Null
    $markerPath = Join-Path $directory 'new-marker.ini'
    [IO.File]::WriteAllText($markerPath,"[installation]`r`nid=$($plan.incoming_ownership_id)`r`ndirectory=$($plan.install_directory)`r`n",[Text.Encoding]::Unicode)
    $marker = Get-Record $directory 'new-marker.ini'
    $marker.name = 'towavue-install.ini'
    $entries = @($plan.actions) + @(
        [pscustomobject]@{name=$marker.name;action='replace';before=$plan.old_metadata[0];after=$marker},
        [pscustomobject]@{name=$uninstaller.name;action='replace';before=$plan.old_metadata[1];after=$uninstaller}
    )
    # Preserve stable entry indices; publication order is selected by the reader.
    $entries = @($entries | Where-Object { $_.name -ine 'towavue.exe' }) + @($entries | Where-Object { $_.name -ieq 'towavue.exe' })
    Write-Verbose 'Preparing independent recovery copies. Installed files have not been changed.'
    $sources = [Collections.Generic.List[string]]::new()
    $destinations = [Collections.Generic.List[string]]::new()
    $records = [Collections.Generic.List[object]]::new()
    for ($index = 0; $index -lt $entries.Count; $index++) {
        $entry = $entries[$index]
        if ($entry.action -eq 'keep' -and $entry.name -ine 'towavue.exe') { continue }
        $relative = $entry.name.Replace('/','\')
        if ($entry.before) {
            $sources.Add([IO.Path]::Combine($plan.install_directory,$relative))
            $destinations.Add([IO.Path]::Combine($directory,"$index.old"))
            $records.Add($entry.before)
        }
        if ($entry.after) {
            $source = switch ($entry.name) {
                'towavue-install.ini' { $markerPath }
                'Uninstall.exe' { $NewUninstaller }
                default { [IO.Path]::Combine($plan.incoming_directory,$relative) }
            }
            $sources.Add($source)
            $destinations.Add([IO.Path]::Combine($directory,"$index.new"))
            $records.Add($entry.after)
        }
    }
    $copy = [Delegate]::CreateDelegate([Action[string,string]],[TowavueUpdateFiles].GetMethod('Copy'))
    [TowavueUpdatePaths]::Stage($sources,$destinations,$records.bytes,$records.sha256,$copy)
    # Immutable journal, published only after every backup and staged file. The
    # independently retained digest detects corruption, not a hostile same user.
    # Older readers must not resume the two-guard retirement/publication protocol.
    $schema = if ($plan.schema_version -eq 2) { 4 } else { 3 }
    $journal = [ordered]@{schema_version=$schema;directory=$directory;plan=$plan;entries=$entries;registration=$registrationRecord}
    $journalPath = Join-Path $directory 'journal.json'
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes(($journal | ConvertTo-Json -Depth 12 -Compress))
    $stream = [IO.File]::Open($journalPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $stream.Write($bytes,0,$bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
    return [pscustomobject]@{TransactionDirectory=$directory;JournalSha256=(Get-FileHash -LiteralPath $journalPath).Hash.ToLowerInvariant()}
}

function Invoke-TowavueUpdateTransaction {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][ValidateSet('Apply','Rollback')][string]$Mode,
        [Parameter(Mandatory)][string]$TransactionDirectory,
        [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$JournalSha256,
        [hashtable]$ExpectedRegistration
    )
    $directory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TransactionDirectory).TrimEnd('\','/')
    Assert-LocalPath $directory
    $directory = [TowavueUpdatePaths]::Expand($directory)
    if ((Split-Path -Leaf $directory) -cnotmatch '^\.towavue-update-[0-9a-f]{32}$') { throw 'Invalid update transaction directory.' }
    $held = [Collections.Generic.List[IDisposable]]::new()
    Write-Verbose "Validating the retained $Mode journal and registration."
    try {
        $journalPath = Join-Path $directory 'journal.json'
        Assert-LocalPath $journalPath
        $journalStream = [IO.File]::Open($journalPath,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
        $held.Add($journalStream)
        if ((Get-UpdateStreamRecord $journalStream).sha256 -cne $JournalSha256) { throw 'Update journal identity differs.' }
        $reader = [IO.StreamReader]::new($journalStream,[Text.Encoding]::UTF8,$true,1024,$true)
        try { $journal = $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
        $install = $journal.plan.install_directory
        Assert-LocalPath $install
        if ($journal.schema_version -notin @(1,2,3,4) -or ($journal.schema_version -in @(2,4) -and -not $journal.registration) -or $journal.directory -cne $directory -or
            (Split-Path -Parent $install) -ine (Split-Path -Parent $directory) -or
            [TowavueUpdatePaths]::Expand($install) -ine $install -or $install -ieq $directory -or
            $journal.entries.Count -lt 2 -or $journal.entries[-1].name -ine 'towavue.exe' -or
            $journal.entries[-2].name -ine 'Uninstall.exe') { throw 'Update journal location or schema differs.' }
        if (($journal.schema_version -eq 4) -ne ($journal.plan.schema_version -eq 2) -or
            ($journal.schema_version -ne 4 -and $journal.plan.incoming_ownership_id -cnotmatch '^towavue-local-[0-9a-f]{64}$')) { throw 'Journal schema cannot describe this production version transition.' }
        if ($journal.registration) {
            $record = $journal.registration
            if ($record.InstallDirectory -cne $install -or $record.OwnershipId -cne $journal.plan.incoming_ownership_id -or
                $record.PreviousOwnershipId -cne $journal.plan.installed_ownership_id -or $record.SizeKiB -ne [Math]::Ceiling($journal.plan.incoming_bytes / 1024)) { throw 'Update registration does not match the file journal.' }
            if ($journal.schema_version -eq 4) {
                if ($journal.plan.schema_version -ne 2 -or $record.OwnershipId -cnotmatch '^towavue-release-[0-9a-f]{64}$' -or
                    $record.ProductVersion -cne $journal.plan.incoming_version -or $record.PreviousProductVersion -cne $journal.plan.installed_version) { throw 'Production versions do not match the file journal.' }
            } elseif ($journal.plan.schema_version -ne 1 -or $record.ProductVersion -or $record.PreviousProductVersion -or $record.OwnershipId -cnotmatch '^towavue-local-[0-9a-f]{64}$') { throw 'Legacy journal cannot perform a production version transition.' }
            Invoke-TowavueUpdateRegistration $record $Mode -VerifyOnly
        }
        if ($null -ne $ExpectedRegistration -and (-not $journal.registration -or
            $journal.registration.InstallDirectory -ine $ExpectedRegistration.InstallDirectory -or
            $journal.registration.RegistrySubKey -ine $ExpectedRegistration.RegistrySubKey -or
            $journal.registration.ShortcutPath -ine $ExpectedRegistration.ShortcutPath)) { throw 'Pending update belongs to another registration.' }
        if ($Mode -eq 'Apply') {
            Write-Verbose 'Rechecking installed and incoming files before changing the installation.'
            $plan = & (Join-Path $PSScriptRoot 'get-setup-update-plan.ps1') -InstallDirectory $install -IncomingPayloadDirectory $journal.plan.incoming_directory -IncomingOwnershipId $journal.plan.incoming_ownership_id -AsObject
            if (($plan | ConvertTo-Json -Depth 10 -Compress) -cne ($journal.plan | ConvertTo-Json -Depth 10 -Compress)) { throw 'Installed or incoming update snapshot changed.' }
        }
        $current = @{}
        $sources = @{}
        $restorePaths = @{}
        $names = @{}
        $unchanged = [Collections.Generic.List[int]]::new()
        Write-Verbose 'Verifying recovery files and acquiring installed-file handles.'
        for ($index = 0; $index -lt $journal.entries.Count; $index++) {
            $entry = $journal.entries[$index]
            if ($entry.name -notin @('Uninstall.exe','towavue-install.ini','licenses/INSTALLED-FILES.json')) { Assert-Name $entry.name }
            if ($names.ContainsKey($entry.name)) { throw 'Duplicate update journal target.' }
            $names.Add($entry.name,$true)
            if ($Mode -eq 'Apply' -and $entry.action -eq 'keep' -and $entry.name -ine 'towavue.exe' -and
                $entry.before -and (Test-UpdateRecord $entry.before $entry.after)) {
                $unchanged.Add($index)
                continue
            }
            foreach ($side in @('old','new')) {
                if ($entry.action -eq 'keep' -and $entry.name -ine 'towavue.exe') { break }
                $expected = if ($side -eq 'old') { $entry.before } else { $entry.after }
                if (-not $expected) { continue }
                $path = [IO.Path]::Combine($directory,"$index.$side")
                Assert-LocalPath $path
                $stream = [IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
                $held.Add($stream)
                if (-not (Test-UpdateRecord (Get-UpdateStreamRecord $stream) $expected)) { throw "Update recovery source differs: $index.$side" }
                $sources["$index.$side"] = $stream
            }
            $receiptPath = [IO.Path]::Combine($directory, "$index.published")
            $published = [TowavueUpdatePaths]::Inspect($receiptPath)
            if ($published) {
                if ($Mode -eq 'Apply') { throw 'Update transaction was already used; prepare a new one.' }
                $stream = [IO.File]::Open($receiptPath,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
                $held.Add($stream)
                $reader = [IO.StreamReader]::new($stream,[Text.Encoding]::ASCII,$false,1024,$true)
                try { if (-not $entry.after -or $reader.ReadToEnd() -cne $entry.after.sha256) { throw 'Invalid update publication receipt.' } }
                finally { $reader.Dispose() }
            }
            $retired = $false
            $rollbackRetired = $false
            foreach ($phase in @('apply','rollback')) {
                $path = [IO.Path]::Combine($directory, "$index.$phase-retired")
                if (-not [TowavueUpdatePaths]::Inspect($path)) { continue }
                if ($Mode -eq 'Apply') { throw 'Update transaction was already used; prepare a new one.' }
                $stream = [TowavueUpdatePaths]::OpenTarget($path,[IO.FileShare]::Delete)
                $held.Add($stream)
                $expected = if ($phase -eq 'apply') { $entry.before } else { $entry.after }
                $record = Get-UpdateStreamRecord $stream
                $oldGuard = $phase -eq 'rollback' -and $entry.name -in @('towavue.exe','Uninstall.exe') -and (Test-UpdateRecord $record $entry.before)
                if (-not (Test-UpdateRecord $record $expected) -and -not $oldGuard) { throw 'Retired update file differs; preserve it.' }
                $retired = $true
                if ($phase -eq 'apply') { $restorePaths[$index] = $path }
                if ($phase -eq 'rollback') { $rollbackRetired = $true }
            }
            $path = [IO.Path]::Combine($install, $entry.name.Replace('/','\'))
            $actual = $null
            if ([TowavueUpdatePaths]::Inspect($path)) {
                if ([TowavueUpdatePaths]::Expand($path) -ine $path) { throw 'Update target uses a short-name alias.' }
                # Deny new readers/writers, including executable image opens,
                # while permitting our same-volume namespace replacement.
                $stream = [TowavueUpdatePaths]::OpenTarget($path,[IO.FileShare]::Delete)
                $held.Add($stream)
                $actual = Get-UpdateStreamRecord $stream
            }
            $old = Test-UpdateRecord $actual $entry.before
            $new = Test-UpdateRecord $actual $entry.after
            $recoverableGap = $Mode -eq 'Rollback' -and -not $actual -and $retired -and (-not $published -or $rollbackRetired)
            if (-not $old -and ($Mode -eq 'Apply' -or (-not $new -and -not $recoverableGap)) -or
                ($Mode -eq 'Rollback' -and -not $actual -and $entry.before -and -not $retired)) { throw "Update target has an unknown state; preserve it: $($entry.name)" }
            if ($Mode -eq 'Rollback' -and -not $old -and $actual -and (Test-Path -LiteralPath (Join-Path $directory "$index.rollback-retired"))) { throw 'Rollback retirement is already occupied; preserve the target.' }
            if ($Mode -eq 'Rollback' -and -not $old -and $entry.before -and
                (-not $restorePaths[$index] -or -not (Test-Path -LiteralPath ([IO.Path]::GetDirectoryName($path)) -PathType Container))) { throw 'Original retired file or its parent is unavailable; preserve the installation.' }
            $current[$index] = $actual
        }
        if ($unchanged.Count) {
            $kept = @($journal.entries[$unchanged.ToArray()])
            $records = @($kept.before)
            [TowavueUpdatePaths]::HoldUnchanged($install,$directory,$unchanged.ToArray(),$kept.name,$records.bytes,$records.sha256,$held)
            foreach ($index in $unchanged) { $current[$index] = $journal.entries[$index].before }
        }
        # No installed-file mutation occurs before all source and target checks.
        $needsChange = $false
        for ($index = 0; $index -lt $journal.entries.Count; $index++) {
            $expected = if ($Mode -eq 'Apply') { $journal.entries[$index].after } else { $journal.entries[$index].before }
            if (-not (Test-UpdateRecord $current[$index] $expected)) { $needsChange = $true; break }
        }
        $appIndex = $journal.entries.Count - 1
        $uninstallerIndex = $journal.entries.Count - 2
        if (-not $needsChange -and $journal.registration) { Invoke-TowavueUpdateRegistration $journal.registration $Mode }
        $guardRetirements = @{}
        foreach ($index in @($uninstallerIndex,$appIndex)) {
            if (-not $needsChange -or -not $current[$index]) { continue }
            $phase = $Mode.ToLowerInvariant()
            if ($Mode -eq 'Rollback' -and -not $restorePaths[$index]) {
                # An interrupted first guard, a legacy journal, or a retry after
                # app restoration may still have the original at its target.
                if (-not (Test-UpdateRecord $current[$index] $journal.entries[$index].before)) { throw 'Original retired executable is unavailable; preserve the installation.' }
                $phase = 'apply'
            }
            $retirement = Join-Path $directory ("$index.$phase-retired")
            Assert-LocalPath $retirement
            if (Test-Path -LiteralPath $retirement) { throw 'Executable retirement is already occupied; preserve the target.' }
            $guardRetirements[$index] = $retirement
            if ($phase -eq 'apply') { $restorePaths[$index] = $retirement }
        }
        # Validate both retirement destinations before either move. Hide removal
        # first, then launch, before changing payload bytes; crashes release locks.
        Write-Verbose "$Mode verification complete. Applying file and registration changes; keep Setup open."
        foreach ($index in @($uninstallerIndex,$appIndex)) {
            if (-not $guardRetirements.ContainsKey($index)) { continue }
            $path = Join-Path $install $journal.entries[$index].name
            Assert-LocalPath $path
            [TowavueUpdateFiles]::Move($path,$guardRetirements[$index])
            $current[$index] = $null
        }
        # Restore/publish the uninstaller only after payload, registration and app
        # agree. The old uninstaller need not understand our pending marker.
        $publicationOrder = @(0..($journal.entries.Count - 1) | Where-Object { $_ -ne $appIndex -and $_ -ne $uninstallerIndex }) + @($appIndex,$uninstallerIndex)
        foreach ($index in $publicationOrder) {
            $entry = $journal.entries[$index]
            $expected = if ($Mode -eq 'Apply') { $entry.after } else { $entry.before }
            if (Test-UpdateRecord $current[$index] $expected) { continue }
            $path = [IO.Path]::Combine($install,$entry.name.Replace('/','\'))
            Assert-LocalPath $path
            $work = [IO.Path]::Combine($directory,'work-' + [guid]::NewGuid().ToString('N'))
            Write-Verbose "$Mode update file: $($entry.name)"
            if ($expected -and $Mode -eq 'Rollback') {
                # Restore the original object, including its hard links and
                # metadata, without allocating another file's worth of space.
                $work = $restorePaths[$index]
            } elseif ($expected) {
                # Preserve the old file's copied security/streams on replacement;
                # truncate only a private independent copy, never the target.
                $copySide = if ($entry.before) { 'old' } else { 'new' }
                [TowavueUpdateFiles]::Copy(([IO.Path]::Combine($directory,"$index.$copySide")),$work)
                $stream = [IO.File]::Open($work,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
                try {
                    if ($copySide -eq 'old') {
                        $stream.SetLength(0)
                        $sources["$index.new"].Position = 0
                        $sources["$index.new"].CopyTo($stream)
                    }
                    if (-not (Test-UpdateRecord (Get-UpdateStreamRecord $stream) $expected)) { throw 'Update work file differs.' }
                    $stream.Flush($true)
                } finally { $stream.Dispose() }
                $parent = [IO.Path]::GetDirectoryName($path)
                Assert-LocalPath $parent
                [IO.Directory]::CreateDirectory($parent) | Out-Null
            }
            # Legacy Windows rename cannot replace an open target. Retire its
            # name first while retaining its handle. Recovery accepts the gap
            # only when this exact retired file still has recorded bytes.
            if ($current[$index]) {
                $retirement = [IO.Path]::Combine($directory,"$index." + $Mode.ToLowerInvariant() + '-retired')
                Assert-LocalPath $retirement
                [TowavueUpdateFiles]::Move($path,$retirement)
            }
            if ($expected) {
                if ($index -eq $appIndex -and $journal.registration) { Invoke-TowavueUpdateRegistration $journal.registration $Mode }
                [TowavueUpdateFiles]::Move($work,$path)
                if ($Mode -eq 'Apply') {
                    $receiptWork = [IO.Path]::Combine($directory,'receipt-' + [guid]::NewGuid().ToString('N'))
                    $stream = [IO.File]::Open($receiptWork,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
                    try {
                        $bytes = [Text.Encoding]::ASCII.GetBytes($expected.sha256)
                        $stream.Write($bytes,0,$bytes.Length)
                        $stream.Flush($true)
                    } finally { $stream.Dispose() }
                    [IO.File]::Move($receiptWork,([IO.Path]::Combine($directory,"$index.published")))
                }
            }
        }
        $state = if ($journal.registration) {
            if ($Mode -eq 'Apply') { 'files_and_registration_applied' } else { 'files_and_registration_rolled_back' }
        } elseif ($Mode -eq 'Apply') { 'payload_applied_registration_pending' } else { 'payload_rolled_back' }
        return [pscustomobject]@{state=$state;transaction_directory=$directory;retained=$true}
    } finally {
        foreach ($handle in $held) { $handle.Dispose() }
    }
}
