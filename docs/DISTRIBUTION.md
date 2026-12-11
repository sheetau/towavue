# Distribution audit history

For current production packaging, see [Releasing](RELEASING.md) and [Windows Setup](LOCAL_SETUP.md). This document records the September 7–8, 2026 investigation of the earlier BtbN development build. The selected replacement is described in the [native build procedure](NATIVE_FFMPEG_BUILD.md) and [material catalog](NATIVE_MATERIAL_CATALOG.md).

## Binary identities

The towavue release binary from `a5639e5` had SHA256 `339046281C097BE5BA05D91BDA9D73F8501BD433A0A6AA96EF4C77E6DD87FCA2`. The checkout had reached `6a3c820` through documentation changes. The BtbN archive was `ffmpeg-n9.0.1-11-ge47273f4d9-win64-lgpl-shared-9.0.zip`, SHA256 `AD26FCA80435853043BD75A989BE38261FA28B54BB623459B88786177B22FA86`. All ten expanded bin entries matched the archive. The exact FFmpeg source commit was `e47273f4d9227152dcbf543cebaf9e2430ddbcc4`. [BtbN release](https://github.com/BtbN/FFmpeg-Builds/releases/tag/autobuild-2026-09-03-13-17)

| File | Bytes | SHA256 |
|---|---:|---|
| avcodec-63.dll | 71069184 | `01FCBB3EA53BE70C31FD95417353EAB9D4F9FBE53FD8A2FDB1999993B2B9E9C5` |
| avdevice-63.dll | 3923968 | `89424D3816D2F8961CD4996CA905130BF9564A16D6FB8377D8B1ED99562730F6` |
| avfilter-12.dll | 30014976 | `BDF552523BCE0927BCBDB8F3D69156A9C15737508BEF14A1431442610BD4EBE1` |
| avformat-63.dll | 22153728 | `93CFE2D26AB9406757E6DD539EFB0C1CADE1C6A4B54F0871C13F1A01AC61C355` |
| avutil-61.dll | 2939392 | `A48DF5106691B9390F892532BF6175C9B4013C945A6A515E835FFD600944B960` |
| swresample-7.dll | 722944 | `2FDCE56C4CFB950D3F9394F0096D666D932A875B0B24D97E8C5AA8CEB448A372` |
| swscale-10.dll | 2479616 | `28316B4F40E2BEE3BB1E56ACED8C2A451438C1814BA3D37EB8097DA8E83E4D37` |
| ffmpeg.exe | 538112 | `F77325FBDF959E14020AFA4B9187691EE322F61E40716B5573B1C4C360DF8702` |
| ffprobe.exe | 227328 | `9A3FA8E399EF8BE898A7D9CB52B2E7FD055A05629A911B136101C49D36E6B0E0` |

## FFmpeg and third-party inputs

The effective configuration included `--enable-version3 --enable-shared --disable-static` and selected external libraries with static pkg-config flags. The dynamic-library inventory therefore covered only part of the linked code. Tracing the actual Chromaprint build exposed a static FFTW dependency. This disqualified the binaries for the planned distribution. [Rejection evidence](ffmpeg-distribution-rejection.json) · [Replacement decision](FFMPEG_REBUILD.md)

The investigation matched the image-generation and FFmpeg job digests in upstream run 33754284571. The pinned recipe was `8267213e26c1031621e6e1210fe3aa4867214f6a`. The 17,323,649-byte FFmpeg archive had SHA256 `6491dae95e3cf3cdbac02933b55860e782b0c4f0a6bd8f37cef30fded259283c`. The source cache held 115 archives and 115 symlink aliases. Reviewers extracted the 78 referenced regular inputs. These identify build inputs. Establishing which components entered the final DLLs also required recipe, patch and link evidence. [Upstream run](https://github.com/BtbN/FFmpeg-Builds/actions/runs/33754284571) · [Build inputs](ffmpeg-build-inputs.json)

The [notice inventory](ffmpeg-notice-inputs.json) identifies the original patch and license materials. The [runtime investigation](ffmpeg-runtime-inputs.json) traces the GCC texts and the actual rav1e library. Preserve the LF recipe archive and original notices for the exact build under review. Review OpenH264 patent terms separately from copyright notices. The expiring upstream artifacts alone cannot serve as the project's permanent source delivery mechanism.

## Rust dependencies and embedded fonts

The application dependency inventory derives from Cargo.lock, including normal and build dependencies, embedded fonts, inline notices and upstream supplements. [Rust notice inputs](rust-license-inputs.json)

```powershell
.\scripts\setup-rust-notices.ps1
.\scripts\prepare-rust-notices.ps1
.\scripts\test-rust-notices.ps1
```

The runtime collector distinguishes the MSVC application toolchain from the GNU toolchain used by the earlier FFmpeg build. The archived combined ZIP retained 36 documents. The application-only scope prepared later retained the 18 applicable MSVC documents. [Runtime inputs](rust-runtime-inputs.json) · [Application materials](APP_MATERIALS.md)

| Use | Rust | Target | Compiler commit |
|---|---|---|---|
| towavue | 1.98.0 | x86_64-pc-windows-msvc | `88d9e12ae178fab0fb5cc050a94da85685d449ea` |
| rav1e in the pinned FFmpeg binary | 1.97.1 | x86_64-pc-windows-gnu | `8bab26f4f68e0e26f0bb7960be334d5b520ea452` |

```powershell
.\scripts\prepare-rust-runtime-notices.ps1 -Download
.\scripts\test-rust-runtime-notices.ps1
```

## Visual C++ runtime and release evidence

The September review pinned the signed x64 Visual C++ redistributable, version 14.51.36247.0. The read-only probe distinguished missing or older installations, the same or a newer v14 runtime, and invalid registration. Installer execution, terms acceptance and qualification had their own procedure. [VC prerequisite](VC_REDIST.md)

The replacement build's catalog connects the application, the five source-built FFmpeg prefixes, the scoped ZVBI build and the package notices and recipes. The historical baseline excluded the original ZVBI package from the 71 retained package owners. Subsequent checks covered bundled helper discovery, an unrelated working directory, non-ASCII paths, save/reopen and tab detachment. [Native materials](NATIVE_FFMPEG_MATERIALS.md) · [Development](DEVELOPMENT.md)

The [original dated audit](https://github.com/sheetau/towavue/blob/b625dabbeae5167bffae086dcee1d8fa7175d2ab/docs/DISTRIBUTION.md) preserves the complete per-file evidence, upstream legal and recipe references, build and cache artifact identifiers, notice provenance, verification limits and decisions for these historical binaries.
