# Reading button artwork

The owner supplied these three replacement SVGs in the follow-up plan on 2026-09-18: an outline book, an outline book with an inset right chevron for entry, and a filled book with a cutout right chevron for active reading. These replace the previous pfp_cropper/Tabler assets. Left reading mirrors the corresponding right-facing artwork, including the active filled state.

The SVGs are source references, not runtime files. `src/chrome/reading_icon.rs` transcribes their cubic paths into the already pinned tiny-skia rasterizer. Normalize all sources into a 24-unit square with centered, matching optical widths; the outline uses a 1.5-unit round stroke, equivalent to one logical pixel at the existing 16-point glyph size. Fit two equal page widths and a centered spine or gutter to physical pixels at each density. Keep any spare column on the left when mirroring the artwork, so changing direction does not shift the book. Preserve antialiasing on curves and diagonals. Retain the center gutter and chevron cutout.

Rasterize at the current physical size and align texels to physical pixels. Cache one texture per glyph and direction so slider states can appear together. Replace it on DPI changes and reuse the pixels across tints. The 24-point hit target remains unchanged. No SVG parser, additional dependency or runtime asset lookup is required.
