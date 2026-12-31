# Release assembly

Production releases target Windows 11 x64. EXE and Setup currently have no Authenticode signature by owner decision; update metadata is independently signed with the retained RSA-4096 key. This guide covers subsequent releases as well as the initial assembly. Verify publication state against GitHub before a release. The publisher creates a draft; the owner publishes it.

Before publishing, verify all three local phases and a successful GitHub CI run on the exact release commit. The automatic `main` run normally suffices. Follow the [CI guidelines](DEVELOPMENT.md#continuous-integration) for changes that warrant a Full run or if automatic CI skipped the release commit.

For release testing, prioritize the exact Setup intended for distribution on a clean Windows 11 x64 machine or VM without development tools. Check installation, first launch and media playback. Test upgrades separately from the previous release. Record which environments and scenarios you verified, including any unavailable checks.

## Application license from 1.0.2

Releases from 1.0.2 onward use Apache-2.0 for towavue's own code. When updating the workspace version, refresh Cargo.lock and its SHA-256 in `docs/rust-license-inputs.json`. Review any changed vendored files against their recorded hashes and run `scripts/test-rust-notices.ps1` to verify the notice inputs. The assembler checks the license against the release version. Existing releases and pinned historical material manifests retain their original MIT OR Apache-2.0 terms.

The generated application kit contains LICENSE-APACHE and NOTICE; the installed guide links to both. Installer sources include the same current notice and license, plus clearly identified historical license records needed by evaluation inputs. The original MIT text is retained byte-for-byte under third-party/towavue-legacy/, not offered for current changes. Third-party license alternatives, sources and attribution notices remain unchanged.

After changing license packaging, run `scripts/test-application-license.ps1 -PreparedDirectory <retained-release-build>` for material-only fixtures, then `test-local-setup.ps1` on the exact new Setup during release qualification. The latter checks the installed NOTICE, guide links and installer-source coverage. Material fixtures do not qualify a new release executable.

## Codec patent statement from 1.1.0

[CODEC-PATENTS.txt](../CODEC-PATENTS.txt) states the project's position on its distribution of towavue for Windows. Keep it separate from LICENSE-APACHE, NOTICE and the original third-party terms.

1. Check the DLLs in the actual Setup payload and their imports against the FFmpeg build flags and playback/export paths, including software fallbacks. Use the [package audit](native-runtime-package-audit.json) for package origins and the [link audit](native-lcms-link-audit.json) for the rebuilt avcodec candidate. Revisit the statement if the implementation, supplier, delivery method, distribution territories or activities change.
2. Require `--disable-libopenh264`, the native H.264 decoder and `h264_mf`. Reject OpenH264 in runtime files, imports or enabled codecs. Never retrieve it from Cisco or another provider. Keep HEVC software and D3D11VA playback. Reject HEVC encoding and VVC in the build and payload, including statically linked components. Verify that updating removes the owned OpenH264, Kvazaar and Crypto++ DLLs while preserving unrelated files.
3. Run the material fixtures above, `scripts/test-release-materials.ps1` and `scripts/test-release-publishing.ps1` offline. The material test checks the codec guide and the pinned FFmpeg repository inputs even when reusing a kit. If a pinned input changes, [regenerate the FFmpeg kit](NATIVE_FFMPEG_MATERIALS.md) and refresh its release digest. Keep historical release notes and inputs intact.
4. During assembly, `test-local-setup.ps1` checks the links in both START-HERE.html guides and the exact statement in the installed records, source companion and INSTALLER-SOURCES.zip. During the normal release walkthrough, open **Help > Show licenses and sources** and follow **Codec patents** offline.

## Build exact local assets

Keep the workspace Release settings (ThinLTO and one codegen unit) for the application. The [development overrides](DEVELOPMENT.md#build-and-run) apply only to interactive development. Build from source in the dedicated production target directory. Never package the executable from the shared development output.

Use a clean committed checkout, the pinned Rust toolchain, Windows SDK/LLVM and a populated locked Cargo cache. Select the redistributable native FFmpeg build from [NATIVE_FFMPEG_BUILD](NATIVE_FFMPEG_BUILD.md), with headers/import libraries and its original runtime. Exclude all development runtimes. Use the replacement kit digests for FFmpeg and scoped ZVBI ([1.1.0–1.1.3](native-release-1.1.0.json), [1.1.4 onward](native-release-1.1.4.json)), plus the ten other native kits from the [baseline catalog](native-material-catalog.json). Rebuild the app kit for each release. The selected runtime has 91 files including 81 package DLLs from 68 owners, scoped ZVBI and nine FFmpeg files. The older package audit and recipes retain historical evidence. Check the selected files in RUNTIME.json and BINDING.json.

The existing signing key must be available to the current Windows user. Assembly reads it from LocalApplicationData/towavue-release/update-signing-key.dpapi and checks it against the public key in the checkout. It never generates or replaces that identity. Keep private files outside the checkout and release output.

Run from PowerShell, replacing the local input paths:

```powershell
.\scripts\build-release-artifacts.ps1 `
  -FfmpegPrefix 'path/to/selected-native-prefix' `
  -NativeMaterialsDirectory 'path/to/retained-native-materials' `
  -VcRedist 'path/to/vc_redist.x64.exe' `
  -NsisArchive 'path/to/nsis-3.12.zip' `
  -OutputDirectory 'target/release-1.1.0-attempt1'
```

The output must be new, with an existing parent. The command builds the Windows x64 Release application offline, snapshots it, regenerates current Rust notices and exact Git source, verifies/copies native materials and the selected 91-file runtime, creates the source companion, compiles production Setup and runs non-installing package checks. It signs the exact Setup's canonical metadata and writes checksums. `RELEASE.json` is written last; its absence means the attempt is incomplete. Failed attempts are retained for diagnosis; use a fresh output name for a retry.

`assets/` contains the versioned Setup, its byte-for-byte copy `towavue-setup.exe`, the matching source companion, `towavue-update-v1.txt`, `towavue-update-v1.sig` and `SHA256SUMS.txt`. `application/`, `materials-build/` and `setup-build/` retain the input/output evidence and must not be uploaded wholesale. No private key is staged. Checksums cover the other five assets. The final release receipt also records the checksum file itself.

Optional parameters select an existing Cargo target directory, package/recipe directories, supplemental Rust notice directory and official Rust runtime archive cache. Defaults match the preparation scripts in [DEVELOPMENT](DEVELOPMENT.md). No dependency, source archive, prerequisite or compiler is downloaded by this command. `LIBCLANG_PATH` follows the development build setup.

The material collector can also run independently with `prepare-release-materials.ps1 -Executable ... -FfmpegPrefix ... -NativeMaterialsDirectory ... -OutputDirectory ...`. Its caller must supply the application built from the clean current commit. Full release assembly establishes that association by building and snapshotting the executable itself. Neither path claims bit-identical compiler reproduction.

## Production and historical inputs

Generated manifests bind each version's app/source/notices while the committed native kit digests remain fixed. The app, catalog, candidate and Setup collectors accept an explicit `-InputManifest`; their default manifests still describe the older evaluation candidate. Do not rewrite historical hashes to make a new executable pass. Production Setup requires schema 2, matching executable and source-binding versions, a committed source identity and the versioned companion name. It generates the production registration namespace and schema-2 installed inventory.

The installed guide links directly to the matching companion on the versioned GitHub release. The companion retains original native guides and their historical scope statements; those records do not certify current installed behavior. The installer-source ZIP embeds the actual generated Setup manifest and instructions for reproducing the package separately.

## Verification

`scripts/test-release-materials.ps1` checks source archive equality against committed Git blobs, altered/missing/duplicate/extra source entries, dirty source, canonical version/path constraints, hashes, output overlap and reparse refusal. `test-candidate-material-archive.ps1` checks lossless deterministic ZIP packaging and interrupted-output protection. `test-release-signing.ps1` uses an isolated test key, never the production key.

The builder runs `test-local-setup.ps1 -InputManifest <generated-manifest>` on its exact production result. This checks all payload and source bytes, original notice mappings, links, install/delete paths, source-archive mutations, invalid input refusal and read-only Setup/prerequisite/registration entry points. It does not install the application or VC runtime. Actual installed update/recovery and final media behavior require separate evidence. For the initial release, the owner selected verification on the existing Windows 11 x64 PC only; report unavailable clean-machine/VC-absent conditions explicitly rather than counting synthetic fixtures as passes. No GitHub draft is created by the local assembly command.

### Initial app language

Interactive production Setup stays in English. On a fresh install with no saved language, the page after directory selection offers English, Japanese, Russian and Spanish. It preselects the Windows UI language when supported and English otherwise. Only successful registration permits writing the initial `language.conf` in the user's towavue preferences. Preserve any existing preference, including one created while Setup was open. Updates and silent runs skip the page and leave the user's language alone.

In an isolated profile, verify that the first normal launch opens the guide in the selected language. Confirm that an existing preference survives an update and that View > Language remains available if the initial preference could not be written.

### Quick Setup check before publication

Scan the final versioned Setup with [Microsoft Defender](https://learn.microsoft.com/en-us/defender-endpoint/command-line-arguments-microsoft-defender-antivirus) after assembly. Use the same bytes as the signed update manifest. The fixed-name copy shares the result only when its SHA-256 matches.

```powershell
$setup = (Resolve-Path -LiteralPath 'path/to/versioned-setup.exe').Path
Get-FileHash -LiteralPath $setup -Algorithm SHA256
Get-MpComputerStatus | Select-Object AntivirusEnabled, AntivirusSignatureVersion, AntivirusSignatureLastUpdated
$scanner = Join-Path $env:ProgramData 'Microsoft\Windows Defender\Platform\CurrentVersion\MpCmdRun.exe'
& $scanner -Scan -ScanType 3 -File $setup -DisableRemediation
Write-Output "Defender exit code $LASTEXITCODE"
```

Check the scan output and exit code together. Record unavailable or failed scans separately. For a reported detection, compare the exact digest, engine, label and analysis date with the release record. Review the signed manifest, payload inventory and any findings before publication. Keep unpublished files private. Follow [VirusTotal's vendor review guidance](https://docs.virustotal.com/docs/false-positive) for disputed verdicts. A clean scan alone cannot establish a false positive.

## Build and upload a draft

After the final qualification gates in the local release record are satisfied, run `scripts/publish-release.ps1` with the same arguments as the builder. The command uses the authenticated GitHub CLI, requires the clean `main` branch and the `sheetau/towavue` origin, builds/verifies the artifacts, pushes the source without force, creates the exact version tag and uploads an unpublished stable draft. Use only change bullets in `docs/releases/<version>.md`. The publisher prepends a download link for that version's installer, with no promotional text. It never publishes the release.

Once the owner publishes the release as latest, [the stable Setup link](https://github.com/sheetau/towavue/releases/latest/download/towavue-setup.exe) follows the latest release. Keep the versioned filename for the updater and per-release links. Both installers must have identical sizes and SHA-256 digests.

Use `-CheckOnly` to build and perform read-only GitHub preflight without a push, tag or draft change. For an already completed build, use:

```powershell
.\scripts\publish-release.ps1 -PreparedDirectory 'target/release-1.1.0-attempt1' -CheckOnly
# After qualification, upload the same verified build:
.\scripts\publish-release.ps1 -PreparedDirectory 'target/release-1.1.0-attempt1'
```

The prepared build must match the current clean commit. Retrying that same command verifies the existing draft's source tag, ownership marker, stable channel, exact asset names, sizes and server SHA-256 digests. It uploads only missing assets. Identical uploaded files are kept; different files, unrelated/edited drafts and all published releases are refused. A known empty GitHub `starter` placeholder can be removed and retried only on the matching draft. There is no `--clobber`, forced tag update or published-asset replacement. If code or notes change, create and qualify a new build before attempting another draft; the command does not silently retarget an existing version.

An incomplete draft says not to publish it. After every asset is verified, the visible draft body contains only the download link and the change bullets. Preserve the hidden marker used to validate retries. `DRAFT.json` is the local receipt for that completed draft; it records the release ID, commit and remote asset digests. The owner then publishes the stable release as latest in GitHub. Installed apps discover it on their next startup, manual or periodic update check; GitHub publication is not an immediate push to running apps.

`test-release-publishing.ps1` exercises ownership, published/prerelease/tag refusal, missing-only retries, unchanged no-ops and empty-upload recovery without GitHub mutations. Add `-ArtifactDirectory <completed-build>` for signature/checksum/source-blob verification and eight actual local tampering/incomplete-asset controls. Archived builds through 1.0.8 without the alias retain seven offline controls and cannot be used for new drafts. The production private key is not used by this test.

The implementation follows the documented [draft creation options](https://cli.github.com/manual/gh_release_create), [upload behavior](https://cli.github.com/manual/gh_release_upload) and [release asset state/size/digest fields](https://docs.github.com/en/rest/releases/assets?apiVersion=2022-11-28). REST requests select API version 2022-11-28. The publisher finds drafts through authenticated, paginated release listings and rechecks the unique release ID; the tag-release endpoint returns published releases only. The first live upload, safe no-op retry and anonymous draft invisibility have retained evidence in the dashboard archive; pure planner tests remain separate evidence.

## Local host-update verification before publication

An unpublished local A/B pair can exercise the installed app without publishing a test release. Keep B in a detached verification checkout with a newer workspace version and the corresponding Cargo.lock notice digest; never upload or tag that fixture. Build both with the normal assembler and the existing signing identity. This tests local authenticated delivery into the app; it does not prove discovery or download from a published GitHub release.

Build `update-cache-verify` in the selected-prefix development environment, retaining that environment when running the trial scripts:

```powershell
cargo build -p towavue-runtime-windows --example update-cache-verify --release --target x86_64-pc-windows-msvc --locked --offline
```

`scripts/test-local-update-trial.ps1 -ArtifactDirectory <B-build> -VerifierExe <built-example>` checks an isolated ready cache through the production runtime verifier, scope/duplicate refusal, actual Setup tampering and original preservation. It never changes the installed application's cache or reads a private key.

After the owner finishes A's fresh-install/media/About checks, close every towavue process. Prepare the installed trial explicitly:

```powershell
.\scripts\prepare-local-update-trial.ps1 `
  -ArtifactDirectory 'path/to/local-B-build' `
  -VerifierExe 'path/to/update-cache-verify.exe' `
  -CacheDirectory (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'towavue\updates') `
  -InstalledTrial
```

The script authenticates the complete release, requires a matching older production installation and closed app, locks the cache/helper boundaries, and refuses any existing state or generation. It copies into a new generation, publishes Ready without overwriting state, then verifies the cache through the application's compiled public key. It does not launch or install B. A refusal or verification failure retains evidence; do not delete an occupied cache merely to bypass it.

For manual verification, launch A and choose **Install on next launch** in its native notification, remain in that same process, and create disposable unsaved edits in two windows (including an Untitled pasted image). Use **Help > Check for updates**, choose **Install now**, and cancel a save/Save as prompt. All windows and edits must remain. Check again and complete Save/Discard for the disposable edits; the app must close, show native Setup progress, install B and restart with B's About version. Setup verification can take several minutes on the qualified host. Reopening the app during active Setup must not create another media window or hold installed files. A failed installation keeps recovery evidence and its specific reason in manual update checks. Record actual results separately from the automated guard tests.

To exercise the separate next-launch path, uninstall the local B, reinstall A, prepare the trial again only after its old cache is empty, choose **Install on next launch**, close normally and reopen. Verify B's version after the restart. Finally uninstall the unpublished B and reinstall A; do not leave a fictitious newer version installed, because it can suppress a later real update with the same version number. Owner media/settings remain subject to the normal preservation checks. Keep the local fixture and any failure evidence out of the public release assets.

## Preserve and recover the update signing identity

The current-user DPAPI file is the working key, not a portable backup. Copying that file alone to a different Windows account or reinstall does not establish recovery. Keep the same RSA identity: existing installations trust the embedded public key and will reject updates signed by a replacement.

In **Windows PowerShell**, run this yourself with a new backup path outside the repository, preferably on separately retained storage:

```powershell
.\scripts\manage-update-key.ps1 -Mode Backup -BackupPath 'E:\towavue-update-key.pfx'
.\scripts\manage-update-key.ps1 -Mode Verify -BackupPath 'E:\towavue-update-key.pfx'
```

Each command prompts locally for the backup password without echoing it. Use a long unique password and retain it separately from the encrypted backup; do not put it in a command-line literal, chat, Git or release assets. The script requires at least twelve characters when creating a backup. It verifies decryption, the exact application public key and a private-key signature before publishing the final backup filename. Existing backups are never overwritten.

On a replacement Windows account or machine, with the same trusted source checkout and public key:

```powershell
.\scripts\manage-update-key.ps1 -Mode Restore -BackupPath 'E:\towavue-update-key.pfx'
```

Restore writes a new current-user DPAPI working key at the normal LocalApplicationData path, verifies it and refuses any existing destination. To rehearse recovery while the original working key still exists, supply `-KeyFile 'path/outside/the/repository/recovery-test.dpapi'` with a new destination. Preserve existing keys instead of deleting them to bypass a refusal. Neither command changes the tracked public key or creates a new signing identity.

The backup uses Windows PKI's [AES256_SHA256 PFX export](https://learn.microsoft.com/powershell/module/pki/export-pfxcertificate). Its self-signed certificate is only a container for the existing key; it is not an Authenticode certificate and is never registered in a certificate store. Import uses [EphemeralKeySet](https://learn.microsoft.com/en-us/dotnet/api/system.security.cryptography.x509certificates.x509keystorageflags?view=netframework-4.8.1), retaining the private key in memory. A randomly password-protected intermediate PFX is needed to preserve the ephemeral CNG private key through Windows PKI; it is removed after AES rewrapping. No unencrypted private-key file is written. Restore enables in-memory export only on that ephemeral key to produce the existing DPAPI format; no persisted Windows key policy changes.

`scripts/test-release-key-backup.ps1` creates isolated fixture keys and verifies backup/restore through identical update signatures, bad-password/corrupt/wrong-identity refusal, no overwrite, temporary-file cleanup and unchanged user certificate-store contents. It never reads or exports the production private key. A tested tool is separate from the owner's actual retained backup: production backup creation requires the owner's local password entry and storage choice.
