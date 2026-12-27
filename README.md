# towavue website

Landing page for [towavue](https://github.com/sheetau/towavue), based on the finished Frame 3 in `concepts/lp_concept.fig` and `concepts/plan.txt`.

Website: **https://sheetau.github.io/towavue/**

## Local development

Requires Node.js 22 or later. Generated assets are committed; a normal build needs no Python or font installation.

```powershell
npm ci
npm run dev
```

Use the Local or Network link printed by `npm run dev`. By default, the English page is at `http://localhost:3000/towavue/` and the Japanese page is at `/towavue/ja/`.

```powershell
npm run check
npm run build
npm run preview
```

Static output is in `out/`. Development uses `.next-dev/`, production uses `.next/`. Set `PORT` to change the preview port. For a phone on the same LAN, use `npm run preview:lan` and open the printed URL. Rebuild and reload after changes to the static preview.

## Design and interactions

The page follows the October 13, 2026 Frame 3 layout with a 1145px content width, black background, Instrument Serif headings/introductions, Inter body text, and four feature sections. Shared layout, spacing, color, and typography tokens remain in `styles/globals.css`. The supplied font files are served locally. Japanese uses Noto Serif JP as its serif fallback.

- Lenis smooth wheel scrolling uses interpolation (`lerp: 0.1`), matching the Pixel Reveal reference. Gallery and scroll progress follow the same native page position. Touch scrolling stays native and reduced-motion preferences disable smoothing.
- A fixed, black-backed canvas pond draws 2–4 subdued grayscale adult fish plus one smaller juvenile, with square tiles scaled in proportion to body length (10px at full size, about 5.5px on a 390px-wide phone), procedurally varied asymmetric markings, and glyphs. Spawn positions, routes, sizes and swimming traits are randomized on each load; stroke/glide intervals are resampled throughout the animation. Short bouts of tail strokes accelerate the fish, alternating with relaxed glides along curved paths. Anticipated turns strengthen the flexible spine wave and tail effort; brighter paired ripple rings originate from working tail strokes; no eyes, barbels, feeding, or cursor interaction. A cached glyph atlas, 30fps cap, 1.5 DPR limit, hidden-tab pause, and reduced-motion still frame keep the effect lightweight. The renderer loads separately during idle time. See `notices/ambient-fish.md` for the visual reference.
- The transparent header stays at the top while scrolling. The wordmark, download button and progress line use difference blending. The logo stays white.
- The header mark rotates two fixed three-arm corners around a single tilted axis (19.5° heading, 35.5° tilt). Their junctions overlap at rest to form the six rays of the favicon. The perspective stays fixed throughout the turn. One white SVG path draws the solid shapes without shading. Hover or keyboard focus starts one continuous 1.52-second turn with the OkColorPicker easing. The next turn starts after 3 seconds at rest. Reduced motion, a hidden tab or an offscreen logo restores the resting silhouette. See `src/site/logo-star.mjs` and `src/components/HeaderLogo.jsx`.
- One gallery tab containing 25 licensed archive images. Each image has the same diagonal and retains its aspect ratio. Only complete rows are displayed at each grid width. The gallery reaches its last row as the bottom of the demo leaves the viewport. Its scroll range adapts to the viewport and content size. Direct wheel scrolling is disabled. Reduced-motion preferences stop this automatic effect. Caption controls retain decorative hover states.
- Benchmark comparisons in IrfanView / MPC-HC / VLC order, with two bars each on a shared 0-400 completion-time scale. Bars animate once when entering view; reduced motion and no-JavaScript rendering show complete bars. The values and explanation match Frame 3.
- Three workspace screenshots copied directly from `workspace1-3.png`.
- Interactive waveform with screen blending. Left click/drag seeks, dotted edges resize the selection, and right drag within the selection moves it. Touch can move the selected region. Selection width cannot fall below 6% of the timeline. All four controls also support arrows, Shift+arrow, Home, and End.
- Fifteen-image filmstrip with an animated set of corner brackets and moving file position/name. Hover, tap, focus, and arrow-key navigation update the active image. The mobile strip scrolls horizontally inside its own viewport.
- Timeline selection and filmstrip brackets have one-time, in-view entrances using the benchmark easing. Interacting with the controls cancels the entrance immediately; reduced motion skips it.
- Main download buttons use a white/gray fluid shader on hover or keyboard focus. The header keeps its plain hover. GPU drawing stops while idle or offscreen, and reduced motion holds a still frame.

The page declares its native dark palette and includes Dark Reader's documented lock to prevent double transformation of its black background, white bars, and difference-blended header.

## Organization

| Location | Responsibility |
| --- | --- |
| `pages/` | Static routes and document/font metadata |
| `src/components/LandingPage.jsx` | Page composition and SEO metadata |
| `src/components/HeroDemo.jsx` | Single gallery and scroll response |
| `src/components/Benchmark.jsx` | Comparison data and reveal animation |
| `src/components/TimelineDemo.jsx` | Pointer and keyboard timeline controls |
| `src/components/FilmstripDemo.jsx` | Thumbnail selection, brackets, and metadata |
| `src/site/locales.js` | English and Japanese copy paired by key |
| `src/site/gallery.json` | Generated image metadata |
| `src/site/timeline.mjs` | Shared selection bounds and diagonal sizing |
| `src/site/config.mjs` | URLs and latest Windows installer link |
| `styles/globals.css` | Shared design tokens and responsive layout |
| `public/media/` | Published workspace artwork, gallery images and credits, fonts, favicon, and social preview |

The local `concepts/` directory holds design originals. Edit the published artwork directly in `public/media/`. To change the social preview, replace `public/media/towavue-product-preview.png` directly and match its pixel dimensions in the Open Graph tags in `LandingPage.jsx`. The gallery uses the images listed in `src/site/gallery.json`; keep their public credits alongside them.

## Downloads, localization, and metadata

All three download links point directly to the stable GitHub Releases asset `releases/latest/download/towavue-setup.exe`. They also work without JavaScript.

The existing language menu retains keyboard navigation, outside-click dismissal, and real locale links. Both routes have canonical and reciprocal hreflang URLs, Open Graph/Twitter images, and SoftwareApplication structured data. The white favicon uses the `towavue` symbol from `pfp_cropper/assets/icons/controls.svg` with a matching ICO fallback. Add locales through `src/site/locales.js`, a corresponding page route, and `public/sitemap.xml`.

Google Analytics retains measurement ID `G-C4WW8W4TVG` and the `download_click` event, but initializes only on `sheetau.github.io` so local preview visits do not reach the production property.

## Media preparation

The gallery contains 25 licensed archive images. The landing page shuffles the gallery on each visit and shows its first 15 images in the filmstrip. The credits page keeps the catalogue order. Source URLs, creator credits, image licences, and conversion notes are recorded in `src/site/gallery.json` and `public/media/gallery/credits.json`, and displayed at `/image-credits/`. Image licences are separate from the website code licence.

To recreate the proportional WebP thumbnails (Python, Pillow, requests):

```powershell
python scripts/prepare-archive-media.py
```

Original downloads are cached in ignored `output/archive-sources/`. Images are not cropped or recoloured. `scripts/prepare-media.py` reads artwork dimensions from `public/media/`, while preserving the archive catalogue.

Japanese serif glyphs use **Towavue JP Narrow**, a renamed Noto Serif JP Regular derivative whose outlines and horizontal advances are scaled to 70%. It preserves the source font's full character coverage, alternate glyphs, and ideographic variation sequences. Instrument Serif and Inter Regular use the [Google Fonts Latin WOFF2 builds](https://fonts.googleapis.com/css2?family=Instrument+Serif&family=Inter&display=swap) with their respective OFL notices alongside the binaries in `public/media/fonts/`. Towavue JP Narrow is self-hosted with its SIL OFL licence. A preloaded page subset is about 180KB instead of 2.98MB; disjoint Unicode ranges load the full narrow font only for characters outside that subset. Japanese serif text stays hidden until its actual narrow faces load, without a timed fallback reveal. M PLUS 1 Code Regular is also self-hosted (about 43KB for the page subset), so iOS no longer depends on an installed font. Its full-coverage fallback and OFL licence are included. Editing copy remains safe without regeneration; rerun `python scripts/prepare-japanese-webfonts.py` after copy changes to keep the first load small. This script uses fonttools[woff] and requests, generates `src/site/japanese-fonts.json`, and requires no Python during a normal site build. To regenerate the full font (Python, requests, fonttools, brotli):

```powershell
python scripts/prepare-japanese-serif.py
```

## Publishing

The app remains on `main` in its own folder. This folder is a separate Git repository whose branch is `gh-pages`, with the same remote, `https://github.com/sheetau/towavue.git`. Do not merge the website branch into `main`.

GitHub repository **Settings → Pages → Build and deployment → Source** must be **GitHub Actions**. The included workflow runs only for pushes to `gh-pages` and reports a `github-pages` deployment on the app repository.

After reviewing a site change:

```powershell
npm run check
npm run build
git add pages src styles public scripts tests package.json package-lock.json next.config.mjs README.md .github
git commit -m "Update towavue website"
git push origin gh-pages
```

If setting up the branch manually for the first time, initialize this folder with `git init -b gh-pages`, add the remote with `git remote add origin https://github.com/sheetau/towavue.git`, commit the website files, and use `git push -u origin gh-pages`. No operation in the app folder is needed. A push triggers the deploy workflow; track it in the repository's Actions tab.

For a different hosting subpath set `NEXT_PUBLIC_BASE_PATH` before both build and preview (default `/towavue`; empty for the domain root). Update the canonical domain in `src/site/config.mjs` if hosting outside GitHub Pages.

## Verification

- `npm run check`: header logo geometry and timing, timeline minimum width and boundary preservation, image aspect ratio/diagonal sizing.
- `npm run build`: English and Japanese static exports.
- Browser review: desktop and mobile layouts, asset loading, bar reveal, gallery scroll response, timeline drag/keyboard boundaries, filmstrip movement, locale navigation, and horizontal overflow.

Local design extraction and visual-review artifacts are in ignored `output/frame3/`.

### Fluid background credit

The download-button fluid shading is adapted from [Fluid Orb by Rare UI](https://rareui.com/components/fluidorb), copyright (c) 2026 Swami Malode. It uses the MIT + Commons Clause + Attribution terms in [third-party/rare-ui-LICENSE.txt](third-party/rare-ui-LICENSE.txt), separately from the website code licence. The adaptation fills a rectangular button, reads the existing grayscale tokens, and renders only while active.
