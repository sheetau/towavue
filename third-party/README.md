# Third-party license material

The [project's codec patent position](../CODEC-PATENTS.txt) concerns its distribution of towavue for Windows. Each component retains its original license and patent grants.

The application source includes the original notices for the UI font, icons, cursors and the Monapad tab-drag mask. See [IBM Plex Sans](../crates/towavue-app/assets/fonts/README.md), [Fluent System Icons](../crates/towavue-app/assets/fluent/README.md), [Chromium cursors](../crates/towavue-app/assets/cursors/README.md) and the [Monapad license](monapad/LICENSE-MIT).

`licenses/WTFPL.txt` is the unmodified SPDX standard license text from
`spdx/license-list-data@3ac5a9c241d97f95b22a5e366c9c841404a35639/text/WTFPL.txt`.
Its SHA256 and Git blob identity are recorded in `docs/rust-license-inputs.json`.

ffmpeg-sys-next 9.0.0 declares `WTFPL` in its published Cargo manifest but does not
include a separate license file. The notice generator labels this standard text
as a declaration-based fallback, not as a file recovered from that project.
The license document's author is not identified as the crate's author.

The remaining Rust notice texts are read from checksum-verified Cargo archives
and pinned upstream notices. See `docs/DISTRIBUTION.md` for generation and
verification commands. The generated Rust bundle does not cover the native
FFmpeg libraries or Microsoft runtime and is not a complete installer payload.

`RUST-RUNTIME-README.txt` describes the separate Rust standard-library/runtime
notice package. `scripts/prepare-rust-runtime-notices.ps1` preserves 36 original
files from four checksum-pinned official release components, with provenance.
Use `-Download` only to retrieve missing archives; generation is otherwise
offline and never installs or executes the downloaded toolchains.
