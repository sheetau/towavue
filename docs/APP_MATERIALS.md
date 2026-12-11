# Application licenses, Rust dependencies and fonts

This offline review kit identifies the towavue executable for candidate `f91b4498`, its MIT and Apache-2.0 texts, notices for 146 normal and build dependencies pinned by Cargo.lock, embedded fonts, and 18 original documents for Rust 1.98.0 on MSVC. The executable, Windows fonts and Microsoft runtime stay outside the kit. The candidate has its own output directory. The earlier kit for `195af870` remains tied to that executable. See the [corresponding source and candidate materials](CANDIDATE_MATERIALS.md).

The kit contains 11 files totaling 3,356,087 bytes. Its tree SHA256 is `f43ee3c2dfae09fc4cd746b787d899f8d5499bf56164cc3af61aa2c5406a0a70`. Updating the executable identity affected only INPUTS and EVIDENCE. The nine originals, dependencies and toolchain stayed the same.

## Generate the kit

```powershell
.\scripts\prepare-rust-notices.ps1
.\scripts\prepare-rust-runtime-notices.ps1 -Scope towavue
.\scripts\prepare-app-materials.ps1 -RustNotices 'target/distribution/RUST-THIRD-PARTY-NOTICES.txt' -RuntimeNotices 'target/distribution/TOWAVUE-RUST-RUNTIME-NOTICES.zip' -Executable 'path/to/candidate/towavue.exe' -OutputDirectory 'path/to/fresh-materials/app-materials-v2'
.\scripts\test-app-materials.ps1 -RustNotices 'target/distribution/RUST-THIRD-PARTY-NOTICES.txt' -RuntimeNotices 'target/distribution/TOWAVUE-RUST-RUNTIME-NOTICES.zip' -Executable 'path/to/candidate/towavue.exe'
```

The dependency collector uses the pinned Cargo cache and upstream originals. The runtime collector uses the pinned rustc and rust-src archives. Pass `-Download` explicitly to fetch missing archives. The application collector runs offline without a compiler or installer. It rejects missing or modified inputs and existing output directories. It writes the completion marker only after verification succeeds.

Use `-Scope towavue` to read the two application archives and produce a ZIP with 18 documents, README and INPUTS. The historical default writes a separate 36-document ZIP. Application-only generation works without the Rust 1.97.1 GNU archives used by the earlier BtbN build. The native rav1e and libdovi materials have their own kit.

## Verify the inputs and scope

The [input inventory](app-material-inputs.json) pins the executable, two notice files, six repository inputs and original runtime inventory by size and hash. The collector checks Cargo.lock against the dependency list, the toolchain and MSVC target, the 18 ZIP members' hashes and the origin of both selected archives. INPUTS.json and EVIDENCE.json tie the resulting kit to the [shared catalog](NATIVE_MATERIAL_CATALOG.md).

The dependency notices include the four Hack, OFL, UFL and emoji-icon-font originals from epaint_default_fonts, Unicode notices, inline texts and upstream supplements. The 146 entries describe the dependency graph. Identifying the inputs actually linked requires separate evidence. The OS supplies the Japanese fallback font. The standard library's SPDX dictionary preserves possible license texts. Assess applicability, static inputs and Visual C++ redistribution separately.

On September 8, 2026, repeated collection from another working directory reproduced every hash. Checks rejected missing and same-size modified versions of ten inputs and six inconsistent mappings. They also verified preservation of inputs, existing outputs and the caller's environment. Tests covered all 146 dependencies and fonts, both runtime ZIP scopes, absent or modified archives and application-only operation without the older compiler. A regression test caught a relative output path resolved against the wrong working directory. The collector now resolves paths using the PowerShell provider.

On September 9, the Help and palette license entry points were matched to the 10,301,952-byte executable with SHA256 `195af8705605e678a9cbe97aa57a0cdb7cae5e34bf61ee6b60e528b933f93186`. That version of app-materials-v2 had the same file and byte counts, with tree SHA256 `df06bf02823b94e06081312d0b9fcc39b8f9afb2e3f66972e110f10381c2dc58`. The nine original files matched v1. The later `f91b4498` binding is recorded above. Release qualification, native materials, the VC prerequisite, installer lifecycle and final source delivery each have separate evidence.
