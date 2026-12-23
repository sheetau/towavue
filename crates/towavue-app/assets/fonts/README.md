# Bundled UI font

The app embeds [Zed Sans Extended Regular](zed-sans-extended.ttf) and uses installed Windows fonts for Japanese and other fallback text. The [Zed Fonts 1.2.0 release](https://github.com/zed-industries/zed-fonts/releases/tag/1.2.0) calls the normal-width face “Extended”. Its digits already share an advance of 600 units per 1000 em. The app uses the original font without remapping glyphs.

The shared baseline sits 367.5 units below the row center at 1000 units per em, centering the 735-unit capital height. Each face uses its own ascent, descent and line gap. The Japanese fallback adds a 0.125-point offset to compensate for separate baseline and raster rounding at small sizes.

## Source and verification

Copy `zed-sans-extended.ttf` unchanged from `zed-app-fonts-1.2.0.zip`. The font reports internal version 1.0.0. The [SIL Open Font License 1.1](OFL-Zed-Sans.md) comes from the [same release](https://github.com/zed-industries/zed-fonts/blob/fe25e4b8a101e7b1dd61f68c137cf4759be8b627/LICENSE.md), copyright 2015–2021 Renzhi Li.

| File | SHA-256 |
| --- | --- |
| `zed-app-fonts-1.2.0.zip` | `11ced02d43f122fcc9c5edbe248ff3308d015b038acc2d1743f8da776eabad02` |
| `zed-sans-extended.ttf` | `7307ee01d2de6ecc403c7c4198e059f2b47ff70efdb8734b40281ec3025fcec6` |

Run `Get-FileHash -Algorithm SHA256 -LiteralPath crates/towavue-app/assets/fonts/zed-sans-extended.ttf` from the repository root to verify the bundled file. Cargo builds need no font processing or downloads.
