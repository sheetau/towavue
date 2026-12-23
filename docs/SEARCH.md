# File search

The Gallery tab, Folder view, Gallery view and the file picker share an expression syntax based on
[Everything](https://www.voidtools.com/support/everything/search_syntax/).
Search filters the current surface; it does not add folders to the library or
change the filesystem. The Gallery tab searches recorded visits or its selected folder. Gallery view (G) searches recorded visits. Folder view (F) searches the
current folder or the images grouped in the current tab.

## Search files and folders

Click **+** after the last tab or press Ctrl+P or Ctrl+T. An empty search shows
recent files and folders. Type a name to include the current folder hierarchy.
Files come first. Within each group recent matches precede other matches.

| Shortcut | Editable prefix | Search scope |
|---|---|---|
| Ctrl+P or Ctrl+T | None | Recent items and the current folder hierarchy |
| Ctrl+Shift+F | `folder:` | Folders only |
| Ctrl+G | `@` | Immediate files and subfolders, without history |
| Ctrl+Shift+G | `@ folder:` | Direct subfolders, without history |
| Ctrl+Shift+P | `>` | Commands |

Leave a space after `folder:` before entering a name. For example, `folder: beach`
finds folders named like “beach”. Both `@ folder: beach` and `folder: @beach`
limit those results to direct subfolders. The older `:beach` form still works.
Remove the prefixes to return to ordinary search. Quote a literal leading
symbol, as in `"@home"`.

With `@`, files and folders each follow their fixed sort setting. Stronger
matches come first, with the chosen order breaking ties. For example,
`@ ext:png` lists PNG files in the selected media order. When the setting is
Shell order, the picker breaks ties alphabetically by normalized path without
waiting for Explorer. The Gallery tab and both thumbnail views keep the order of the list being
filtered, including Gallery history and manually grouped images.

## Search Everything

The Search Everything command queries the running index, including directories and supported media across drives. Plain terms match the full path, so a folder name and a filename can be entered as separate terms. This picker accepts native Everything expressions such as `folder: holiday` and `ext:jpg;png beach`. Open File, Open Folder and Save As use the index when available. Turn off **File > Use Everything for file dialogs** to open Windows dialogs by default. The icons beside the search field also open the corresponding Windows dialogs.

In the Windows Open File dialog, use Ctrl or Shift to select multiple files. Select the arrow on the Open button to change the destination. **Open in same tab** accepts one file in a regular tab. In Reference it places one or more images on the canvas. **Open in new window** sends the selection to one window.

In Save As, enter a file name and choose a folder, or paste a full path in the file name field. A full path overrides the folder selection. Press Enter to save. You can confirm or cancel replacement if the file already exists.

Typing a supported extension updates the format list. Choosing a format changes the extension in the name. If you leave off the extension, the picker adds the selected one. If the extension is unavailable, correct it and try again.

The source folder is selected initially for file-backed documents. **File > Search Everything** opens the global picker directly with Ctrl+Alt+P.

| Expression | Meaning |
|---|---|
| `holiday beach` | Both terms |
| `holiday\|beach` | Either term |
| `!draft` | Exclude a term |
| `!<holiday beach>` | Exclude files matching both terms |
| `"summer holiday"` | Match that contiguous phrase, including the space |
| `*.mp4` | Match the whole filename with a wildcard |
| `photo-?.png` | Match one character with `?` |
| `ext:jpg;png` | Either extension, case insensitive |
| `image:`, `video:`, `audio:` | A media type supported by towavue |
| `folder:"C:/My Media"` | Files in that folder or its descendants |
| `parent:"C:/My Media"` | Files directly in that folder |
| `name:holiday`, `stem:holiday` | Search filename, or filename without its extension |
| `path:holiday` | Search the full path |
| `whole:"holiday.jpg"` | Match the entire filename |

OR has higher precedence than AND, following Everything's default:
`holiday image:|video:` means `holiday <image:|video:>`.
Use angle brackets to specify another grouping. Function groups and lists work
as well: `ext:<jpg|png>` and `ext:jpg;png` are equivalent. Quotes protect spaces
and boolean operators; wildcards remain available in quoted filename patterns.
`*` and `?` do not cross path separators; `**` can cross them.

Matching is case insensitive and accepts either path separator. Plain terms
search names in Folder view and the file picker; including a slash or drive prefix
searches paths. Gallery retains its existing full-path matching. Wildcards match
whole filenames unless the pattern includes a path or uses `path:`. The file
picker retains fuzzy ranking for a single unquoted plain term; expressions and
quoted phrases use strict matching. The Gallery tab and both thumbnail views retain their display
order instead of ranking results.

An attached value such as `folder:beach` filters entries by their parent path.
The standalone `folder:` picker prefix selects directories. A full folder path respects
directory boundaries (`C:/Media` does not include `C:/Media2`). A folder-name
fragment searches parent paths. No filesystem traversal is added to the Gallery tab or either
thumbnail view by this function.

## Gallery dates

`dg:` (also `date-gallery:`) searches the local calendar date of the recorded
visit. It is available when Gallery shows recent files with the date rail.

| Expression | Meaning |
|---|---|
| `dg:today`, `dg:yesterday` | A local calendar day |
| `dg:thisweek`, `dg:lastweek` | A calendar week, starting on Monday |
| `dg:thismonth`, `dg:lastmonth` | A calendar month |
| `dg:thisyear`, `dg:lastyear` | A calendar year |
| `dg:2026`, `dg:2026-10`, `dg:2026/10/23` | A year, month or day |
| `dg:2026/01/01..2026/10/23` | An inclusive range |
| `dg:>=2026-10`, `dg:<2026-10` | On/after, or before, a calendar boundary |
| `dg:2026-10..`, `dg:..2026-09` | An open-ended range |
| `dg:unknown` | Legacy visits without a recorded date |

`=`, `==`, `!`, `!=`, `<`, `<=`, `>` and `>=` are supported before date values.
For a month/year, equality covers that whole period and `>` starts after it.
Unknown dates do not match ordinary date comparisons. A leading NOT can include
unknown visits, for example `!dg:today`.

Size (`size:`), modification date (`dm:`) and creation date (`dc:`) are not
available: these properties are not retained in the browsing lists. Searches
never fetch metadata synchronously while drawing. Content search, regular
expressions, custom macros and other Everything functions are not implemented.
An invalid or unfinished expression has no results; Gallery and the file picker
use their existing empty-result message to explain malformed syntax. The search
field itself keeps its ordinary appearance.
