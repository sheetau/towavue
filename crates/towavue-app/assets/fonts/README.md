# Bundled UI font

The app embeds [IBM Plex Sans Regular](IBMPlexSans-Regular.ttf) for interface text and uses installed Windows fonts for Japanese and other fallback text. All ten decimal digits have the same advance of 600 units per 1000 em in the original font.

The 698-unit capital height sets the baseline 349 units below the row center at 1000 units per em. Each face uses its own ascent, descent and line gap. A shared 0.4-point downward adjustment compensates for separate baseline and glyph rounding at small sizes without changing glyph widths.

## Source and verification

The [font and license in Zed 1.32.0](https://github.com/zed-industries/zed/tree/53049128656d3c46bf910399794d78b2ae83c10e/assets/fonts/ibm-plex-sans) supply the unmodified `IBMPlexSans-Regular.ttf` (version 3.005) and [SIL Open Font License 1.1](OFL-IBM-Plex-Sans.txt), copyright 2017 IBM Corp.

The SHA-256 of the bundled font is `975dcda37d80f038dcd143c22e33ca2d97a0cc5a929aace1c749153b0fe1afa5`. Run the following command from the repository root to verify the file.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath crates/towavue-app/assets/fonts/IBMPlexSans-Regular.ttf
```

Cargo builds need no font processing or downloads.
