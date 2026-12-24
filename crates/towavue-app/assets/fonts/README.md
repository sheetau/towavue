# Bundled UI fonts

The app embeds Inter for interface text and reads Japanese and other installed text faces from Windows. The baseline sits 745 units below the row center at 2048 units per em, centering Inter's 1490-unit capital height. Each text face uses its own ascent, descent and line gap to align with that baseline. Baseline alignment preserves glyph sizes, widths and row heights. Widgets and directly painted text use the same vertical alignment within each line so the surrounding layout cannot shift a glyph by a pixel. At the shared UI sizes, single-line labels also use the rasterized H at the current display scale to resolve pixel rounding. An odd spare pixel goes below the capitals.

## Inter

The [Inter 4.1 release](https://github.com/rsms/inter/releases/tag/v4.1) supplies the original font and [SIL Open Font License 1.1](OFL-Inter.txt), copyright 2016 The Inter Project Authors.

| File | SHA-256 |
| --- | --- |
| [Original Regular](source/Inter-Regular.ttf) | `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82` |
| [Embedded derivative](Inter-Tabular.ttf) | `993a5b4fe16bab8eaa06c4b2b6bbb43ae03c7bc394647602daae32b93b19ae1d` |

The original is an unchanged copy of `extras/ttf/Inter-Regular.ttf` from `Inter-4.1.zip` (font version `4.001;git-9221beed3`). egui 0.35.0 shapes text with an empty feature list and has no per-font `tnum` setting. The derivative maps U+0030..U+0039 to the original font's `tnum` glyphs, each with an advance of 1328 font units. It preserves the other character mappings, outlines and metrics. The internal family is `Towavue Inter Tabular` and includes copyright and license metadata.

Use the pinned development tool to rebuild or verify the derivative from the retained original.

```powershell
python -m pip install --target target/font-tools "fonttools==4.59.2"
$env:PYTHONPATH = (Resolve-Path target/font-tools).Path
python scripts/prepare-ui-font.py
python scripts/prepare-ui-font.py --check
```

Run from the repository root. Ordinary Cargo builds need no Python, font tooling, network access or external font download.
