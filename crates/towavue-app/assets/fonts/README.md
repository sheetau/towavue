# Bundled UI fonts

The app embeds Figtree for interface text and reads Japanese and other installed text faces from Windows. Figtree's capital letters sit at the center of a UI row, with the baseline 0.35 em below its center. Text fallbacks use their own ascent, descent and line gap to share that baseline in mixed-script labels. This adjustment preserves glyph sizes, widths and row heights.

## Figtree

- Author: The Figtree Project Authors; project by Erik Kennedy.
- Project: https://github.com/erikdkennedy/figtree
- License: [SIL Open Font License 1.1](OFL-Figtree.txt), copyright 2022 The Figtree Project Authors.
- Original: `source/Figtree-Regular.ttf`, copied unchanged from the owner's monapad `src/font/Figtree-Regular.ttf`, version `1.000; ttfautohint (v1.8.4.7-5d5b)`.
- Original SHA-256: `9acc05654630d37003d6368c7bb33e3cc57b5dd3d9f9b4a753891016527112cf`.
- Embedded derivative: `Figtree-Tabular.ttf`, SHA-256 `8c9ea38b7b414dc3a2884343671f4e9c4a92a015541a00ad30fd60a3a2d18ed3`.

The derivative maps U+0030..U+0039 to the original font's `tnum` glyphs, all with advance 623 font units. Other character mappings, outlines and metrics are preserved. Its internal family is `Towavue Figtree Tabular`; copyright/license metadata is included. No endorsement by the original authors is implied. egui 0.35.0 does shape text, but its pinned shaping call supplies an empty feature list; it does not expose a per-font `tnum` setting. This is not a replacement monospaced font.

The upstream license was retrieved at commit `032dfa7fe219ef3a02890d6d3add84eacc9aebfe`. The local monapad font is an older file; it is not claimed to match that commit's current TTF.

Rebuild or verify from the retained original using the pinned, development-only tool:

```powershell
python -m pip install --target target/font-tools "fonttools==4.59.2"
$env:PYTHONPATH = (Resolve-Path target/font-tools).Path
python scripts/prepare-ui-font.py
python scripts/prepare-ui-font.py --check
```

Run from the repository root. Ordinary Cargo builds need no Python, font tooling, network access or external font download.
