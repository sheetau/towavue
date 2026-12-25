# Fluent System Icons

Unmodified Microsoft Fluent System Icons SVGs from commit
[`883bef1e12d37343d0b2a64a1af43d0209de1128`](https://github.com/microsoft/fluentui-system-icons/tree/883bef1e12d37343d0b2a64a1af43d0209de1128)
are bundled with the upstream [MIT license](LICENSE) and [NOTICE](NOTICE).
`upstream.json` records each original path and SHA-256, including both notices.

Regular Arrow Enter Left identifies Enter in shortcut keycaps.
Regular Checkmark uses the standard 16-point icon area in the palette
and a centered 12-point area inside checkboxes. The long stroke runs through
physical pixel centers at 45 degrees to keep the diagonal sharp.
The 16-unit filled Play/Pause/Previous/Next artwork serves both UI transport
and taskbar buttons. Regular Arrow Repeat All/Arrow Repeat 1/Arrow Shuffle,
Arrow Repeat All Off, Arrow Shuffle Off and Clock Pause serve playback modes.
Image/Filmstrip Play/Music Note 2 serve Gallery filters and media-tab/recent-file decorations;
Image Multiple identifies Gallery view and the Gallery tab. Folder Open Vertical identifies Folder view in the status bar. Frame identifies the Reference tab. Arrow Turn Bidirectional Down Right supplies the eight orientations of the Reference rotation cursor. Key Command opens the command palette in the main menu. Add also opens the file picker beside the last tab. Keyboard serves the shortcut settings tab and key recorder. Arrow Sort Down Lines, Dismiss, Edit and Add serve its precedence, clear and binding controls.
Link and Link Off, rotated 90 degrees at rasterization, serve the Resize
aspect-ratio toggle. Link Off's smallest upstream artwork is 20 units; the
generator normalizes its coordinates to the shared 16-unit drawing space.
Document Arrow Right and Folder Open open the native pickers from Everything search.
Pin marks pinned folders in Folder view, the Gallery tab, the File menu and the command palette.
Arrow Left and Arrow Right serve path-history navigation. Compound filled outlines
are rasterized with their original winding and without adding a stroke.
The UI uses a 16-point box and taskbar buttons use 32 points.
Play's upstream optical alignment is translated 1.5 source units left at rasterization
to center its silhouette in our compact buttons, consistently across UI and taskbar
sizes. Source SVGs and generated paths remain unchanged (upstream discussion:
[Play alignment](https://github.com/microsoft/fluentui-system-icons/issues/137)).
Tab close uses the 12-unit regular Dismiss at its native stroke width. Its
eight-point silhouette and the eight-point filled unsaved Circle are rasterized
to whole physical pixels and centered in the existing icon slot. Speaker 2 and Speaker Mute show volume state, Settings
opens shortcut settings, and Chevron Up rotates for
directional menu, browser, and palette controls. The custom logo, reading
artwork and Chromium cursors retain their own assets.

Run `python scripts/generate-fluent-paths.py` to regenerate the Rust paths, or
add `--check` to verify all source hashes and generated output. This offline
standard-library tool adds no product dependency or build-time network access.
