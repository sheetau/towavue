# Native distribution materials review

This is the September 9, 2026 review plan for the selected native candidate. For current packaging and source delivery, see [Releasing](RELEASING.md). The rejected BtbN build has a separate [audit history](DISTRIBUTION.md).

## Evidence required for a component

Identify the code and data actually shipped, their original terms and notices, corresponding sources and changes, and any applicable source-delivery or replacement requirements. Use the effective build and link inputs to resolve mixed-license packages. An archive download or package-level license label alone cannot settle which terms apply. The review chose component-specific checks. Rebuilding the complete source of every permissively licensed dependency was outside its scope. [FFmpeg checklist](https://ffmpeg.org/legal.html) · [MPL source distribution guidance](https://www.mozilla.org/en-US/MPL/2.0/FAQ/)

## The 72 baseline package owners

| Review group | Count | Evidence sought |
|---|---:|---|
| LGPL library sources | 17 | Original versions, selected terms, matching source and patches, build conditions and delivery |
| MPL libraries | 2 | Covered source files, changes, distribution conditions and access instructions |
| GCC runtime exception | 1 | Three shipped DLLs, corresponding sources and compilation conditions |
| Mixed library and tool terms | 4 | Components actually linked, chosen terms and additional notices |
| Other component notices | 48 | Original notices, incorporated code, data, patent notices and any resulting source obligations |

The LGPL-priority owners were chromaprint, fribidi, gettext-runtime, glib2, gmp, graphite2, lame, libbluray, libgme, libiconv, libplacebo, libsoxr, libssh, mpg123, openal, twolame and zvbi. The collected materials included the selected archives, patches and notices. The libsoxr recipe used a VCS input with a skipped upstream checksum. Scoped ZVBI had its own source kit. [Package inventory](native-runtime-package-audit.json) · [Source and runtime evidence](NATIVE_RUNTIME_AUDIT.md)

The MPL group contained SRT and ZeroMQ. The materials preserve SRT's inherited University of Illinois notice and the application direction of the ZeroMQ patch. The GCC kit ties the libgcc, libstdc++ and libgomp DLLs to the 16.2.0 source, 17 patches and gdbinit input. FreeType, Little CMS, LZ4 and XZ required individual treatment. For Little CMS the isolated relink selected zero members of the fast_float import archive. The rebuilt avcodec and avfilter text and read-only data sections matched the candidate exactly. [Little CMS audit](native-lcms-link-audit.json)

## Additional sources and notices

The investigations cover inherited notices, data tables, embedded code and generated headers. Their evidence records identify original inputs, their provenance and how the selected artifacts were checked.

- [Original notices](NATIVE_NOTICE_REVIEW.md), [Unicode tables](NATIVE_UNICODE_TABLE_AUDIT.md) and [external data materials](NATIVE_DATA_MATERIALS.md) cover PCRE2, libxml2 and generator inputs.
- [Font data](NATIVE_FONT_DATA_AUDIT.md), [platform notices](NATIVE_PLATFORM_NOTICE_AUDIT.md), [codec inputs](NATIVE_CODEC_EMBEDDED_AUDIT.md) and [image and header notices](NATIVE_IMAGE_HEADER_NOTICE_AUDIT.md) cover libraries whose packaged notices needed supplements.
- [Rust selection](native-rust-gnu-selection.json) separates host and target units for rav1e and libdovi. [Shader inputs](native-shader-inputs.json) distinguish glslang's older public SPIRV-Tools headers from the libraries actually linked and identify libplacebo's generator and header inputs.
- [GCC static inputs](native-gcc-static-inputs.json) cover the 16.1 compiler and runtime packages and 14 recipe inputs. [MinGW inputs](native-mingw-inputs.json) distinguish the current CRT, headers and winpthreads from the older versions used to build shaderc.

## Candidate and release coverage

The scoped candidate retains 84 package DLLs from 71 owners and replaces the baseline ZVBI DLL. FFmpeg, its five source-built prefixes, scoped ZVBI, compiler headers and static runtimes have separate provenance. PE imports alone cannot enumerate them. The application's Rust runtime and fonts also have their own sources. [Native FFmpeg materials](NATIVE_FFMPEG_MATERIALS.md) · [Application materials](APP_MATERIALS.md) · [Material catalog](NATIVE_MATERIAL_CATALOG.md)

Bind the collected materials to the exact candidate executable, matching application sources and native runtime. Release work separately verifies the user-facing source link, VC prerequisite, installer lifecycle, real media, devices and acceptance. The [candidate materials](CANDIDATE_MATERIALS.md), [VC prerequisite record](VC_REDIST.md) and [original investigation](https://github.com/sheetau/towavue/blob/b625dabbeae5167bffae086dcee1d8fa7175d2ab/docs/NATIVE_MATERIAL_PLAN.md) retain the evidence and limits for each stage.
