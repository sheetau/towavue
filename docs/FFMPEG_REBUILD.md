# FFmpeg rebuild decision

## Why the original binary was excluded

The September 8, 2026 audit traced FFTW into the BtbN development binary through a statically linked Chromaprint. The LGPL label on the archive could not resolve the terms of that input. The archive remained a development reference and was excluded from installer candidates. The required feature set still included Chromaprint. [Recorded evidence](ffmpeg-distribution-rejection.json) · [Chromaprint backend documentation](https://github.com/acoustid/chromaprint/blob/aed8eba2202dd9d7b3b0a56c77904cc805490d72/README.md#fft-library)

## Backend change and isolated comparison

The [recipe patch](../third-party/ffmpeg/chromaprint-kissfft.patch) removes the FFTW stage dependency, selects the bundled KissFFT with `FFT_LIB=kissfft` and drops only `-lfftw3` from Libs.private. It retains `-lstdc++` and FFmpeg's `--enable-chromaprint`. Verify the fixed recipe with `git -c core.autocrlf=false apply --unidiff-zero --check`, then apply with the same line-ending and context options. The file hashes before and after patching are `18f0d650b2f6442f374dd8b1a2fa000a15ab88ecbf021a0a3f5a32750c0992b6` and `e66512544f8a950657b1e41defe2b2a966b412fa6bd5e0a5239e73e46d487de9`.

The standalone MSVC build used shared libraries, disabled tools and tests, selected KissFFT and set `CMAKE_DISABLE_FIND_PACKAGE_FFmpeg=ON`. It used the default internal resampler. The build emitted upstream numeric conversion warnings. For a 440 Hz tone, linear chirp, seeded white noise and silence, both 11,025 Hz mono and 44,100 Hz stereo input produced identical 140-word fingerprints in algorithm 1. This establishes agreement for eight 20-second fixtures. Include both KissFFT's COPYING and its referenced LICENSES/BSD-3-Clause in the corresponding source materials.

## Native Windows route

The project chose a Windows-native route to simplify debugging and maintenance. The investigation pinned media-autobuild_suite and MSYS2 recipes, mapped the existing features, and built the missing dependencies individually. Use the [toolchain investigation](MABS_BUILD.md) for inputs, patch order and individual trials, and the [native build procedure](NATIVE_FFMPEG_BUILD.md) for the complete build.

## Isolated CI relink probe

The manual workflow `.github/workflows/ffmpeg-relink-probe.yml` pins the build image and verifies source archive hashes. Its script rebuilds the GNU-target static Chromaprint and gives the new prefix precedence when relinking FFmpeg. It checks effective flags and link inputs. The intended container runs without network, capabilities or elevated privileges, with read-only source, scripts and root filesystem and a writable temporary work area.

Run `34176348521` verified the source inputs but stopped on `manifest unknown` while pulling the image. The manifest request returned 404. Saved manifest and configuration digests matched and all 17 layer HEAD requests returned the expected sizes. No container build or reconstruction of those layers was verified.

The replacement-build checks cover effective features, compiler and link inputs, FFT backend symbols, fingerprints, performance and actual application behavior. Keep the 265-entry LF recipe archive for commit `8267213e26c1031621e6e1210fe3aa4867214f6a`. The earlier CRLF archive differed from the Git blobs. Installer and VC runtime checks are tracked separately. The [original investigation](https://github.com/sheetau/towavue/blob/b625dabbeae5167bffae086dcee1d8fa7175d2ab/docs/FFMPEG_REBUILD.md) retains the build-image and source references, probe restrictions and exact evidence for the rejected route.
