# Windows-native FFmpeg toolchain investigation

The September 8, 2026 investigation evaluated media-autobuild_suite (MABS) and assembled a controlled MSYS2 environment. Use the [native build procedure](NATIVE_FFMPEG_BUILD.md) to build and stage the verified configuration. The [dated investigation](https://github.com/sheetau/towavue/blob/b625dabbeae5167bffae086dcee1d8fa7175d2ab/docs/MABS_BUILD.md) retains each trial, package and file hashes, upstream links, individual failures and their resolution.

## Source and bootstrap

The MABS revision was `02eab87287e2df528f5c48512677684c323cacd0`. The investigation read its scripts to identify inputs and behavior before constructing a fixed environment. The four principal files had these hashes.

| File | SHA256 |
|---|---|
| media-autobuild_suite.bat | `428b9a9deb7137606a6275403492427eda38acffa70abeb45e644204260e9ed0` |
| build/media-suite_compile.sh | `b391e4489a738e530261f6388010241968e8cbfa94be323e9b34e6dd54148b4c` |
| build/media-suite_helper.sh | `fb55749ba8cf382070863259e4374b1c360792dabca9bc7fb3db32e98bd815c4` |
| build/media-suite_update.sh | `663b6aff9d16c6c18121087f974fff972a30eb64478a3b9e325569cd7d749a48` |

The [bootstrap manifest](msys2-bootstrap-inputs.json) pins the June 11, 2026 x64 base SFX, published checksum, signature and package list. The 52,898,952-byte SFX had SHA256 `c105946e64e08f099ac0e4647461ce762b95333ad211777666476a9a41451d65`. All 16,581 entries were regular files or directories under msys64. Windows tar could list the archive but failed on a 7z filter in BOING.WAV. Use the verified extraction path described in the original investigation.

```powershell
.\scripts\get-msys2-bootstrap.ps1 -Download
.\scripts\test-msys2-bootstrap.ps1
```

The default is offline verification. Explicit download populates `vendor/msys2/bootstrap-20260611` and rejects an existing modified input. The toolchain stage selected 235 packages from signed mingw64 and msys database snapshots. The verification checked filenames, versions, sizes, hashes, internal .PKGINFO records and detached signatures using an isolated keyring with the five MSYS2 master keys. [Toolchain manifest](msys2-toolchain-inputs.json) · [Signature records](msys2-toolchain-signatures.json)

```powershell
.\scripts\get-msys2-toolchain.ps1 -Download
.\scripts\test-msys2-toolchain.ps1
```

## Dedicated environment

Extract into a new, short ASCII path. The cross-root installation trial returned exit code 1 after a terminal reopen error even though the ALPM log showed the transaction had completed. Check the installed system independently. The environment test checks all 235 names and versions, package consistency and file presence, build tools, C/DLL linkage and execution.

```powershell
.\scripts\test-msys2-environment.ps1 -MsysRoot 'path/to/dedicated/msys64'
```

## Dependency prefixes

**LCEVC.** Use the pinned LCEVCdec commit `a254bd474649e5dcd8182689ac414420bfe8d8c3`. The original static pkg-config order placed the C++ and math libraries before the LCEVC archives. Check and apply the [link-order patch](../third-party/ffmpeg/lcevc-static-link-order.patch) with LF line endings before running the builder. A fresh build generated eight static libraries in 97 steps, exercised the public decoder API and preserved COPYING and LICENSE.md. [Source inputs](ffmpeg-build-inputs.json)

```powershell
.\scripts\build-lcevc-native.ps1 -MsysRoot 'path/to/msys64' `
    -SourceDirectory 'path/to/patched/LCEVCdec' -BuildDirectory 'path/to/fresh/build'
```

**LV2 and VAAPI.** Adding lv2, lilv and libva to the original roots added 14 packages without upgrading the base. The trial verified archive signatures, metadata, versions and paths, then exercised lilv and libva through a C caller. [Media package inputs](msys2-media-inputs.json)

```powershell
.\scripts\get-msys2-toolchain.ps1 -IncludeMediaDependencies -Download
.\scripts\test-msys2-toolchain.ps1 -IncludeMediaDependencies
.\scripts\test-msys2-environment.ps1 -MsysRoot 'path/to/msys64' -IncludeMediaDependencies
```

**Full configuration.** The [feature map](ffmpeg-native-features.json) preserves the baseline's 81 options and 61 enabled features. The first expanded environment added 72 packages to the previous 249. The Chromaprint archive contained KissFFT objects. Initial configure failures identified dependencies for which the selected package version or link inputs were unsuitable. Each dependency was resolved before the next configure trial.

**aribb24.** Apply the upstream recipe patches 12, 13 and 17 in order, then the [version patch](../third-party/ffmpeg/aribb24-version.patch). Keep both the LGPLv3 COPYING and the header's LGPL-2.1-or-later notice. The builder checks the pinned checkout and six file hashes, stages the static prefix, and tests its public C API and the FFmpeg condition `aribb24 > 1.0.3`.

```powershell
.\scripts\build-aribb24-native.ps1 -MsysRoot 'path/to/msys64' `
    -SourceDirectory 'path/to/patched/aribb24' -BuildDirectory 'path/to/fresh/build'
```

**librist.** The external MbedTLS 4.2 build succeeded but lacked the CMake target and public header expected by this librist source. The selected recipe explicitly uses the source tree's MbedTLS 3.6.6 and cJSON, disables wrap downloads and other fallback, and preserves their notices. Eight Python-related packages brought the snapshot to 329 packages. The test program imported liblz4 and libwinpthread in addition to Windows components.

```powershell
.\scripts\build-librist-native.ps1 -MsysRoot 'path/to/msys64' `
    -SourceDirectory 'path/to/verified/librist' -BuildDirectory 'path/to/fresh/build'
```

**uavs3d and VVenC.** Pin uavs3d `0e20d2c291853f196c68922a264bcd8471d75b68` and VVenC `0f2e874451d6b194615e5dfefdc96796a7da00f4`. Generate versions in the correct Git checkout. The [uavs3d calling-convention patch](../third-party/ffmpeg/uavs3d-cdecl-guard.patch) addresses a header redefinition found by the public C caller. uavs3d uses the 10-bit static configuration. VVenC uses a release, static, library-only configuration with SIMD. The source-built prefixes allowed configure to complete with all 61 requested features. The uavs3d smoke test exercised decoder creation and destruction.

```powershell
.\scripts\build-video-codec-native.ps1 -Codec uavs3d -MsysRoot 'path/to/msys64' `
    -SourceDirectory 'path/to/patched/uavs3d' -BuildDirectory 'path/to/fresh/avs3-build'
.\scripts\build-video-codec-native.ps1 -Codec vvenc -MsysRoot 'path/to/msys64' `
    -SourceDirectory 'path/to/verified/vvenc' -BuildDirectory 'path/to/fresh/vvc-build'
```

## Link order and runtime graph

The final spirv-headers package brought the environment to 330 packages. Two early FFmpeg builds were rejected. Choosing aribb24 through pkg-config had still allowed the linker to locate the old MSYS2 library. The corrected build puts aribb24, LCEVC, librist, uavs3d and VVenC ahead of MSYS2 in the compiler and linker searches. avcodec then contained the two required ARIB definitions and no import of libaribb24-0.dll.

```powershell
.\scripts\get-native-runtime-dependencies.ps1 -EntryPoints 'path/to/ffmpeg.exe','path/to/ffprobe.exe' `
    -SearchDirectories 'path/to/ffmpeg/dlls','path/to/msys64/mingw64/bin' `
    -ObjdumpExecutable 'path/to/msys64/mingw64/bin/objdump.exe'
.\scripts\test-native-runtime-dependencies.ps1 -MsysRoot 'path/to/msys64'
```

The PE inspection follows imports recursively and records sizes, hashes and edges. The earlier graph had 95 files totaling 143,833,446 bytes. The corrected pre-install graph had 94 files totaling 143,954,529 bytes, including two helpers, seven FFmpeg DLLs and 85 DLLs from 72 packages. The reference and candidate agreed on all seven feature inventories.

## MSVC integration and fingerprints

The install step strips FFmpeg DLLs. Recompute the graph for the installed binaries and put the seven MSVC import libraries in the location expected by ffmpeg-sys. The trial built the MSVC application against the new prefix and ran it from another working directory. The fingerprint comparison used identical PCM for a tone, chirp, seeded white noise and silence at two sample rates/channel layouts. [Build and integration checks](NATIVE_FFMPEG_BUILD.md)

```powershell
.\scripts\test-ffmpeg-chromaprint.ps1 -ReferenceExecutable 'path/to/reference/bin/ffmpeg.exe' `
    -CandidateExecutable 'path/to/candidate/bin/ffmpeg.exe'
```

## Corresponding sources

The actual avformat imported nine Chromaprint API functions from libchromaprint.dll. Match the package's .BUILDINFO recipe hash and source archive. The archive contains an internal header symlink. The collector verifies its target before handling it. Run the test script with the same five inputs. [Chromaprint materials](native-chromaprint-inputs.json)

```powershell
.\scripts\prepare-chromaprint-materials.ps1 `
    -PackageArchive 'path/to/mingw-w64-x86_64-chromaprint-1.6.1-1-any.pkg.tar.zst' `
    -Recipe 'path/to/PKGBUILD' -SourceArchive 'path/to/chromaprint-1.6.1.tar.gz' `
    -RuntimeDll 'path/to/candidate/libchromaprint.dll' `
    -LgplLicense 'path/to/ffmpeg/COPYING.LGPLv2.1' -OutputDirectory 'path/to/fresh/materials'
```

OpenAL demonstrates why both the exact package recipe and the shipped component matter. The recipe at the initial research revision had the wrong hash. The package matched revision `3da1e4e9`. The library, optional tools and embedded 159,841-byte default HRTF required separate source and notice checks. Use the v2 material set, which includes the HRTF attribution. [OpenAL materials](native-openal-inputs.json)

```powershell
.\scripts\prepare-native-package-materials.ps1 -Component openal `
    -PackageArchive 'path/to/mingw-w64-x86_64-openal-1.25.2-1-any.pkg.tar.zst' `
    -Recipe 'path/to/exact/PKGBUILD' -SourceArchive 'path/to/openal-1.25.2.tar.gz' `
    -RuntimeDll 'path/to/candidate/libopenal-1.dll' -PatchDirectory 'path/to/four/patches' `
    -GplLicense 'path/to/ffmpeg/COPYING.GPLv2' -OutputDirectory 'path/to/fresh/materials'
```

The [runtime audit](NATIVE_RUNTIME_AUDIT.md) extends those checks to every owner in the PE graph, plus static libraries, headers and embedded data.

## Mapping MABS settings

| Purpose | Setting | Verification |
|---|---|---|
| x64 only | `arch=3` | Select the 64-bit environment |
| LGPLv3 | `license2=4` | Internally lgplv3. Value 3 selects GPL |
| Shared FFmpeg | `ffmpegB2=3` | Select the shared build |
| Explicit option file | `ffmpegChoice=1` | Supply build/ffmpeg_options.txt |
| Native GCC | `CC=2` | The Rust application continues to use MSVC |
| Retain sources | `deleteSource=2` | Also retain archives, revisions, patches and effective locks |
| Omit suite updater | `updateSuite=2` | MSYS2 package updates require separate control |
| Keep logs | `logging=1` | Capture effective configure and link inputs |
| Disable UPX | `pack=2` | Preserve the original output bytes for comparison |
| Pin FFmpeg | `ffmpegPath=https://github.com/FFmpeg/FFmpeg.git#commit=e47273f4d9227152dcbf543cebaf9e2430ddbcc4` | Verify actual Git HEAD |

The upstream defaults could change the OpenH264 deployment route, omit OpenAPV options, or remove CUDA LLVM after a clang installation failure. LCEVC, LV2 and VAAPI needed explicit preparation. Verify the final configure line, config.h and runtime feature inventories before accepting a build. The upstream OpenH264 script's expected hash alone did not verify a downloaded DLL or grant distribution approval.
