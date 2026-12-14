# Application and native material catalog

For release 1.0.9 onward, use [Releasing](RELEASING.md) and the [two replacement kit digests](native-release-1.0.9.json). The runtime catalog selects 68 original owners and 76 notices after excluding the replaced ZVBI package and the removed OpenH264, Kvazaar and Crypto++ packages. The following evaluation counts describe the earlier build.

The offline catalog collects original notices, corresponding sources and input manifests for one identified evaluation build. The catalog for application candidate `f91b4498` contains 2,875 files totaling 842,769,539 bytes. FILES.json has SHA256 `b88f1c6b624897e96fa39921a58710b6ed38f629c752198c99917b86b84f8c6c`. This refresh updated the application identity and output location. The twelve native kits and nine original application files retained their hashes. Earlier catalogs through v11 remain historical records.

## Generate and navigate

Place all verified kits in a fresh common directory and select a new output outside the input directories and their parents. Use the application kit bound to the target executable. The older target/distribution/app-materials-v2 belongs to an earlier executable.

```powershell
.\scripts\prepare-native-material-catalog.ps1 -MaterialsDirectory 'path/to/fresh-materials' -OutputDirectory 'path/to/fresh-catalog'
.\scripts\test-native-material-catalog.ps1 -MaterialsDirectory 'path/to/fresh-materials'
```

The package and recipe cache defaults are vendor/msys2/packages-20260908 and vendor/msys2/runtime-recipes-20260908. Override them with `-PackageDirectory` and `-RecipeDirectory`. Collection works offline, validates existing inputs and rejects modified or missing caches.

| Output | Contents |
|---|---|
| materials/ | Thirteen complete kits with original documents, source archives, instructions and manifests |
| packages/ | Original .BUILDINFO, .PKGINFO, PKGBUILD and packaged notices for 71 owners |
| README.md, PACKAGES.md | Relative links to kits, upstream recipes and 79 packaged notices. Missing package notices point the reader to the corresponding source investigation |
| native-runtime-package-audit.json, native-runtime-recipes.json | Original 72-owner baseline and recipe provenance |
| FILES.json | Relative path, size and SHA256 for every copied file and guide, excluding itself and the completion marker |
| CATALOG.json | Fixed catalog copied after successful verification |

The scoped ZVBI kit contains the replacement source, patch, builder and generated header. The baseline package and its older DLL are excluded from packages/. Superseded OpenAL, shader and source supplements and the rejected BtbN build are also outside this catalog.

## Verify the catalog

The [catalog manifest](native-material-catalog.json) records each kit's file count, size and tree digest. Tree hashing combines ordinally sorted relative paths, sizes and SHA256 values in UTF-8 with LF endings. The collector checks the 2,577 source-kit files totaling 840,260,390 bytes again after copying. It verifies package and recipe identities before extracting only audited regular members and avoids following reparse points.

Historical catalog versions show when the evidence changed. These sizes measure the source and review materials.

| Revision | Addition | Files | Bytes |
|---|---|---:|---:|
| v3 | Application kit | 2,460 | 724,157,839 |
| v4 | libplacebo's fast_float, xxHash, glad and older Vulkan headers | 2,552 | 737,682,203 |
| v5 | PCRE2 and libxml2 original notices | 2,584 | 744,514,967 |
| v6 | fontconfig, HarfBuzz, libunibreak and Unicode notices | 2,648 | 767,083,882 |
| v7 | OpenSSL, OpenCL and libva author and license materials | 2,722 | 824,237,414 |
| v8 | libjxl and libopenmpt notices | 2,761 | 828,134,838 |
| v9 | libpng, libwebp and OpenCL header materials | 2,844 | 835,133,390 |
| v10 | External Unicode data and PCRE2 generator scripts | 2,875 | 842,769,539 |

The v10 data kit added 31 files totaling 7,628,780 bytes, including 22 data files, three scripts and provenance. Its catalog's FILES.json SHA256 was `202d8a61a2de59685ba727d11c3094f75e36222a1a3a9744361d61b68fbaaab7`. Later executable bindings have distinct identities. [Data materials](NATIVE_DATA_MATERIALS.md) · [Candidate materials](CANDIDATE_MATERIALS.md)

The tests compare repeated generation from another working directory, every output hash and the local guide links. Negative fixtures include missing, renamed or same-size modified inputs, inconsistent manifests, source/destination overlap and interrupted copies. The completion marker must be absent after failure. The [original verification log](https://github.com/sheetau/towavue/blob/b625dabbeae5167bffae086dcee1d8fa7175d2ab/docs/NATIVE_MATERIAL_CATALOG.md) records the exact revision digests, fixture counts, outcomes and limits.

## Review scope

The [application kit](APP_MATERIALS.md) covers 146 Rust dependencies, font texts and the 18-document Rust 1.98.0 MSVC ZIP. The [native FFmpeg kit](NATIVE_FFMPEG_MATERIALS.md) binds FFmpeg and five dependency prefixes to the compiled inputs and runtime graph. The catalog preserves original sources and documents. Runtime DLLs, executables and static libraries are outside the material set.

Use the individual [notice review](NATIVE_NOTICE_REVIEW.md) and [material plan](NATIVE_MATERIAL_PLAN.md) for component scope. Final source delivery, the Help entry point, VC redistributable terms, installer behavior and qualification of the exact release have separate evidence. [Distribution history](DISTRIBUTION.md) · [Release assembly](RELEASING.md)
