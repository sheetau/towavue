[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
$root = Join-Path $repository ('target/tmp/setup-icon-refresh-' + [guid]::NewGuid().ToString('N'))
$private = Join-Path $root 'source'
$installed = Join-Path $root 'installed'
$incoming = Join-Path $root 'incoming'
$programs = Join-Path $root 'programs'
$shortcut = Join-Path $programs 'towavue.lnk'
$keyName = 'Software\towavue\InstallerTests\' + [guid]::NewGuid().ToString('N')
$productionKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\towavue'
$utf8 = [Text.UTF8Encoding]::new($false)
function Assert-True([bool]$Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
function Write-Text([string]$Path,[string]$Text) {
    [IO.Directory]::CreateDirectory((Split-Path -Parent $Path)) | Out-Null
    [IO.File]::WriteAllText($Path,$Text,$utf8)
}
# Exercise the real orchestration with only the production namespace redirected.
# Replace the native notification boundary with a recorder: no Explorer cache,
# real registration or user pin is touched by this test.
$sources = @('scripts/get-setup-update-plan.ps1','scripts/setup-update-paths.ps1','scripts/setup-update-native.cs','scripts/setup-update-registration.ps1','scripts/setup-update-transaction.ps1','scripts/setup-registered-update.ps1','packaging/windows/registration-state.ps1','packaging/windows/operation-lock.ps1','packaging/windows/UnicodeShellLink.cs')
foreach ($name in $sources) {
    Write-Text (Join-Path $private $name) ([IO.File]::ReadAllText((Join-Path $repository $name),$utf8).Replace($productionKey,$keyName))
}
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using Microsoft.Win32;
public static class TowavueShellNotification {
    public static string Install, Key, Version;
    public static bool CheckStable = true, FailDelivery;
    public static readonly List<string> Events = new List<string>();
    public static readonly List<string> Failures = new List<string>();
    private static void Check() {
        if (!CheckStable) return;
        try {
            foreach (string name in new[] { "towavue.exe", "Uninstall.exe" }) {
                using (var file = new FileStream(Path.Combine(Install,name),FileMode.Open,FileAccess.Read,FileShare.None)) { }
            }
            if (FileVersionInfo.GetVersionInfo(Path.Combine(Install,"towavue.exe")).ProductVersion != Version)
                throw new Exception("Notification preceded final executable publication.");
            using (var key = Registry.CurrentUser.OpenSubKey(Key)) {
                if (key == null || (string)key.GetValue("DisplayVersion") != Version || key.GetValue("TowavuePendingUpdate") != null)
                    throw new Exception("Notification preceded registration/recovery completion.");
            }
        } catch (Exception error) { Failures.Add(error.Message); throw; }
    }
    public static void Associations(uint change,uint flags,IntPtr first,IntPtr second) {
        Check();
        if (FailDelivery) throw new Exception("Injected notification failure");
        if (change != 0x08000000 || flags != 0x3000 || first != IntPtr.Zero || second != IntPtr.Zero)
            Failures.Add("Invalid association event arguments.");
        Events.Add("associations");
    }
    public static void Item(uint change,uint flags,string path,IntPtr second) {
        Check();
        if (change != 0x2000 || flags != 0x3005 || second != IntPtr.Zero)
            Failures.Add("Invalid Unicode item event arguments.");
        Events.Add(path);
    }
}
'@
$entry = Join-Path $private 'scripts/setup-registered-update.ps1'
. $entry
foreach ($directory in @($installed,$incoming)) {
    [IO.Directory]::CreateDirectory((Join-Path $directory 'licenses')) | Out-Null
    $version = if ($directory -eq $installed) { '1.0.6' } else { '1.0.7' }
    $source = 'using System.Reflection; [assembly: AssemblyFileVersion("'+$version+'")] [assembly: AssemblyInformationalVersion("'+$version+'")] public static class Fixture'+[guid]::NewGuid().ToString('N')+' { public static void Main() {} }'
    $sourcePath = Join-Path $root ('fixture-' + $version + '.cs')
    Write-Text $sourcePath $source
    $compiler = Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
    & $compiler /nologo /target:winexe ('/out:' + (Join-Path $directory 'towavue.exe')) $sourcePath
    if ($LASTEXITCODE -ne 0) { throw 'Generated version fixture compilation failed.' }
    Write-Text (Join-Path $directory 'support.txt') $version
    $files = @(Get-ChildItem -LiteralPath $directory -File | ForEach-Object { [ordered]@{name=$_.Name;bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant()} })
    $inventory = Join-Path $directory 'licenses/INSTALLED-FILES.json'
    Write-Text $inventory ([ordered]@{schema_version=2;channel='stable';platform='windows-x64';product_version=$version;files=$files} | ConvertTo-Json -Depth 5)
    $identity = 'towavue-release-' + (Get-FileHash -LiteralPath $inventory).Hash.ToLowerInvariant()
    if ($directory -eq $installed) {
        $oldId = $identity
        [IO.File]::WriteAllText((Join-Path $installed 'towavue-install.ini'),"[installation]`r`nid=$identity`r`ndirectory=$installed`r`n",[Text.Encoding]::Unicode)
        Write-Text (Join-Path $installed 'Uninstall.exe') 'old uninstaller fixture; never executed'
    } else { $newId = $identity }
}
[IO.Directory]::CreateDirectory($programs) | Out-Null
$newUninstaller = Join-Path $root 'new-uninstaller.exe'
Write-Text $newUninstaller 'new uninstaller fixture; never executed'
$registration = @{RegistrySubKey=$keyName;ShortcutPath=$shortcut}
$arguments = @{InstallDirectory=$installed;RegistrySubKey=$keyName;ShortcutPath=$shortcut;OwnershipId=$oldId;SizeKiB=10;ProductVersion='1.0.6'}
$pair = @{InstallDirectory=$installed;Registration=$registration;IncomingPayloadDirectory=$incoming;IncomingOwnershipId=$newId;NewUninstaller=$newUninstaller}
[TowavueShellNotification]::Install = $installed
[TowavueShellNotification]::Key = $keyName
[TowavueShellNotification]::Version = '1.0.6'
function Assert-Refresh {
    Assert-True ([TowavueShellNotification]::Failures.Count -eq 0) ('Unsafe notification: ' + ([TowavueShellNotification]::Failures -join '; '))
    $expected = @('associations',(Join-Path $installed 'towavue.exe'),$shortcut) -join '|'
    Assert-True (([TowavueShellNotification]::Events -join '|') -ceq $expected) 'Missing, duplicate or premature Shell notifications.'
    [TowavueShellNotification]::Events.Clear()
}
$base = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,[Microsoft.Win32.RegistryView]::Registry64)
try {
    Invoke-TowavueRegistration @arguments -Mode Install | Out-Null
    Assert-Refresh
    $shortcutHash = (Get-FileHash -LiteralPath $shortcut).Hash

    # Registration changes occur while the executable is absent. A failed
    # publication must not expose that state to the Shell cache.
    $transactionPath = Join-Path $private 'scripts/setup-update-transaction.ps1'
    $original = [IO.File]::ReadAllText($transactionPath,$utf8)
    $boundary = 'if ($index -eq $appIndex -and $journal.registration) { Invoke-TowavueUpdateRegistration $journal.registration $Mode }'
    Assert-True ($original.Contains($boundary)) 'Missing application publication boundary.'
    Write-Text $transactionPath ($original.Replace($boundary,($boundary + "; if (`$index -eq `$appIndex) { throw 'Injected publication interruption' }")))
    . $entry
    $failed = $false
    try { Invoke-TowavueRegisteredUpdate @pair -Mode Apply | Out-Null } catch {
        if (-not $_.Exception.Message.Contains('Injected publication interruption')) { throw }
        $failed = $true
    }
    Assert-True $failed 'Publication interruption did not execute.'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $installed 'towavue.exe'))) 'Fixture did not reach the missing-executable gap.'
    Assert-True ([TowavueShellNotification]::Events.Count -eq 0 -and [TowavueShellNotification]::Failures.Count -eq 0) 'Interrupted publication notified Shell.'
    Write-Text $transactionPath $original
    . $entry
    Invoke-TowavueRegisteredUpdate -Mode Rollback -InstallDirectory $installed -Registration $registration | Out-Null
    Assert-Refresh
    Invoke-TowavueRegisteredUpdate -Mode Rollback -InstallDirectory $installed -Registration $registration | Out-Null
    Assert-True ([TowavueShellNotification]::Events.Count -eq 0) 'No-op recovery notified Shell.'

    [TowavueShellNotification]::Version = '1.0.7'
    Invoke-TowavueRegisteredUpdate @pair -Mode Apply | Out-Null
    Assert-Refresh
    Assert-True ((Get-FileHash -LiteralPath $shortcut).Hash -ceq $shortcutHash) 'Update rewrote the owned shortcut.'

    # A delivery failure after commit must not turn success into a failed update
    # or recreate a recovery marker. All stability checks still execute.
    [TowavueShellNotification]::FailDelivery = $true
    $warnings = @()
    Send-TowavueShellRefresh $installed $keyName $shortcut -WarningVariable warnings -WarningAction SilentlyContinue
    [TowavueShellNotification]::FailDelivery = $false
    Assert-True ($warnings.Count -eq 1 -and "$warnings" -like '*Injected notification failure*') 'Delivery failure was not reported as a warning.'
    Assert-True ([TowavueShellNotification]::Failures.Count -eq 0) 'Committed files became unavailable.'

    # Ordinary test/evaluation namespaces never invalidate the real Shell cache.
    . (Join-Path $repository 'packaging/windows/registration-state.ps1')
    Send-TowavueShellRefresh $installed $keyName $shortcut
    Assert-True ([TowavueShellNotification]::Events.Count -eq 0) 'Private registration notified the production Shell.'
    Write-Output "PASS: post-publication Shell notifications, missing-executable interruption without notification, readable files and cleared recovery marker before Apply/Rollback refresh, unchanged shortcut, no-op recovery and best-effort delivery. Recorder only; no physical taskbar-cache proof. Evidence: $root"
} finally {
    # Only the generated GUID namespace is removed; retain fixture files as evidence.
    $base.DeleteSubKeyTree($keyName,$false)
    $base.Dispose()
}
