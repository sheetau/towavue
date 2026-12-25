![towavue product preview](docs/images/towavue-product-preview.png)

<p align="center">
  <a href="https://sheetau.github.io/towavue/">Website</a>
  ·
  <a href="https://github.com/sheetau/towavue/releases">Releases</a>
  ·
  <a href="https://github.com/sheetau/towavue/blob/main/docs/BENCHMARKS.md">Benchmark</a>
  ·
  <a href="https://github.com/sheetau/towavue/blob/main/CONTRIBUTING.md">Contributing</a>
  ·
  <a href="README.ja.md">日本語</a>
</p>

<div align="center">

|               | Windows 11 x64                                                                                     |
| ------------- | -------------------------------------------------------------------------------------------------- |
| **Installer** | [towavue-setup.exe](https://github.com/sheetau/towavue/releases/latest/download/towavue-setup.exe) |

</div>

<h1></h1>

**All your media. The fastest, beautifully minimal Windows app.**

Browse images, watch videos, and listen to music in a single, fluid workspace. Built in Rust with native GPU rendering, towavue brings speed, a modern tabbed interface, and non-destructive editing together, with your files in the same order as Explorer.

## Features

- **Images, video, and audio, together.** Keep your media in tabs, or move tabs between windows with edits and playback state intact.
- **Built for maximum viewing speed.** GPU rendering powers the interface and media display. Supported hardware-decoded video stays on the GPU through presentation, avoiding frame copies back to the CPU.
- **Browse in the order you expect.** Follow Explorer's folder order, browse the current folder in Folder view or recent files in Gallery view, and pin folders in the Gallery tab. Drop multiple images to browse just those images in order.
- **A comfortable reading view.** Connect images into pages, choose the layout and reading direction, and settle into fullscreen.
- **Edit without leaving the viewer.** Crop, rotate, and resize images, or adjust tone curves and saturation in SDR still images. Trim video and audio, adjust speed and gain, or save a video frame. Work non-destructively, with undo available even after saving.

## The fastest media viewer in our 11-workload benchmark

From opening an image to seeking through video, towavue recorded the lowest representative completion time in all eleven workloads we tested against IrfanView, Photos and MPC-HC/VLC.

![Media benchmark: image, video and audio startup, navigation, file open and seek](docs/benchmarks/overview.png)

Shorter bars are faster. Each bar is the median across fixtures, after taking each fixture's median across shared actions; each panel has its own scale. These Windows 11 measurements use development builds as of October 9, 2026. Individual files can have different results, and this overview does not establish statistical superiority in every comparison. Photos startup uses a separate activation boundary; navigation coverage and its filmstrip setup are detailed below.

[Explore the full benchmark, per-format results and measurement conditions →](docs/BENCHMARKS.md)

If towavue has become your everyday viewer, [give it a star](https://github.com/sheetau/towavue).

## Getting started

Download the latest `windows-x64-setup.exe` from [Releases](https://github.com/sheetau/towavue/releases/latest) and run it. Setup installs for the current user and includes the Visual C++ prerequisite if needed. **Windows 11 x64** is required. The EXE and Setup are currently unsigned, so Windows may show an unknown-publisher warning.

H.264 export in 1.1.0 and later uses Windows Media Foundation. If the Windows encoder is unavailable, you can export to WebM instead. The included FFmpeg decodes H.264 and HEVC (H.265). HEVC is playback-only. VVC (H.266) is unsupported.

Open a file or folder, or drag media from Explorer. To make towavue your default viewer, use **Settings > Apps > Default apps > towavue**, or **Open with > Choose another app > Always**. Files open in new tabs in the last active window; **Show more options > Open in new towavue window** opens a separate window.

Updates are checked automatically, or through **Help > Check for updates**. Choose **Download** to get the update, or close the notice to be reminded later. Once the update is ready, choose **Relaunch Now** to keep your tabs and unsaved edits or close the notice to install on the next launch. Close towavue before running Setup manually.

## Media support

Images include PNG, APNG, JPEG, GIF, WebP, BMP, TIFF, and AVIF, including supported animations. You can also open ICO files and choose a size in the status bar when an icon contains multiple images. **Save as** (Ctrl+Shift+S) exports the selected image as a PNG with transparency preserved and leaves the ICO open and unchanged.

FFmpeg provides broad video and audio support, including MP4, MKV, WebM, MP3, FLAC, WAV, and Opus. Codec and profile support depends on the file; export formats have their own color, timing, and animation limits. Viewing a format does not guarantee lossless export to it. HDR tone mapping and embedded ICC profile conversion are not currently supported.

## Useful shortcuts

| Action                                                                 | Shortcut                                                                  |
| ---------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| Show command palette / search files and folders / search folders       | Ctrl+Shift+P / Ctrl+P or Ctrl+T / Ctrl+Shift+F                            |
| Search current folder / direct subfolders                              | Ctrl+G / Ctrl+Shift+G                                                     |
| Toggle Folder view / Gallery view / reading mode / timeline            | F / G / B / T                                                             |
| Toggle Filmstrip                                                       | Shift+F                                                                   |
| Open Gallery                                                           | Ctrl+E                                                                    |
| New Reference                                                          | Ctrl+N                                                                    |
| Resize window and media to 25%, 50%, 100% or 200% / fit current zoom   | Alt+1 through Alt+4 / Alt+5                                               |
| Previous / next file in the folder, across media types                 | Shift+Tab / Tab                                                           |
| Back / forward in this tab's path history                              | Alt+Left / Alt+Right                                                      |
| Previous / next file of the same media type                            | Ctrl+Left / Ctrl+Right                                                    |
| Crop the image selection / keep only the selected video or audio range | Ctrl+Y                                                                    |
| Rotate / free rotate media                                             | L / R / Alt+Drag Left / Alt+Drag Right                                    |
| Flip media horizontally / vertically                                   | H / V                                                                     |
| Set the time selection's start / end at the playhead                   | I / O                                                                     |
| Raise / lower playback volume                                          | Wheel up / down over the video or audio view (outside the audio playlist) |
| Previous / next video frame                                            | `,` / `.`                                                                 |
| Decrease / increase playback speed                                     | `Ctrl+,` / `Ctrl+.`; reset with `/`                                       |

Shortcuts depend on the active media and mode. Menus show available commands; customize bindings in **Keyboard Shortcuts** (Ctrl+K Ctrl+S).

Press **F** for Folder view or **G** for Gallery view. Press the same key to close the view, or the other key to switch. **Ctrl+E** opens the separate Gallery tab. Right-click empty space in Gallery view or the Gallery tab to open the pinned folders list. Drag pinned folders in Gallery, Folder view or **File > Pinned folders** to change their order throughout the app. Press **Esc** while dragging to restore the original position and keep the menu open. To place an image from either view, drag it over a Reference tab, wait for the canvas to appear and release it there.

Press **Shift+F** to show Filmstrip alongside the current image, video or audio playlist. Scroll or drag to browse thumbnails, then click one to open it. Click the filename in the status bar to return to the current item. The button at the far right switches between all files and the current media type. Drag the inner edge to resize the strip or choose **View > Filmstrip position** to move it to another side. The seek bar and editing timelines remain available. Each tab keeps its own Filmstrip visibility, size and filter. New tabs inherit the last value you chose for each.

In the Windows **Open** dialog, select one or more files. The arrow beside **Open in new tab** lets you choose **Open in same tab** or **Open in new window**. In a Reference tab, choose **Open in same tab** to place the selected images on the canvas. Save the canvas as a `.ref` file to keep the images and their layout together.

An empty Reference canvas shows shortcuts for opening and finding images. Click a command, drag images onto the canvas or paste them with **Ctrl+V**.

The bottom of the palette shows shortcuts for the selected item. In the command palette, press **Ctrl+Enter** to edit its shortcut.

In the Save As palette, enter a file name or paste a full path. Type a supported extension or choose one from the list.

In Folder view or Gallery view, right-drag across thumbnails to select several files. Drag a selected thumbnail to carry the group, or right-click it to copy the originals or view their Windows properties. Open, Rename and Reveal apply only to the clicked file. Press Esc to clear the selection. When moving, copying or pasting multiple files, choose Replace or Skip once for conflicting names. Other files continue normally. Right-click empty space to paste copied media files into the current folder. Unsaved edits stay in towavue. Ctrl+C copies the current image or video frame, limited to the selected area when present. Ctrl+V pastes an image. In Reference, Ctrl+V places it on the canvas and Ctrl+Shift+V pastes it into a new tab.

The Gallery tab, both thumbnail views and the file picker support [file search expressions](docs/SEARCH.md), including OR, NOT, quoted phrases, wildcards, extension/type filters and Gallery visit dates.

## License and source

towavue is licensed under [Apache License 2.0](LICENSE-APACHE); see [NOTICE](NOTICE). Third-party components retain their own licenses; see [third-party notices](third-party/README.md).

Our [codec patent position](CODEC-PATENTS.txt) is that third-party codec patents do not apply to our free distribution of towavue for Windows.

Each release includes a matching `sources.zip` with application and native sources, patches, and original notices. **Help > Show licenses and sources** opens the installed notices and source link. See the [development guide](docs/DEVELOPMENT.md) for building and the [contribution guidelines](CONTRIBUTING.md) for translations, bug fixes and feature requests.
