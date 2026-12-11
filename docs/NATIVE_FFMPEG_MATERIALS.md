# Native FFmpeg source and notices

This kit covers the candidate with the scoped ZVBI build and the five source-built prefixes for aribb24, LCEVC, librist, uavs3d and VVenC. Collection runs on Windows without WSL.

## Generate and verify

Place the six archives and six patches in the [input inventory](native-ffmpeg-material-inputs.json) in one directory. The five Git archives use the pinned commits, LF settings and path prefixes recorded there. The ARIB patch also uses its original LF text. These identities describe the collected inputs independently of upstream recipe checksums or signatures.

```powershell
.\scripts\prepare-native-ffmpeg-materials.ps1 -SourceDirectory 'path/to/source-inputs' -FfmpegBuildDirectory 'path/to/verified-ffmpeg-build' -OutputDirectory 'target/distribution/native-ffmpeg-materials-v1'
.\scripts\test-native-ffmpeg-materials.ps1 -SourceDirectory 'path/to/source-inputs' -FfmpegBuildDirectory 'path/to/verified-ffmpeg-build'
```

The collector runs offline on existing inputs. It verifies the sizes and hashes of two build records and 19 repository materials, then checks 130 prefix files and 94 runtime files against the actual build. Choose a new output directory outside the inputs.

The collector extracts regular files and directories to an isolated tree, saves the original notices, reapplies the six patches and checks every path, size and SHA256. The resulting 12,509 files match the recorded source trees used by the build. FFmpeg contributes 10,422 files, ARIB 24, LCEVC 676, librist 485, uavs3d 112 and VVenC 790. Generated files and system headers require separate provenance.

## Contents and limits

The kit contains 60 files totaling 62,342,607 bytes. It includes the unchanged archives, patches, 24 original notices or related source files, builders, fixtures, pinned inputs and instructions. BUILD.json records 87 configure flags, 330 installed packages and 130 prefix inputs. RUNTIME.json records hashes, import names and types for 94 runtime files. Machine-specific paths become placeholders. INPUTS.json keeps the original record hashes. EVIDENCE.json marks successful completion. Executables, DLLs and static libraries stay outside the kit.

The originals cover ARIB's LGPLv3 text and LGPL-2.1-or-later header, LCEVC's COPYING and Clear BSD terms, librist's bundled MbedTLS 3.6.6 and cJSON, and VVenC's VTM, SIMDe and JSON texts. The earlier recipe investigation considered MbedTLS 4.2. The candidate used 3.6.6. Assess component terms and patents individually.

The [kit instructions](../third-party/FFMPEG-NATIVE-MATERIALS-README.txt) describe the native builders and patch order. The five dependency builders verify real Git HEADs, and some generate versions from Git. The archive checks cover source identity. An offline rebuild from tar files alone and bit-identical binaries would require separate verification. Scoped ZVBI has a separate kit.

This was the eleventh kit added to the [native catalog](NATIVE_MATERIAL_CATALOG.md). September 8, 2026 checks reproduced all 60 output hashes across working directories, rejected missing and same-size modified versions of 33 inputs and five manifest inconsistencies, and preserved inputs, prior outputs and the process environment. A path scanner initially mistook an HTTPS URL for a Windows drive path. After correcting that boundary, all checks passed. Application notices, remaining static inputs and release qualification are documented separately.
