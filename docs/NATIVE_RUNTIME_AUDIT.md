# Native runtime package audit

This September 8, 2026 audit starts from the actual PE imports of ffmpeg and ffprobe. It follows the [Windows-native build investigation](MABS_BUILD.md). For the full measurements, exact upstream revisions, per-component hashes and negative fixtures, see the [original dated audit](https://github.com/sheetau/towavue/blob/b625dabbeae5167bffae086dcee1d8fa7175d2ab/docs/NATIVE_RUNTIME_AUDIT.md).

For 1.0.9 and later the native build excludes the OpenH264, Kvazaar and Crypto++ packages, DLLs and imports, along with VVenC and native VVC support. See the [build procedure](NATIVE_FFMPEG_BUILD.md) for the selected runtime. The recipe collector selects the 68 retained original package owners.

## Baseline and reproduction

| Item | Evidence |
|---|---|
| Runtime graph | Two helpers, seven FFmpeg DLLs and 85 package DLLs, totaling 94 files. Each record identifies the name, size, SHA256 and import edges |
| Package ownership | All 85 DLLs matched the bytes in 72 pinned package archives totaling 67,180,054 bytes |
| Build records | Original .PKGINFO and .BUILDINFO for each package, checked against name, version and recipe SHA256 |
| Packaged notices | 80 regular files from mingw64/share/licenses, each recorded by size and hash |
| Recipes | 72 original PKGBUILDs with URLs, revisions, sizes and hashes matching their .BUILDINFO records |

The later candidate replaces only ZVBI. The other 84 package DLLs retain their original hashes. Use the separate scoped ZVBI record for the replacement. [Runtime inventory](native-runtime-package-audit.json) · [Recipe inventory](native-runtime-recipes.json)

```powershell
.\scripts\prepare-native-runtime-audit.ps1 -RuntimeDirectory 'path/to/candidate/bin' `
    -MsysRoot 'path/to/msys64' -OutputDirectory 'path/to/fresh/audit'
.\scripts\test-native-runtime-audit.ps1 -RuntimeDirectory 'path/to/candidate/bin' `
    -MsysRoot 'path/to/msys64'
.\scripts\get-native-runtime-recipes.ps1 -Download
.\scripts\test-native-runtime-recipes.ps1
```

Reproduction from another directory matched the 94 runtime records, 72 package records and 80 notice hashes. At the initial MSYS2 revision `052099e63e69816e35b05f28c852a5209c4dd1e0`, only 43 recipes matched. The remaining 29 were identified from history by their .BUILDINFO hash. URL encoding was necessary for the plus signs in Crypto++. The getter uses the 72 fixed URLs and hashes. Offline verification rejects missing and modified inputs without replacing them.

## Source and notice supplements

Fifteen packages lacked regular files in the searched license directory. Chromaprint and OpenAL had separate kits. The initial supplement covered 13 source archives and 20 patch/template inputs totaling 20,909,402 bytes. Their hashes matched the corresponding recipes. A recipe checksum and an independently verified upstream signature are distinct pieces of evidence. [Source manifest](native-source-supplements.json) · [Collector instructions](../third-party/NATIVE-SOURCE-SUPPLEMENTS-README.txt)

```powershell
.\scripts\get-native-runtime-recipes.ps1 -Download
.\scripts\prepare-native-source-supplements.ps1 -OutputDirectory 'path/to/fresh/materials' -Download
.\scripts\test-native-source-supplements.ps1
```

- XZ 5.8.3, FreeType 2.14.3 and the two FreeType patches extended the supplement to 15 owners. Keep the component-specific and alternative terms with their respective files. Gettext 1.0 and six patches brought the count to 16 owners.
- libiconv, FriBidi, Game Music Emu, mpg123, libbluray, Graphite2, GLib and libplacebo added eight archives and 16 patches, templates, hooks or scripts. The resulting v5 supplement covered 24 owners and 150 selected documents.
- libsoxr 0.1.3-5 used upstream Git commit `945b592b70470e29f917f4de89b4281fbbd540c0`. The recipe skipped the upstream checksum. Record the commit and locally verified archive digest separately. SRT's materials include its inherited University of Illinois notice.
- GCC 16.2.0-3 runtime materials match the original package recipe and the three shipped runtime DLLs. The kit has 47 files totaling 107,713,444 bytes, including original source, patches, package records and selected notices. [GCC runtime inputs](native-gcc-libs-inputs.json) · [Kit instructions](../third-party/GCC-LIBS-MATERIALS-README.txt)
- A separate Little CMS 2.19.1 relink investigated the fast_float argument. No member of its import archive was selected and the candidate's avcodec and avfilter text and read-only data sections matched. This resolves that particular link question. [Link audit](native-lcms-link-audit.json)
- OpenCORE AMR, Snappy, FriBidi and libbluray required follow-up for inherited notices, Unicode data and embedded UDF/JNI source scope. These checks extended the supplement to 200 selected documents without changing the runtime.

## Rust libraries and compiler inputs

The rav1e 0.8.1 and libdovi 3.4.0 sources were matched to their .BUILDINFO recipes. Their kit contains 157 archives, 604 selected documents, two lockfiles and four external original texts. Generate into a fresh directory. The v1 output held 769 files totaling 18,200,522 bytes. [Rust dependency manifest](native-rust-dependencies.json)

```powershell
.\scripts\prepare-native-rust-materials.ps1 `
  -SourceSupplementDirectory target/distribution/native-source-supplements-v10 `
  -CrateCacheDirectory vendor/msys2/native-rust-crates-20260908 `
  -OutputDirectory target/distribution/native-rust-materials-v1
```

Their corresponding GNU-target MSYS2 Rust versions were 1.87.0-2 and 1.97.0-1. The audit verified the signatures of both rust and rust-src package pairs, matching recipes and selected original licenses. The runtime kit retained 545 files totaling 22,961,564 bytes. Use the manifest for cache paths and download URLs. [Native Rust runtime inputs](native-rust-runtime-inputs.json)

```powershell
.\scripts\prepare-native-rust-runtime-materials.ps1 `
  -CacheDirectory path/to/native-rust-runtime-cache `
  -OutputDirectory target/distribution/native-rust-runtime-materials-v1
```

The original compilers and Cargo were run in isolation without installing them or compiling the libraries. The investigation verified 29 supporting packages and compared repeated metadata and unit graphs across working directories. Counts depend on whether the graph describes metadata reachability, host tools or target libraries. [GNU selection evidence](native-rust-gnu-selection.json)

| Library | Reachable normal/build crates | Library graph | With target library units | Host-only units |
|---|---:|---:|---:|---:|
| rav1e 0.8.1 | 129 | 121 | 65 | 56 |
| libdovi 3.4.0 | 28 | 28 | 23 | 5 |

## Shader, compiler and header inputs

Shaderc 2026.3, SPIRV-Cross and Vulkan Loader 1.4.357.0 contributed three original archives and two patches. The 32-owner supplement retained 40 additional original documents, including embedded third-party material. The shader input manifest pins glslang 16.3.0-1, SPIRV-Tools and SPIRV-Headers 1.4.357.0, and the Vulkan Loader's Vulkan-Headers. [Shader inputs](native-shader-inputs.json)

```powershell
.\scripts\prepare-native-shader-materials.ps1 -CacheDirectory 'path/to/shader-source-cache' -OutputDirectory 'target/distribution/native-shader-materials-v1'
.\scripts\test-native-shader-materials.ps1 -CacheDirectory 'path/to/shader-source-cache'
```

glslang's wrapper also used public headers from SPIRV-Tools 1.4.350.1. The older package signature and recipe hash were verified and its four public headers compared. Keep this build-time input distinct from the linked SPIRV-Tools version.

Shaderc's .BUILDINFO records GCC and GCC-libs 16.1.0-5. Both signatures, the common recipe, GNU source and 14 patch/build inputs were verified. These are separate from the 16.2 runtime DLL materials. The resulting kit contained 67 files. [GCC static and header inputs](native-gcc-static-inputs.json)

```powershell
.\scripts\prepare-native-gcc-static-materials.ps1 -CacheDirectory 'path/to/gcc-static-cache' -OutputDirectory 'target/distribution/native-gcc-static-materials-v1'
.\scripts\test-native-gcc-static-materials.ps1 -CacheDirectory 'path/to/gcc-static-cache'
```

The MinGW audit distinguishes the current CRT, headers and winpthreads version `14.0.0.r353.g6df76fa52` from shaderc's older `14.0.0.r220.gd999af622-1`. Eight package signatures, corresponding recipes and both source revisions were verified. [MinGW inputs](native-mingw-inputs.json)

```powershell
.\scripts\prepare-native-mingw-materials.ps1 -CacheDirectory 'path/to/mingw-material-cache' -OutputDirectory 'target/distribution/native-mingw-materials-v1'
.\scripts\test-native-mingw-materials.ps1 -CacheDirectory 'path/to/mingw-material-cache'
```

libplacebo 7.360.1-2 also used fast_float 8.2.10-1, xxHash 0.8.3-2, python-glad 2.0.8-3 and Vulkan-Headers 1.4.350.1-1. The signed packages and historical recipe hashes identify those inputs, including the versions of glad and Vulkan headers that differ from newer recipes.

## Scoped ZVBI and subtitle comparison

The baseline package contained individually GPL-marked program-control code. FFmpeg registered only the teletext page event, but the common source and generated public header also included program-control declarations. Removing two implementation files from the link alone could not establish the intended scope. The experiment preserved subtitle decoding while excluding unused program identification and broadcast-time APIs. [Baseline inputs](native-zvbi-inputs.json) · [Scoped patch](../third-party/patches/zvbi-no-program-id.patch)

```powershell
.\scripts\build-zvbi-native-experiment.ps1 -MsysRoot 'path/to/msys64' `
    -SourceArchive 'path/to/zvbi-0.2.45-git.tar' -BuildDirectory 'path/to/fresh/build'
.\scripts\test-zvbi-native-experiment.ps1 -MsysRoot 'path/to/msys64' `
    -FfmpegPrefix 'path/to/reproduced/ffmpeg/prefix' -ZvbiPrefix 'path/to/fresh/build/prefix'
```

The first comparison exercised the ZVBI boundary of the existing FFmpeg. The subsequent [complete FFmpeg rebuild](NATIVE_FFMPEG_BUILD.md) explicitly selected the regenerated header and scoped DLL. Compiler dependencies and the loaded DLL path were checked. The table records the two public broadcast fixtures alongside the synthetic comparison. The input samples and decoded output stayed outside the repository.

| Sample | Bytes and SHA256 | Probe and decoded subtitles |
|---|---|---|
| [DVB teletext](https://samples.ffmpeg.org/ffmpeg-bugs/trac/ticket4165/dvbteletext.ts) | 10,485,760 · `0a59da7544cb72ab2249c5c96a5188c19307030be57d11c214a5625ca6e82423` | 17.960056 seconds, stream 3, PID 0xc9, swe/fin. Each format produced 442 packets and 10 nonempty rectangles |
| [Teletext subtitles](https://samples.ffmpeg.org/ffmpeg-bugs/trac/ticket2086/teletextsubtitles.ts) | 101,043,044 · `e005a8b9be00b9229c337ab7e028a28c87011e30f4c61d8b1cf076d21725383f` | 55.456133 seconds, stream 3, PID 0x6a, ita/ita/eng. Each format produced 1,361 packets. Bitmap, text and ASS produced 86, 28 and 86 nonempty rectangles |

The scoped kit binds the six inputs used by FFmpeg (DLL, regenerated header, static and import libraries, libtool metadata and pkg-config descriptor) to the builder, patch and source. It retains the original notices and records the scope of the selected code. [Scoped ZVBI inputs](native-zvbi-scoped-inputs.json)

```powershell
.\scripts\prepare-zvbi-scoped-materials.ps1 -SourceArchive 'path/to/zvbi-source.tar' `
    -ZvbiBuildDirectory 'path/to/verified/zvbi/build' `
    -FfmpegBuildDirectory 'path/to/verified/ffmpeg/build' -OutputDirectory 'path/to/fresh/materials'
.\scripts\test-zvbi-scoped-materials.ps1 -SourceArchive 'path/to/zvbi-source.tar' `
    -ZvbiBuildDirectory 'path/to/verified/zvbi/build' -FfmpegBuildDirectory 'path/to/verified/ffmpeg/build'
```

## Further notice reviews

The PE graph alone cannot identify embedded source, generated tables, header-only code or every applicable notice. The subsequent reviews document those additional inputs for the candidate. [Review plan](NATIVE_MATERIAL_PLAN.md) · [Original notices](NATIVE_NOTICE_REVIEW.md) · [Unicode tables](NATIVE_UNICODE_TABLE_AUDIT.md) · [Font data](NATIVE_FONT_DATA_AUDIT.md) · [Platform notices](NATIVE_PLATFORM_NOTICE_AUDIT.md) · [Codec inputs](NATIVE_CODEC_EMBEDDED_AUDIT.md) · [Image and header notices](NATIVE_IMAGE_HEADER_NOTICE_AUDIT.md)
