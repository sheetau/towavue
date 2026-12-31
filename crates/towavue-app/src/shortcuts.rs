use crate::configuration::Error;
use crate::localization::Text;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use towavue_core::{CommandId, KeySequence, ShortcutBindings};

mod editor;
pub use editor::save_command;

const CURRENT_BINDING_HEADER: &str = "# towavue shortcuts v22";
const REFERENCE_BINDING_HEADER: &str = "# towavue shortcuts v21";
const ADD_TAB_BINDING_HEADER: &str = "# towavue shortcuts v20";
const SEARCH_EVERYTHING_BINDING_HEADER: &str = "# towavue shortcuts v19";
const UNBOUND_SEARCH_HEADER: &str = "# towavue shortcuts v18";
const PORTABLE_BINDING_HEADER: &str = "# towavue shortcuts v17";
const SAME_KIND_BINDING_HEADER: &str = "# towavue shortcuts v16";
const FOCUS_BINDING_HEADER: &str = "# towavue shortcuts v15";
const HISTORY_BINDING_HEADER: &str = "# towavue shortcuts v14";
const SEARCH_BINDING_HEADER: &str = "# towavue shortcuts v13";
const NAVIGATION_BINDING_HEADER: &str = "# towavue shortcuts v12";
const SELECTION_BINDING_HEADER: &str = "# towavue shortcuts v11";
const VOLUME_BINDING_HEADER: &str = "# towavue shortcuts v10";
const ZOOM_BINDING_HEADER: &str = "# towavue shortcuts v9";
const EDITOR_BINDING_HEADER: &str = "# towavue shortcuts v8";

const MULTI_BINDING_HEADER: &str = "# towavue shortcuts v2";
const FRAME_BINDING_HEADER: &str = "# towavue shortcuts v3";
const IMAGE_BINDING_HEADER: &str = "# towavue shortcuts v4";
const READING_BINDING_HEADER: &str = "# towavue shortcuts v6";
const RECENT_FOLDER_BINDING_HEADER: &str = "# towavue shortcuts v7";
const FULLSCREEN_BINDING_HEADER: &str = "# towavue shortcuts v5";

pub fn load() -> Result<(ShortcutBindings, PathBuf), Error> {
    let path = config_path()?;
    load_from(&path).map(|bindings| (bindings, path))
}

pub fn load_from(path: &Path) -> Result<ShortcutBindings, Error> {
    let defaults = defaults();
    if !path.exists() {
        let parent = path
            .parent()
            .ok_or(Error::Text(Text::ShortcutPathNoParent))?;
        fs::create_dir_all(parent).map_err(Error::from)?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(serialize(&defaults).as_bytes()))
            .map_err(Error::from)?;
        return Ok(defaults);
    }
    let text = fs::read_to_string(path).map_err(Error::from)?;
    parse(&text, defaults)
}

pub fn config_path() -> Result<PathBuf, Error> {
    crate::configuration::path(std::env::var_os("APPDATA"), "shortcuts.conf")
}

pub fn defaults() -> ShortcutBindings {
    let mut bindings = ShortcutBindings::default();
    for (command, shortcut) in [
        (CommandId::OpenFile, "Ctrl+O"),
        (CommandId::SearchEverything, "Ctrl+Alt+P"),
        (CommandId::GoToFile, "Ctrl+P"),
        (CommandId::OpenRecentFolder, "Ctrl+Shift+F"),
        (CommandId::FocusSearch, "Ctrl+F"),
        (CommandId::SearchCurrentFiles, "Ctrl+G"),
        (CommandId::SearchCurrentFolders, "Ctrl+Shift+G"),
        (CommandId::ToggleFullscreen, "F11"),
        (CommandId::ToggleExpandedMedia, "E"),
        (CommandId::OpenFolder, "Ctrl+Shift+O"),
        (CommandId::CloseTab, "Ctrl+W"),
        (CommandId::DuplicateTab, "Ctrl+D"),
        (CommandId::ReopenClosedTab, "Ctrl+Shift+T"),
        (CommandId::NextTab, "Ctrl+Tab"),
        (CommandId::OpenGallery, "Ctrl+E"),
        (CommandId::OpenReference, "Ctrl+N"),
        (CommandId::PreviousTab, "Ctrl+Shift+Tab"),
        (CommandId::TogglePause, "Space"),
        (CommandId::PlayTimeSelection, "Shift+Space"),
        (CommandId::SeekBackward, "Left"),
        (CommandId::SeekForward, "Right"),
        (CommandId::SeekBackwardLarge, "Shift+Left"),
        (CommandId::SeekForwardLarge, "Shift+Right"),
        (CommandId::SeekVideo0, "0"),
        (CommandId::SeekVideo10, "1"),
        (CommandId::SeekVideo20, "2"),
        (CommandId::SeekVideo30, "3"),
        (CommandId::SeekVideo40, "4"),
        (CommandId::SeekVideo50, "5"),
        (CommandId::SeekVideo60, "6"),
        (CommandId::SeekVideo70, "7"),
        (CommandId::SeekVideo80, "8"),
        (CommandId::SeekVideo90, "9"),
        (CommandId::PreviousImage, "Left"),
        (CommandId::NextImage, "Right"),
        (CommandId::FirstImage, "Home"),
        (CommandId::LastImage, "End"),
        (CommandId::PreviousSameKind, "Ctrl+Left"),
        (CommandId::NextSameKind, "Ctrl+Right"),
        (CommandId::PreviousFolder, "Ctrl+Alt+Left"),
        (CommandId::NextFolder, "Ctrl+Alt+Right"),
        (CommandId::ParentFolder, "Ctrl+Alt+Up"),
        (CommandId::FirstChildFolder, "Ctrl+Alt+Down"),
        (CommandId::HistoryBack, "Alt+Left"),
        (CommandId::HistoryForward, "Alt+Right"),
        (CommandId::PreviousMedia, "Shift+Tab"),
        (CommandId::NextMedia, "Tab"),
        (CommandId::ToggleFolderView, "F"),
        (CommandId::ToggleFilmstrip, "Shift+F"),
        (CommandId::ToggleGalleryView, "G"),
        (CommandId::ToggleCommandPalette, "Ctrl+Shift+P"),
        (CommandId::OpenKeyboardSettings, "Ctrl+K Ctrl+S"),
        (CommandId::ZoomIn, "Plus"),
        (CommandId::ZoomOut, "Minus"),
        (CommandId::ActualSize, "Ctrl+H"),
        (CommandId::WindowZoom25, "Alt+1"),
        (CommandId::WindowZoom50, "Alt+2"),
        (CommandId::WindowZoom100, "Alt+3"),
        (CommandId::WindowZoom200, "Alt+4"),
        (CommandId::FitWindowToZoom, "Alt+5"),
        (CommandId::FitToWindow, "Shift+W"),
        (CommandId::CoverWindow, "Shift+C"),
        (CommandId::ClearSelection, "Escape"),
        (CommandId::SelectAll, "Ctrl+A"),
        (CommandId::DeleteTimeSelection, "Delete"),
        (CommandId::KeepTimeSelection, "Ctrl+Y"),
        (CommandId::ZoomSelection, "Ctrl+Shift+Y"),
        (CommandId::ToggleReadingMode, "B"),
        (CommandId::ReadingLeft, "Left"),
        (CommandId::ReadingRight, "Right"),
        (CommandId::IncreaseReadingPages, "Ctrl+]"),
        (CommandId::DecreaseReadingPages, "Ctrl+["),
        (CommandId::IncreaseReadingFirstPage, "Ctrl+Shift+Right"),
        (CommandId::DecreaseReadingFirstPage, "Ctrl+Shift+Left"),
        (CommandId::ToggleReadingAxis, "R"),
        (CommandId::ReverseReadingOrder, "H"),
        (CommandId::ReloadFolderOrder, "F5"),
        (CommandId::Undo, "Ctrl+Z"),
        (CommandId::Redo, "Ctrl+Shift+Z"),
        (CommandId::ApplyCrop, "Ctrl+Y"),
        (CommandId::CopyImage, "Ctrl+C"),
        (CommandId::FitReferenceSelection, "Space"),
        (CommandId::ArrangeReference, "Shift+A"),
        (CommandId::ResetReferenceTransform, "Shift+0"),
        (CommandId::PasteImage, "Ctrl+V"),
        (CommandId::PasteImageNewTab, "Ctrl+Shift+V"),
        (CommandId::ResizeImage, "Ctrl+R"),
        (CommandId::ResizeVideo, "Ctrl+R"),
        (CommandId::FreeRotateImage, "Ctrl+Shift+R"),
        (CommandId::FreeRotateVideo, "Ctrl+Shift+R"),
        (CommandId::CycleAudioRepeat, "Ctrl+R"),
        (CommandId::CycleAudioTrack, "Alt+A"),
        (CommandId::ToggleVideoRepeat, "Shift+R"),
        (CommandId::RotateClockwise, "R"),
        (CommandId::RotateCounterclockwise, "L"),
        (CommandId::RotateFineClockwise, "Alt+R"),
        (CommandId::RotateFineCounterclockwise, "Alt+L"),
        (CommandId::FlipHorizontal, "H"),
        (CommandId::FlipVertical, "V"),
        (CommandId::SetTrimStart, "I"),
        (CommandId::SetTrimEnd, "O"),
        (CommandId::VolumeDown, "Down"),
        (CommandId::VolumeUp, "Up"),
        (CommandId::ToggleMute, "M"),
        (CommandId::MuteAudioTrack, "Ctrl+Shift+M"),
        (CommandId::RateDown, "Ctrl+,"),
        (CommandId::RateUp, "Ctrl+."),
        (CommandId::PreviousVideoFrame, ","),
        (CommandId::NextVideoFrame, "."),
        (CommandId::StepAudioBackward, ","),
        (CommandId::StepAudioForward, "."),
        (CommandId::ResetRate, "/"),
        (CommandId::DeleteFile, "Delete"),
        (CommandId::RenameFile, "F2"),
        (CommandId::MoveFile, "F7"),
        (CommandId::Save, "Ctrl+S"),
        (CommandId::ExportAs, "Ctrl+Shift+S"),
        (CommandId::ToggleTimeline, "T"),
        (CommandId::ToggleHardwareEncode, "Ctrl+Shift+E"),
        (CommandId::JumpImagesBackward1, "Ctrl+Shift+1"),
        (CommandId::JumpImagesBackward2, "Ctrl+Shift+2"),
        (CommandId::JumpImagesBackward3, "Ctrl+Shift+3"),
        (CommandId::JumpImagesBackward4, "Ctrl+Shift+4"),
        (CommandId::JumpImagesBackward5, "Ctrl+Shift+5"),
        (CommandId::JumpImagesBackward6, "Ctrl+Shift+6"),
        (CommandId::JumpImagesBackward7, "Ctrl+Shift+7"),
        (CommandId::JumpImagesBackward8, "Ctrl+Shift+8"),
        (CommandId::JumpImagesBackward9, "Ctrl+Shift+9"),
        (CommandId::JumpImagesBackward10, "Ctrl+Shift+0"),
        (CommandId::JumpImagesForward1, "Ctrl+1"),
        (CommandId::JumpImagesForward2, "Ctrl+2"),
        (CommandId::JumpImagesForward3, "Ctrl+3"),
        (CommandId::JumpImagesForward4, "Ctrl+4"),
        (CommandId::JumpImagesForward5, "Ctrl+5"),
        (CommandId::JumpImagesForward6, "Ctrl+6"),
        (CommandId::JumpImagesForward7, "Ctrl+7"),
        (CommandId::JumpImagesForward8, "Ctrl+8"),
        (CommandId::JumpImagesForward9, "Ctrl+9"),
        (CommandId::JumpImagesForward10, "Ctrl+0"),
        (CommandId::SelectAspectSquare, "Ctrl+K 1"),
        (CommandId::SelectAspectFourThree, "Ctrl+K 2"),
        (CommandId::SelectAspectThreeFour, "Ctrl+K 3"),
        (CommandId::SelectAspectThreeTwo, "Ctrl+K 4"),
        (CommandId::SelectAspectTwoThree, "Ctrl+K 5"),
        (CommandId::SelectAspectSixteenNine, "Ctrl+K 6"),
        (CommandId::SelectAspectNineSixteen, "Ctrl+K 7"),
    ] {
        bindings.set(
            command,
            shortcut.parse().expect("built-in shortcut is valid"),
        );
    }
    for (command, key) in [
        (CommandId::GoToFile, "Ctrl+T"),
        (CommandId::PreviousSameKind, "Shift+P"),
        (CommandId::NextSameKind, "Shift+N"),
        (CommandId::ClearSelection, "Ctrl+Shift+A"),
        (CommandId::VolumeUp, "Ctrl+Up"),
        (CommandId::VolumeDown, "Ctrl+Down"),
        (CommandId::ZoomIn, "="),
        (CommandId::ToggleFullscreen, "Enter"),
        (CommandId::SeekBackward, "J"),
        (CommandId::TogglePause, "K"),
        (CommandId::SeekForward, "L"),
        (CommandId::PreviousImage, "PageUp"),
        (CommandId::PreviousImage, "Backspace"),
        (CommandId::PreviousImage, "A"),
        (CommandId::PreviousImage, "Shift+Space"),
        (CommandId::ReadingLeft, "A"),
        (CommandId::ReadingRight, "D"),
        (CommandId::NextImage, "PageDown"),
        (CommandId::NextImage, "Space"),
        (CommandId::NextImage, "D"),
        (CommandId::ToggleReadingAxis, "L"),
        (CommandId::ReverseReadingOrder, "V"),
        (CommandId::JumpImagesForward5, "Ctrl+Space"),
        (CommandId::JumpImagesBackward5, "Ctrl+Backspace"),
    ] {
        bindings.add(command, key.parse().expect("built-in alternative"));
    }
    bindings
}

// Loading and rewriting must agree on retired declarations and renamed commands.
// Only known retired names can be dropped. Unknown names still invalidate the file.
fn binding_command(name: &str) -> Result<Option<CommandId>, ()> {
    match name.trim() {
        "reverse_reading_folder_order"
        | "toggle_grid_menu"
        | "thumbnail_grid"
        | "thumbnail_row"
        | "filmstrip_grid"
        | "filmstrip_row" => Ok(None),
        name => name.parse().map(Some),
    }
}

fn parse(text: &str, mut bindings: ShortcutBindings) -> Result<ShortcutBindings, Error> {
    let text = text.trim_start_matches('\u{feff}');
    let original_expanded_binding = text
        .lines()
        .any(|line| line.trim() == REFERENCE_BINDING_HEADER);
    let reference_bindings = original_expanded_binding
        || text
            .lines()
            .any(|line| line.trim() == CURRENT_BINDING_HEADER);
    let add_tab_bindings = reference_bindings
        || text
            .lines()
            .any(|line| line.trim() == ADD_TAB_BINDING_HEADER);
    let current_bindings = add_tab_bindings
        || text
            .lines()
            .any(|line| line.trim() == SEARCH_EVERYTHING_BINDING_HEADER);
    let unbound_search = text
        .lines()
        .any(|line| line.trim() == UNBOUND_SEARCH_HEADER);
    let portable_bindings = current_bindings
        || unbound_search
        || text
            .lines()
            .any(|line| line.trim() == PORTABLE_BINDING_HEADER);
    let same_kind_bindings = portable_bindings
        || text
            .lines()
            .any(|line| line.trim() == SAME_KIND_BINDING_HEADER);
    let focus_search_bindings =
        same_kind_bindings || text.lines().any(|line| line.trim() == FOCUS_BINDING_HEADER);
    let mut implicit_same_kind =
        std::collections::BTreeSet::from([CommandId::PreviousSameKind, CommandId::NextSameKind]);
    let history_bindings = focus_search_bindings
        || text
            .lines()
            .any(|line| line.trim() == HISTORY_BINDING_HEADER);
    let current_search_bindings = history_bindings
        || text
            .lines()
            .any(|line| line.trim() == SEARCH_BINDING_HEADER);
    let navigation_bindings = current_search_bindings
        || text
            .lines()
            .any(|line| line.trim() == NAVIGATION_BINDING_HEADER);
    let selection_bindings = navigation_bindings
        || text
            .lines()
            .any(|line| line.trim() == SELECTION_BINDING_HEADER);
    let mut implicit_navigation = std::collections::BTreeSet::from([
        CommandId::PreviousImage,
        CommandId::ReadingLeft,
        CommandId::ReadingRight,
    ]);
    let mut unchanged_navigation_images = std::collections::BTreeSet::new();
    let volume_bindings = selection_bindings
        || text
            .lines()
            .any(|line| line.trim() == VOLUME_BINDING_HEADER);
    let mut implicit_deselect = true;
    let zoom_bindings =
        volume_bindings || text.lines().any(|line| line.trim() == ZOOM_BINDING_HEADER);
    let mut implicit_volume =
        std::collections::BTreeSet::from([CommandId::VolumeUp, CommandId::VolumeDown]);
    let mut implicit_zoom = true;
    let editor_bindings = zoom_bindings
        || text
            .lines()
            .any(|line| line.trim() == EDITOR_BINDING_HEADER);
    let mut declared = std::collections::BTreeSet::new();
    let recent_folder_bindings = editor_bindings
        || text
            .lines()
            .any(|line| line.trim() == RECENT_FOLDER_BINDING_HEADER);
    let reading_bindings = recent_folder_bindings
        || text
            .lines()
            .any(|line| line.trim() == READING_BINDING_HEADER);
    let mut unchanged_image_bindings = std::collections::BTreeSet::new();
    let fullscreen_bindings = reading_bindings
        || text
            .lines()
            .any(|line| line.trim() == FULLSCREEN_BINDING_HEADER);
    let mut implicit_fullscreen = true;
    let image_bindings =
        fullscreen_bindings || text.lines().any(|line| line.trim() == IMAGE_BINDING_HEADER);
    let frame_bindings =
        image_bindings || text.lines().any(|line| line.trim() == FRAME_BINDING_HEADER);
    let legacy = !frame_bindings && !text.lines().any(|line| line.trim() == MULTI_BINDING_HEADER);
    let standard = defaults();
    let previous_image_defaults: Vec<_> = standard
        .all(CommandId::PreviousImage)
        .iter()
        .filter(|key| key.to_string() != "Shift+Space")
        .cloned()
        .collect();
    let has_apply_crop = text
        .lines()
        .any(|line| line.trim_start().starts_with("apply_crop"));
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((command, sequence)) = line.split_once('=') else {
            return Err(Error::MissingEquals {
                file: "shortcuts.conf",
                line: index + 1,
            });
        };
        let Some(command) = binding_command(command).map_err(|_| Error::UnknownCommand {
            file: "shortcuts.conf",
            line: index + 1,
        })?
        else {
            continue;
        };
        // Inherit the easier default only for the original generated binding.
        if command == CommandId::ToggleExpandedMedia
            && sequence.trim() == "Shift+F11"
            && original_expanded_binding
        {
            continue;
        }
        declared.insert(command);
        if sequence.trim().is_empty() {
            // Generated v20 files had no default for New Reference.
            if !reference_bindings && add_tab_bindings && command == CommandId::OpenReference {
                declared.remove(&command);
                continue;
            }
            if !current_search_bindings
                && matches!(
                    command,
                    CommandId::SearchCurrentFiles | CommandId::SearchCurrentFolders
                )
            {
                // These commands had no defaults before v13, including in generated
                // files. Inherit the new keys only if custom commands leave them free.
                declared.remove(&command);
                continue;
            }
            implicit_same_kind.remove(&command);
            implicit_navigation.remove(&command);
            implicit_volume.remove(&command);
            if command == CommandId::ZoomIn {
                implicit_zoom = false;
            }
            if command == CommandId::ClearSelection {
                implicit_deselect = false;
            }
            if command == CommandId::ToggleFullscreen {
                implicit_fullscreen = false;
            }
            bindings.remove(command);
            continue;
        }
        let parts = if legacy {
            vec![sequence]
        } else {
            sequence.split('|').collect()
        };
        let mut sequences = parts
            .into_iter()
            .map(|part| part.trim().parse::<KeySequence>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::InvalidShortcut { line: index + 1 })?;
        if !add_tab_bindings
            && !legacy
            && sequences.len() == 1
            && matches!(
                (command, sequences[0].to_string().as_str()),
                (CommandId::OpenGallery, "Ctrl+T") | (CommandId::GoToFile, "Ctrl+P")
            )
        {
            sequences = standard.all(command).to_vec();
            declared.remove(&command);
        }
        if !focus_search_bindings
            && command == CommandId::OpenRecentFolder
            && sequences.len() == 1
            && sequences[0].to_string() == "Ctrl+F"
        {
            sequences = standard.all(command).to_vec();
            declared.remove(&command);
        }
        if !history_bindings
            && sequences.len() == 1
            && matches!(
                (command, sequences[0].to_string().as_str()),
                (CommandId::PreviousMedia, "Alt+Left") | (CommandId::NextMedia, "Alt+Right")
            )
        {
            // Migrate only the former generated defaults. Custom alternatives,
            // prefixes and explicit unassignment remain exact replacements.
            sequences = standard.all(command).to_vec();
            declared.remove(&command);
        }
        // Old generated files listed every default. Preserve new alternatives
        // only for unchanged defaults; custom bindings remain exact replacements.
        if command == CommandId::ToggleFullscreen {
            implicit_fullscreen = !fullscreen_bindings
                && sequences.len() == 1
                && standard.get(command) == sequences.first();
        }
        if command == CommandId::ClearSelection {
            implicit_deselect = !selection_bindings
                && sequences.len() == 1
                && standard.get(command) == sequences.first();
        }
        if command == CommandId::ZoomIn {
            implicit_zoom = !zoom_bindings
                && sequences.len() == 1
                && standard.get(command) == sequences.first();
        }
        if implicit_volume.contains(&command)
            && (volume_bindings
                || sequences.len() != 1
                || standard.get(command) != sequences.first())
        {
            implicit_volume.remove(&command);
        }
        if implicit_same_kind.contains(&command)
            && (same_kind_bindings
                || sequences.len() != 1
                || standard.get(command) != sequences.first())
        {
            implicit_same_kind.remove(&command);
        }
        let inherit = (implicit_same_kind.contains(&command)
            || implicit_volume.contains(&command)
            || command == CommandId::ClearSelection && implicit_deselect
            || legacy
                && matches!(
                    command,
                    CommandId::SeekBackward | CommandId::SeekForward | CommandId::TogglePause
                )
            || !image_bindings
                && matches!(
                    command,
                    CommandId::PreviousImage
                        | CommandId::NextImage
                        | CommandId::ToggleReadingAxis
                        | CommandId::ReverseReadingOrder
                )
            || command == CommandId::ToggleFullscreen && implicit_fullscreen
            || command == CommandId::ZoomIn && implicit_zoom)
            && sequences.len() == 1
            && standard.get(command) == sequences.first();
        if inherit {
            sequences = standard.all(command).to_vec();
        }
        if !frame_bindings
            && sequences.len() == 1
            && matches!(
                (command, sequences[0].to_string().as_str()),
                (CommandId::RateDown, ",") | (CommandId::RateUp, ".")
            )
        {
            sequences = standard.all(command).to_vec();
        }
        if !reading_bindings
            && matches!(command, CommandId::PreviousImage | CommandId::NextImage)
            && (sequences == standard.all(command)
                || command == CommandId::PreviousImage && sequences == previous_image_defaults)
        {
            unchanged_image_bindings.insert(command);
        }
        if !navigation_bindings
            && matches!(command, CommandId::PreviousImage | CommandId::NextImage)
            && (sequences == standard.all(command)
                || command == CommandId::PreviousImage && sequences == previous_image_defaults)
        {
            unchanged_navigation_images.insert(command);
        }
        if implicit_navigation.contains(&command) {
            let unchanged = match command {
                CommandId::PreviousImage => {
                    sequences == previous_image_defaults || !image_bindings && inherit
                }
                _ => sequences.len() == 1 && standard.get(command) == sequences.first(),
            };
            if !navigation_bindings && unchanged {
                sequences = standard.all(command).to_vec();
            } else {
                implicit_navigation.remove(&command);
            }
        }
        bindings.set(command, sequences[0].clone());
        for sequence in sequences.into_iter().skip(1) {
            bindings.add(command, sequence);
        }
    }
    if !editor_bindings
        && bindings.all(CommandId::ReloadShortcuts)
            == ["Ctrl+K Ctrl+S"
                .parse::<KeySequence>()
                .expect("old reload default")]
    {
        bindings.remove(CommandId::ReloadShortcuts);
        declared.remove(&CommandId::ReloadShortcuts);
    }
    let search = CommandId::SearchEverything;
    let old_search = if portable_bindings {
        "F3"
    } else {
        "Ctrl+Alt+P"
    };
    if !current_bindings
        && (unbound_search && bindings.all(search).is_empty()
            || !unbound_search
                && bindings.all(search)
                    == [old_search
                        .parse::<KeySequence>()
                        .expect("former search default")])
    {
        bindings.set(
            search,
            standard.get(search).expect("search shortcut").clone(),
        );
        declared.remove(&search);
    }
    if !portable_bindings {
        let command = CommandId::ToggleVideoRepeat;
        let replacement = standard.get(command).expect("default repeat shortcut");
        if bindings.all(command)
            == ["Ctrl+Alt+R"
                .parse::<KeySequence>()
                .expect("former repeat default")]
            && !declared.iter().any(|other| {
                *other != command
                    && bindings.all(*other).iter().any(|bound| {
                        bound.strokes().starts_with(replacement.strokes())
                            || replacement.strokes().starts_with(bound.strokes())
                    })
            })
        {
            bindings.set(command, replacement.clone());
        }
    }
    let recent_folder = CommandId::OpenRecentFolder;
    let old_recent: KeySequence = "Ctrl+Alt+O".parse().expect("legacy folder shortcut");
    let new_recent = standard.get(recent_folder).expect("folder shortcut");
    if !recent_folder_bindings
        && declared.contains(&recent_folder)
        && bindings.all(recent_folder) == [old_recent]
        && !declared.iter().any(|command| {
            *command != recent_folder
                && bindings.all(*command).iter().any(|bound| {
                    bound.strokes().starts_with(new_recent.strokes())
                        || new_recent.strokes().starts_with(bound.strokes())
                })
        })
    {
        // Migrate only an old generated default when the new chord is free.
        // Versioned explicit bindings, alternatives and custom prefixes stay exact.
        bindings.set(recent_folder, new_recent.clone());
    }
    let enter: KeySequence = "Enter".parse().expect("built-in alternative");
    if implicit_fullscreen
        && declared.iter().any(|command| {
            *command != CommandId::ToggleFullscreen
                && bindings
                    .all(*command)
                    .iter()
                    .any(|sequence| sequence.strokes().starts_with(enter.strokes()))
        })
    {
        bindings.set(
            CommandId::ToggleFullscreen,
            "F11".parse().expect("built-in shortcut"),
        );
    }
    if !has_apply_crop
        && text.lines().any(|line| {
            line.split_once('=')
                .is_some_and(|(key, _)| key.trim() == "toggle_crop_preview")
        })
        && bindings
            .get(CommandId::ZoomSelection)
            .is_some_and(|sequence| sequence.to_string() == "Ctrl+Y")
    {
        bindings.set(
            CommandId::ZoomSelection,
            "Ctrl+Shift+Y".parse().expect("migration shortcut is valid"),
        );
        bindings.set(
            CommandId::ApplyCrop,
            "Ctrl+Y".parse().expect("migration shortcut is valid"),
        );
    }
    // New defaults must not shadow a previously configured command or prefix.
    // Explicit declarations retain the usual conflict rules.
    for definition in towavue_core::command_definitions()
        .iter()
        .filter(|definition| {
            (definition.id.as_str().starts_with("jump_images_")
                || definition.id.video_seek_percent().is_some()
                || definition.id.as_str().starts_with("select_aspect_")
                || matches!(
                    definition.id,
                    CommandId::ToggleGalleryView
                        | CommandId::ToggleExpandedMedia
                        | CommandId::ToggleFilmstrip
                        | CommandId::CycleAudioTrack
                        | CommandId::WindowZoom25
                        | CommandId::ArrangeReference
                        | CommandId::ResetReferenceTransform
                        | CommandId::FitReferenceSelection
                        | CommandId::WindowZoom50
                        | CommandId::WindowZoom100
                        | CommandId::WindowZoom200
                        | CommandId::FitWindowToZoom
                        | CommandId::DuplicateTab
                        | CommandId::SeekBackwardLarge
                        | CommandId::SeekForwardLarge
                        | CommandId::PasteImage
                        | CommandId::PasteImageNewTab
                        | CommandId::FreeRotateImage
                        | CommandId::FreeRotateVideo
                        | CommandId::RotateFineClockwise
                        | CommandId::RotateFineCounterclockwise
                        | CommandId::ToggleVideoRepeat
                        | CommandId::SearchEverything
                        | CommandId::GoToFile
                        | CommandId::OpenGallery
                        | CommandId::OpenReference
                        | CommandId::OpenRecentFolder
                        | CommandId::FocusSearch
                        | CommandId::SearchCurrentFiles
                        | CommandId::SearchCurrentFolders
                        | CommandId::OpenKeyboardSettings
                        | CommandId::ReadingLeft
                        | CommandId::ReadingRight
                        | CommandId::ReloadFolderOrder
                        | CommandId::DeleteFile
                        | CommandId::RenameFile
                        | CommandId::MoveFile
                        | CommandId::PreviousFolder
                        | CommandId::NextFolder
                        | CommandId::ParentFolder
                        | CommandId::FirstChildFolder
                        | CommandId::HistoryBack
                        | CommandId::HistoryForward
                        | CommandId::PreviousMedia
                        | CommandId::NextMedia
                ))
                && !declared.contains(&definition.id)
                || definition.id == CommandId::ZoomIn && implicit_zoom
                || definition.id == CommandId::ClearSelection && implicit_deselect
                || implicit_same_kind.contains(&definition.id)
                || implicit_volume.contains(&definition.id)
                || implicit_navigation.contains(&definition.id)
        })
    {
        let contexts: Vec<_> = [
            towavue_core::MediaKind::Image,
            towavue_core::MediaKind::Video,
            towavue_core::MediaKind::Audio,
        ]
        .into_iter()
        .flat_map(|kind| {
            [false, true].into_iter().flat_map(move |reading_mode| {
                [false, true].map(move |timeline_open| towavue_core::CommandContext {
                    media_kind: Some(kind),
                    reading_mode,
                    timeline_open,
                    has_time_selection: true,
                    can_history_back: true,
                    can_history_forward: true,
                    ..Default::default()
                })
            })
        })
        .chain(std::iter::once(towavue_core::CommandContext::default()))
        .chain(std::iter::once(towavue_core::CommandContext {
            reference: true,
            reference_selection: 2,
            reference_images: true,
            reference_folder: true,
            ..Default::default()
        }))
        .filter(|context| definition.is_enabled(*context))
        .collect();
        let kept: Vec<_> = bindings
            .all(definition.id)
            .iter()
            .filter(|candidate| {
                if definition.id == CommandId::PreviousImage
                    && candidate.to_string() != "Shift+Space"
                    || matches!(
                        definition.id,
                        CommandId::ReadingLeft | CommandId::ReadingRight
                    ) && declared.contains(&definition.id)
                        && *candidate == standard.get(definition.id).expect("reading primary")
                {
                    return true;
                }
                if implicit_same_kind.contains(&definition.id)
                    && !candidate.to_string().starts_with("Shift+")
                {
                    return true;
                }
                // Only newly inherited alternatives may be pruned here.
                // Preserve the old primary Plus binding and explicit custom choices.
                if implicit_volume.contains(&definition.id)
                    && !candidate.to_string().starts_with("Ctrl+")
                {
                    return true;
                }
                if definition.id == CommandId::ZoomIn && candidate.to_string() != "=" {
                    return true;
                }
                if definition.id == CommandId::ClearSelection
                    && candidate.to_string() != "Ctrl+Shift+A"
                {
                    return true;
                }
                !towavue_core::command_definitions().iter().any(|other| {
                    other.id != definition.id
                        && declared.contains(&other.id)
                        && !(matches!(
                            definition.id,
                            CommandId::ReadingLeft | CommandId::ReadingRight
                        ) && unchanged_image_bindings.contains(&other.id))
                        && !(matches!(
                            (definition.id, candidate.to_string().as_str()),
                            (CommandId::ReadingLeft, "A") | (CommandId::ReadingRight, "D")
                        ) && unchanged_navigation_images.contains(&other.id))
                        && contexts.iter().any(|context| other.is_enabled(*context))
                        && bindings.all(other.id).iter().any(|bound| {
                            bound.strokes().starts_with(candidate.strokes())
                                || candidate.strokes().starts_with(bound.strokes())
                        })
                })
            })
            .cloned()
            .collect();
        bindings.remove(definition.id);
        for sequence in kept {
            bindings.add(definition.id, sequence);
        }
    }
    Ok(bindings)
}

fn serialize(bindings: &ShortcutBindings) -> String {
    let mut output = format!(
        "{CURRENT_BINDING_HEADER}\n# Separate alternatives with | and prefix chords with a space.\n# The first binding has priority over alternatives.\n# Example: seek_forward = Right | L\n"
    );
    for definition in towavue_core::command_definitions() {
        let command = definition.id;
        output.push_str(command.as_str());
        output.push_str(" = ");
        output.push_str(
            &bindings
                .all(command)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" | "),
        );
        output.push('\n');
    }
    output
}

#[cfg(test)]
mod tests {
    #[test]
    fn same_kind_alternatives_migrate_without_overriding_custom_keys_or_prefixes() {
        use super::*;
        for (command, primary, alternative) in [
            (CommandId::PreviousSameKind, "Ctrl+Left", "Shift+P"),
            (CommandId::NextSameKind, "Ctrl+Right", "Shift+N"),
        ] {
            let old = format!("{FOCUS_BINDING_HEADER}\n{} = {primary}\n", command.as_str());
            assert_eq!(
                parse(&old, defaults()).expect("old defaults").all(command),
                defaults().all(command)
            );
            for custom in ["", "Alt+Q", primary] {
                let header = if custom == primary {
                    CURRENT_BINDING_HEADER
                } else {
                    FOCUS_BINDING_HEADER
                };
                let source = format!("{header}\n{} = {custom}\n", command.as_str());
                let parsed = parse(&source, defaults()).expect("explicit binding");
                assert!(
                    !parsed
                        .all(command)
                        .iter()
                        .any(|key| key.to_string() == alternative)
                );
            }
            for suffix in ["", " Q"] {
                let source = format!("{old}open_file = {alternative}{suffix}\n");
                let parsed = parse(&source, defaults()).expect("custom conflict");
                assert_eq!(
                    parsed.all(command),
                    &[primary.parse::<KeySequence>().expect("primary")]
                );
            }
        }
    }

    #[test]
    fn search_focus_migrates_only_the_old_folder_default_and_preserves_conflicts() {
        use super::*;
        let old = "# towavue shortcuts v14\nopen_recent_folder = Ctrl+F\n";
        let migrated = parse(old, defaults()).expect("old defaults");
        assert_eq!(
            migrated
                .get(CommandId::OpenRecentFolder)
                .expect("valid shortcut fixture")
                .to_string(),
            "Ctrl+Shift+F"
        );
        assert_eq!(
            migrated
                .get(CommandId::FocusSearch)
                .expect("valid shortcut fixture")
                .to_string(),
            "Ctrl+F"
        );
        assert_eq!(
            parse(&serialize(&migrated), defaults()).expect("valid shortcut fixture"),
            migrated
        );
        for key in [
            "Ctrl+F",
            "Ctrl+F Ctrl+K",
            "Ctrl+Shift+F",
            "Ctrl+Shift+F Ctrl+K",
        ] {
            let bindings = parse(&format!("{old}open_file = {key}\n"), defaults())
                .expect("valid shortcut fixture");
            let blocked = if key.starts_with("Ctrl+Shift") {
                CommandId::OpenRecentFolder
            } else {
                CommandId::FocusSearch
            };
            assert!(bindings.all(blocked).is_empty(), "preserve custom {key}");
        }
        for (header, value) in [
            (CURRENT_BINDING_HEADER, "Ctrl+F"),
            (HISTORY_BINDING_HEADER, "Alt+F"),
            (HISTORY_BINDING_HEADER, ""),
        ] {
            let bindings = parse(
                &format!("{header}\nopen_recent_folder = {value}\nfocus_search =\n"),
                defaults(),
            )
            .expect("valid shortcut fixture");
            assert!(bindings.all(CommandId::FocusSearch).is_empty());
            assert_eq!(
                bindings
                    .get(CommandId::OpenRecentFolder)
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                value
            );
        }
    }

    #[test]
    fn history_keys_migrate_only_unchanged_media_defaults_and_yield_to_custom_bindings() {
        use super::*;
        use towavue_core::{CommandContext, MediaKind, ShortcutMatch};
        let context = CommandContext {
            media_kind: Some(MediaKind::Image),
            can_history_back: true,
            can_history_forward: true,
            ..Default::default()
        };
        let old = "# towavue shortcuts v13\nprevious_media = Alt+Left\nnext_media = Alt+Right\n";
        let bindings = parse(old, defaults()).expect("migration");
        for (key, command) in [
            ("Alt+Left", CommandId::HistoryBack),
            ("Alt+Right", CommandId::HistoryForward),
            ("Tab", CommandId::NextMedia),
            ("Shift+Tab", CommandId::PreviousMedia),
        ] {
            assert_eq!(
                bindings.resolve(&[key.parse().expect("key")], context),
                ShortcutMatch::Command(command)
            );
        }
        assert_eq!(
            parse(&serialize(&bindings), defaults()).expect("round trip"),
            bindings
        );
        for custom in ["Alt+Left", "Alt+Left Ctrl+K", "Tab", "Tab Ctrl+K"] {
            let text = format!("{old}open_file = {custom}\n");
            let bindings = parse(&text, defaults()).expect("custom");
            let key = custom
                .split_whitespace()
                .next()
                .expect("key")
                .parse()
                .expect("stroke");
            assert_eq!(
                bindings.resolve(&[key], context),
                if custom.contains(' ') {
                    ShortcutMatch::Prefix
                } else {
                    ShortcutMatch::Command(CommandId::OpenFile)
                }
            );
        }
        let bindings = parse(
            "# towavue shortcuts v14\nprevious_media = Alt+Left\nhistory_forward =\n",
            defaults(),
        )
        .expect("explicit");
        assert_eq!(
            bindings.all(CommandId::PreviousMedia)[0].to_string(),
            "Alt+Left"
        );
        assert!(bindings.all(CommandId::HistoryBack).is_empty());
        assert!(bindings.all(CommandId::HistoryForward).is_empty());
    }

    #[test]
    fn current_folder_search_defaults_preserve_custom_keys_prefixes_and_unassignment() {
        use towavue_core::{CommandId, MediaKind, ShortcutMatch};
        let context = towavue_core::CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        for (command, key) in [
            (CommandId::SearchCurrentFiles, "Ctrl+G"),
            (CommandId::SearchCurrentFolders, "Ctrl+Shift+G"),
        ] {
            for text in [
                String::new(),
                super::serialize(&super::defaults()),
                "# towavue shortcuts v12\nopen_file = Ctrl+O\n".into(),
                format!("# towavue shortcuts v12\n{} = \n", command.as_str()),
            ] {
                let bindings = super::parse(&text, super::defaults()).expect("bindings");
                assert_eq!(
                    bindings.resolve(&[key.parse().expect("key")], context),
                    ShortcutMatch::Command(command)
                );
            }
            for suffix in ["", " Ctrl+K"] {
                let bindings = super::parse(
                    &format!(
                        "# towavue shortcuts v12\nopen_file = {key}{suffix}\n{} =\n",
                        command.as_str()
                    ),
                    super::defaults(),
                )
                .expect("custom binding");
                assert!(
                    bindings.all(command).is_empty(),
                    "new defaults yield to existing prefixes"
                );
            }
            let bindings = super::parse(
                &format!(
                    "{}\n{} = \n",
                    super::CURRENT_BINDING_HEADER,
                    command.as_str()
                ),
                super::defaults(),
            )
            .expect("unassigned");
            assert!(bindings.all(command).is_empty());
            let bindings = super::parse(
                &format!(
                    "{}\n{} = Ctrl+Alt+G\n",
                    super::CURRENT_BINDING_HEADER,
                    command.as_str()
                ),
                super::defaults(),
            )
            .expect("custom");
            assert_eq!(
                bindings.get(command).expect("custom key").to_string(),
                "Ctrl+Alt+G"
            );
        }
    }

    #[test]
    fn related_folder_defaults_yield_to_explicit_keys_prefixes_and_removal() {
        for header in ["# towavue shortcuts v7", "# towavue shortcuts v12"] {
            for suffix in ["", " Ctrl+K"] {
                let text =
                    format!("{header}\nopen_file = Ctrl+Alt+Right{suffix}\nparent_folder =\n");
                let bindings =
                    super::parse(&text, super::defaults()).expect("custom folder shortcut fixture");
                assert!(bindings.all(towavue_core::CommandId::NextFolder).is_empty());
                assert!(
                    bindings
                        .all(towavue_core::CommandId::ParentFolder)
                        .is_empty()
                );
                assert_eq!(
                    bindings
                        .get(towavue_core::CommandId::PreviousFolder)
                        .expect("custom folder shortcut fixture")
                        .to_string(),
                    "Ctrl+Alt+Left"
                );
                assert_eq!(
                    bindings
                        .get(towavue_core::CommandId::OpenFile)
                        .expect("custom folder shortcut fixture")
                        .to_string(),
                    format!("Ctrl+Alt+Right{suffix}")
                );
            }
        }
    }
    #[test]
    fn legacy_thumbnail_bindings_round_trip_under_current_names() {
        let bindings = parse(
            "toggle_filmstrip = Shift+F8\nfilmstrip_grid = Shift+F9\nfilmstrip_row = Shift+F10\n",
            defaults(),
        )
        .expect("legacy");
        assert_eq!(
            bindings
                .get(CommandId::ToggleFolderView)
                .expect("binding")
                .to_string(),
            "Shift+F8"
        );
        assert_eq!(
            bindings
                .get(CommandId::ToggleFilmstrip)
                .expect("binding")
                .to_string(),
            "Shift+F"
        );
        let custom = parse(
            "thumbnail_grid = F9\nthumbnail_row = F10\nopen_file = Shift+F\n",
            defaults(),
        )
        .expect("retired layouts");
        assert!(custom.get(CommandId::ToggleFilmstrip).is_none());
        let text = serialize(&bindings);
        assert!(!text.contains("toggle_filmstrip"));
        assert_eq!(parse(&text, defaults()).expect("current"), bindings);
    }

    #[test]
    fn retired_grid_binding_is_ignored_without_reclaiming_custom_g_or_other_keys() {
        assert!("toggle_grid_menu".parse::<CommandId>().is_err());
        for kind in [MediaKind::Image, MediaKind::Audio, MediaKind::Video] {
            let context = CommandContext {
                media_kind: Some(kind),
                ..Default::default()
            };
            let stroke = "G".parse::<towavue_core::KeyStroke>().expect("G");
            assert_eq!(
                defaults().resolve(std::slice::from_ref(&stroke), context),
                ShortcutMatch::Command(CommandId::ToggleGalleryView)
            );
            for retired in ["G", "Ctrl+G", "invalid retired value"] {
                let bindings = parse(
                    &format!("toggle_grid_menu = {retired}\nopen_file = G\nclose_tab = Ctrl+W\n"),
                    defaults(),
                )
                .expect("legacy declaration is retired");
                assert_eq!(
                    bindings.resolve(std::slice::from_ref(&stroke), context),
                    ShortcutMatch::Command(CommandId::OpenFile)
                );
                assert_eq!(
                    bindings
                        .get(CommandId::CloseTab)
                        .expect("custom")
                        .to_string(),
                    "Ctrl+W"
                );
                assert!(!serialize(&bindings).contains("toggle_grid_menu"));
                assert_eq!(
                    parse(&serialize(&bindings), defaults()).expect("round trip"),
                    bindings
                );
            }
        }
    }

    #[test]
    fn deselect_alternative_migrates_without_overriding_custom_keys() {
        let alternative: KeySequence = "Ctrl+Shift+A".parse().expect("key");
        for header in ["", VOLUME_BINDING_HEADER, CURRENT_BINDING_HEADER] {
            let missing = parse(&format!("{header}\n"), defaults()).expect("settings");
            assert!(
                missing
                    .all(CommandId::ClearSelection)
                    .contains(&alternative)
            );
            for custom in ["Ctrl+Shift+A", "Ctrl+Shift+A X"] {
                let preserved = parse(&format!("{header}\nopen_file = {custom}\n"), defaults())
                    .expect("settings");
                assert_eq!(
                    preserved.all(CommandId::ClearSelection),
                    &["Escape".parse().expect("key")]
                );
            }
            for value in ["", "Alt+A"] {
                let explicit = parse(
                    &format!("{header}\nclear_selection = {value}\n"),
                    defaults(),
                )
                .expect("settings");
                assert!(
                    !explicit
                        .all(CommandId::ClearSelection)
                        .contains(&alternative)
                );
                assert_eq!(
                    parse(&serialize(&explicit), defaults()).expect("roundtrip"),
                    explicit
                );
            }
        }
        for header in ["", VOLUME_BINDING_HEADER, CURRENT_BINDING_HEADER] {
            let binding = parse(&format!("{header}\nclear_selection = Escape\n"), defaults())
                .expect("settings");
            assert_eq!(
                binding
                    .all(CommandId::ClearSelection)
                    .contains(&alternative),
                header != CURRENT_BINDING_HEADER
            );
        }
        for kind in [MediaKind::Image, MediaKind::Audio, MediaKind::Video] {
            let context = CommandContext {
                media_kind: Some(kind),
                timeline_open: true,
                has_time_selection: true,
                ..Default::default()
            };
            assert_eq!(
                defaults().resolve(alternative.strokes(), context),
                ShortcutMatch::Command(CommandId::ClearSelection)
            );
        }
    }

    #[test]
    fn volume_alternatives_migrate_without_overriding_custom_keys() {
        for (command, primary, alternative) in [
            (CommandId::VolumeUp, "Up", "Ctrl+Up"),
            (CommandId::VolumeDown, "Down", "Ctrl+Down"),
        ] {
            let old = format!("{ZOOM_BINDING_HEADER}\n{} = {primary}\n", command.as_str());
            let migrated = parse(&old, defaults()).expect("legacy settings");
            for kind in [MediaKind::Audio, MediaKind::Video] {
                let context = CommandContext {
                    media_kind: Some(kind),
                    ..Default::default()
                };
                assert_eq!(
                    migrated.resolve(&[alternative.parse().expect("test key")], context),
                    ShortcutMatch::Command(command)
                );
            }
            assert_eq!(
                parse(&serialize(&migrated), defaults()).expect("test binding"),
                migrated
            );
            for value in ["", "Alt+U", primary] {
                let text = format!("{CURRENT_BINDING_HEADER}\n{} = {value}\n", command.as_str());
                let explicit = parse(&text, defaults()).expect("test binding");
                assert!(
                    !explicit
                        .all(command)
                        .contains(&alternative.parse().expect("test key"))
                );
            }
            for custom in [alternative.to_owned(), format!("{alternative} X")] {
                let text = format!("{old}open_file = {custom}\n");
                let preserved = parse(&text, defaults()).expect("test binding");
                assert_eq!(
                    preserved.all(command),
                    &[primary.parse().expect("test key")]
                );
                assert_eq!(
                    preserved
                        .get(CommandId::OpenFile)
                        .expect("test binding")
                        .to_string(),
                    custom
                );
            }
        }
    }

    #[test]
    fn expanded_media_migrates_only_the_free_development_default() {
        let old = format!("{REFERENCE_BINDING_HEADER}\ntoggle_expanded_media = Shift+F11\n");
        let id = CommandId::ToggleExpandedMedia;
        assert_eq!(
            parse(&old, defaults())
                .expect("binding")
                .get(id)
                .expect("binding")
                .to_string(),
            "E"
        );
        assert!(
            parse(&format!("{old}open_file = E X\n"), defaults())
                .expect("binding")
                .all(id)
                .is_empty()
        );
        assert_eq!(
            parse(
                &old.replace(REFERENCE_BINDING_HEADER, CURRENT_BINDING_HEADER),
                defaults()
            )
            .expect("binding")
            .get(id)
            .expect("binding")
            .to_string(),
            "Shift+F11"
        );
    }

    #[test]
    fn new_reference_inherits_only_a_free_default_and_respects_explicit_removal() {
        let old = format!("{ADD_TAB_BINDING_HEADER}\nopen_reference = \n");
        let id = CommandId::OpenReference;
        let inherited = parse(&old, defaults()).expect("v20");
        assert_eq!(
            inherited.get(id).expect("new reference").to_string(),
            "Ctrl+N"
        );
        for custom in ["Ctrl+N", "Ctrl+N X"] {
            let text = format!("{old}open_file = {custom}\n");
            assert!(
                parse(&text, defaults())
                    .expect("custom command")
                    .all(id)
                    .is_empty()
            );
        }
        let mut removed = defaults();
        removed.remove(id);
        assert!(
            parse(&serialize(&removed), defaults())
                .expect("roundtrip")
                .all(id)
                .is_empty()
        );
    }

    #[test]
    fn paste_default_preserves_custom_keys_prefixes_and_explicit_removal() {
        for header in ["", CURRENT_BINDING_HEADER] {
            for key in ["Ctrl+V", "Ctrl+V X"] {
                let text = format!("{header}\nopen_file = {key}\n");
                let custom = parse(&text, defaults()).expect("existing custom binding");
                assert!(custom.all(CommandId::PasteImage).is_empty());
                assert_eq!(
                    custom.get(CommandId::OpenFile).expect("custom").to_string(),
                    key
                );
            }
        }
        let removed = parse(
            &format!("{CURRENT_BINDING_HEADER}\npaste_image = \n"),
            defaults(),
        )
        .expect("explicit removal");
        assert!(removed.all(CommandId::PasteImage).is_empty());
        for key in ["Ctrl+Shift+V", "Ctrl+Shift+V X"] {
            let custom =
                parse(&format!("open_file = {key}\n"), defaults()).expect("custom paste key");
            assert!(custom.all(CommandId::PasteImageNewTab).is_empty());
        }
        let custom = parse("paste_image = Ctrl+K V\n", defaults()).expect("custom paste");
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("roundtrip"),
            custom
        );
    }
    use super::*;
    use towavue_core::{CommandContext, MediaKind, ShortcutMatch};

    #[test]
    fn fine_rotation_defaults_respect_declared_keys_prefixes_and_custom_replacements() {
        let context = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        let bindings = defaults();
        for (command, key) in [
            (CommandId::RotateFineClockwise, "Alt+R"),
            (CommandId::RotateFineCounterclockwise, "Alt+L"),
        ] {
            let key: KeySequence = key.parse().expect("key");
            assert_eq!(
                bindings.resolve(key.strokes(), context),
                ShortcutMatch::Command(command)
            );
            for value in [key.to_string(), format!("{key} Q")] {
                let custom = parse(&format!("rotate_clockwise = {value}\n"), defaults())
                    .expect("custom binding");
                assert!(
                    custom.all(command).is_empty(),
                    "do not shadow a declared shortcut or prefix"
                );
            }
            let custom = parse(&format!("{} = Ctrl+K Q\n", command.as_str()), defaults())
                .expect("custom replacement");
            assert_eq!(
                custom.get(command).expect("custom key").to_string(),
                "Ctrl+K Q"
            );
            assert_eq!(
                parse(&serialize(&custom), defaults()).expect("round trip"),
                custom
            );
        }
        assert_eq!(
            parse(&serialize(&bindings), defaults()).expect("round trip"),
            bindings
        );
    }

    #[test]
    fn free_rotation_binding_is_contextual_and_preserves_custom_keys_and_prefixes() {
        let key: KeySequence = "Ctrl+Shift+R".parse().expect("key");
        let image = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        let video = CommandContext {
            media_kind: Some(MediaKind::Video),
            timeline_open: true,
            ..Default::default()
        };
        assert_eq!(
            defaults().resolve(key.strokes(), video),
            ShortcutMatch::Command(CommandId::FreeRotateVideo)
        );
        for kind in [
            None,
            Some(MediaKind::Image),
            Some(MediaKind::Video),
            Some(MediaKind::Audio),
        ] {
            for reading_mode in [false, true] {
                assert_eq!(
                    defaults().resolve(
                        key.strokes(),
                        CommandContext {
                            media_kind: kind,
                            reading_mode,
                            ..image
                        }
                    ),
                    if kind == Some(MediaKind::Image) && !reading_mode {
                        ShortcutMatch::Command(CommandId::FreeRotateImage)
                    } else {
                        ShortcutMatch::None
                    }
                );
            }
        }
        for custom in ["Ctrl+Shift+R", "Ctrl+Shift+R F"] {
            let bindings =
                parse(&format!("toggle_folder_view = {custom}\n"), defaults()).expect("custom");
            assert!(bindings.get(CommandId::FreeRotateImage).is_none());
            assert!(bindings.get(CommandId::FreeRotateVideo).is_none());
            assert_eq!(
                bindings.resolve(custom.parse::<KeySequence>().expect("key").strokes(), image),
                ShortcutMatch::Command(CommandId::ToggleFolderView)
            );
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("round trip"),
                bindings
            );
        }
        let bindings =
            parse("free_rotate_image = Ctrl+K R\n", defaults()).expect("custom rotation");
        assert_eq!(
            bindings.resolve(key.strokes(), video),
            ShortcutMatch::Command(CommandId::FreeRotateVideo)
        );
        assert_eq!(bindings.resolve(key.strokes(), image), ShortcutMatch::None);
        assert_eq!(
            bindings.resolve(
                "Ctrl+K R".parse::<KeySequence>().expect("key").strokes(),
                image
            ),
            ShortcutMatch::Command(CommandId::FreeRotateImage)
        );
        assert_eq!(
            parse(&serialize(&bindings), defaults()).expect("round trip"),
            bindings
        );
    }

    #[test]
    fn aspect_preset_prefixes_are_contextual_and_preserve_existing_configuration() {
        let default = defaults();
        let presets: Vec<_> = towavue_core::command_definitions()
            .iter()
            .filter(|definition| definition.id.as_str().starts_with("select_aspect_"))
            .collect();
        for (index, definition) in presets.iter().enumerate() {
            let key: KeySequence = format!("Ctrl+K {}", index + 1).parse().expect("preset");
            for kind in [
                None,
                Some(MediaKind::Image),
                Some(MediaKind::Video),
                Some(MediaKind::Audio),
            ] {
                for reading_mode in [false, true] {
                    for timeline_open in [false, true] {
                        let context = CommandContext {
                            media_kind: kind,
                            reading_mode,
                            timeline_open,
                            has_time_selection: true,
                            ..Default::default()
                        };
                        let enabled = kind == Some(MediaKind::Image) && !reading_mode
                            || kind == Some(MediaKind::Video) && timeline_open;
                        assert_eq!(definition.is_enabled(context), enabled);
                        assert_eq!(
                            default.resolve(key.strokes(), context),
                            if enabled {
                                ShortcutMatch::Command(definition.id)
                            } else {
                                ShortcutMatch::None
                            }
                        );
                    }
                }
            }
        }
        let image = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        let video = CommandContext {
            media_kind: Some(MediaKind::Video),
            timeline_open: true,
            has_time_selection: true,
            ..Default::default()
        };
        for (command, context) in [
            ("toggle_folder_view", image),
            ("keep_time_selection", video),
        ] {
            for key in ["Ctrl+K", "Ctrl+K 1", "Ctrl+K 1 F"] {
                let bindings = parse(&format!("{command} = {key}\n"), defaults()).expect("custom");
                assert_eq!(
                    bindings.resolve(key.parse::<KeySequence>().expect("key").strokes(), context),
                    ShortcutMatch::Command(command.parse().expect("id"))
                );
                assert_eq!(
                    parse(&serialize(&bindings), defaults()).expect("round trip"),
                    bindings
                );
                assert!(bindings.get(CommandId::SelectAspectSquare).is_none());
            }
        }
        let custom = parse("select_aspect_1_1 = Ctrl+Q\n", defaults()).expect("custom preset");
        assert_eq!(
            custom.resolve(
                "Ctrl+Q".parse::<KeySequence>().expect("key").strokes(),
                image
            ),
            ShortcutMatch::Command(CommandId::SelectAspectSquare)
        );
        assert_eq!(
            custom.resolve(
                "Ctrl+K 1".parse::<KeySequence>().expect("key").strokes(),
                image
            ),
            ShortcutMatch::None
        );
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("round trip"),
            custom
        );
    }

    #[test]
    fn image_aliases_and_numbered_jumps_respect_media_and_reading_contexts() {
        let bindings = defaults();
        for reading_mode in [false, true] {
            let context = CommandContext {
                media_kind: Some(MediaKind::Image),
                reading_mode,
                ..Default::default()
            };
            for (keys, command) in [
                (
                    &["Left", "A"][..],
                    if reading_mode {
                        CommandId::ReadingLeft
                    } else {
                        CommandId::PreviousImage
                    },
                ),
                (
                    &["Right", "D"][..],
                    if reading_mode {
                        CommandId::ReadingRight
                    } else {
                        CommandId::NextImage
                    },
                ),
                (
                    &["PageUp", "Backspace", "Shift+Space"][..],
                    CommandId::PreviousImage,
                ),
                (&["PageDown", "Space"][..], CommandId::NextImage),
                (&["Ctrl+Space"][..], CommandId::JumpImagesForward5),
                (&["Ctrl+Backspace"][..], CommandId::JumpImagesBackward5),
                (&["Ctrl+Left"][..], CommandId::PreviousSameKind),
                (&["Ctrl+Right"][..], CommandId::NextSameKind),
                (
                    &["L"][..],
                    if reading_mode {
                        CommandId::ToggleReadingAxis
                    } else {
                        CommandId::RotateCounterclockwise
                    },
                ),
                (
                    &["V"][..],
                    if reading_mode {
                        CommandId::ReverseReadingOrder
                    } else {
                        CommandId::FlipVertical
                    },
                ),
            ] {
                for key in keys {
                    assert_eq!(
                        bindings.resolve(
                            key.parse::<KeySequence>()
                                .expect("valid test binding")
                                .strokes(),
                            context
                        ),
                        ShortcutMatch::Command(command),
                        "{key}, reading={reading_mode}"
                    );
                }
            }
            for count in 1..=10 {
                for (direction, modifier) in [("forward", "Ctrl"), ("backward", "Ctrl+Shift")] {
                    let command = format!("jump_images_{direction}_{count}")
                        .parse::<CommandId>()
                        .expect("valid test binding");
                    let key = format!("{modifier}+{}", count % 10)
                        .parse::<KeySequence>()
                        .expect("valid test binding");
                    assert_eq!(
                        bindings.resolve(key.strokes(), context),
                        ShortcutMatch::Command(command)
                    );
                    for media_kind in [None, Some(MediaKind::Video), Some(MediaKind::Audio)] {
                        assert_eq!(
                            bindings.resolve(
                                key.strokes(),
                                CommandContext {
                                    media_kind,
                                    ..context
                                }
                            ),
                            ShortcutMatch::None
                        );
                    }
                }
            }
        }
        for media_kind in [Some(MediaKind::Video), Some(MediaKind::Audio)] {
            let context = CommandContext {
                media_kind,
                ..Default::default()
            };
            assert_eq!(
                bindings.resolve(
                    "Space"
                        .parse::<KeySequence>()
                        .expect("valid test binding")
                        .strokes(),
                    context
                ),
                ShortcutMatch::Command(CommandId::TogglePause)
            );
            for key in [
                "PageUp",
                "PageDown",
                "Backspace",
                "A",
                "D",
                "Ctrl+Space",
                "Ctrl+Backspace",
            ] {
                assert_eq!(
                    bindings.resolve(
                        key.parse::<KeySequence>()
                            .expect("valid test binding")
                            .strokes(),
                        context
                    ),
                    ShortcutMatch::None
                );
            }
        }
    }

    #[test]
    fn image_binding_migration_preserves_custom_replacements_and_round_trips() {
        let old = "previous_image = Left\nnext_image = Right\ntoggle_reading_axis = R\nreverse_reading_order = H\n";
        for header in ["", MULTI_BINDING_HEADER, FRAME_BINDING_HEADER] {
            assert_eq!(
                parse(&format!("{header}\n{old}"), defaults()).expect("valid test binding"),
                defaults()
            );
        }
        let current = parse(&format!("{IMAGE_BINDING_HEADER}\n{old}"), defaults())
            .expect("valid test binding");
        for command in [
            CommandId::PreviousImage,
            CommandId::NextImage,
            CommandId::ToggleReadingAxis,
            CommandId::ReverseReadingOrder,
        ] {
            assert_eq!(
                current.all(command).len(),
                1,
                "explicit current-format single binding"
            );
        }
        let custom = parse("previous_image = Q\nnext_image = Ctrl+K D\ntoggle_reading_axis = Ctrl+K L\nreverse_reading_order = Z\n", defaults()).expect("valid test binding");
        assert_eq!(custom.all(CommandId::NextImage).len(), 1);
        assert_eq!(
            custom
                .get(CommandId::NextImage)
                .expect("valid test binding")
                .to_string(),
            "Ctrl+K D"
        );
        let multiple = parse(
            &format!("{FRAME_BINDING_HEADER}\nnext_image = Right | Q\n"),
            defaults(),
        )
        .expect("valid test binding");
        assert_eq!(multiple.all(CommandId::NextImage).len(), 2);
        for bindings in [defaults(), current, custom, multiple] {
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("valid test binding"),
                bindings
            );
        }
    }

    #[test]
    fn implicit_image_jumps_and_aliases_do_not_shadow_custom_primary_keys_or_prefixes() {
        let context = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        for (key, command) in [
            ("Ctrl+3", "toggle_folder_view"),
            ("Ctrl+Shift+2", "apply_crop"),
            ("Ctrl+5", "undo"),
            ("Ctrl+Space", "toggle_command_palette"),
            ("PageDown", "flip_vertical"),
            ("A", "rotate_clockwise"),
        ] {
            for suffix in ["", " F"] {
                let bindings = parse(&format!("{command} = {key}{suffix}\n"), defaults())
                    .expect("valid test binding");
                let sequence = key.parse::<KeySequence>().expect("valid test binding");
                let expected = if suffix.is_empty() {
                    ShortcutMatch::Command(command.parse().expect("valid test binding"))
                } else {
                    ShortcutMatch::Prefix
                };
                assert_eq!(
                    bindings.resolve(sequence.strokes(), context),
                    expected,
                    "{key}{suffix}"
                );
                assert_eq!(
                    parse(&serialize(&bindings), defaults()).expect("valid test binding"),
                    bindings
                );
                assert_eq!(
                    bindings.resolve(
                        "Ctrl+0"
                            .parse::<KeySequence>()
                            .expect("valid test binding")
                            .strokes(),
                        context
                    ),
                    ShortcutMatch::Command(CommandId::JumpImagesForward10)
                );
            }
        }
        let custom = parse("rate_up = Ctrl+3\n", defaults()).expect("valid test binding");
        assert_eq!(
            custom.resolve(
                "Ctrl+3"
                    .parse::<KeySequence>()
                    .expect("valid test binding")
                    .strokes(),
                context
            ),
            ShortcutMatch::Command(CommandId::JumpImagesForward3),
            "playable-only bindings do not disable image jumps"
        );
        let explicit = parse(
            "toggle_folder_view = Ctrl+3 F\njump_images_forward_3 = Ctrl+3\n",
            defaults(),
        )
        .expect("valid test binding");
        assert_eq!(
            explicit.resolve(
                "Ctrl+3"
                    .parse::<KeySequence>()
                    .expect("valid test binding")
                    .strokes(),
                context
            ),
            ShortcutMatch::Command(CommandId::JumpImagesForward3),
            "explicit conflicts keep existing primary-exact priority"
        );
    }

    #[test]
    fn frame_bindings_migrate_old_speed_defaults_but_preserve_custom_settings() {
        for header in ["", MULTI_BINDING_HEADER] {
            let text = format!("{header}\nrate_down = ,\nrate_up = .\n");
            assert_eq!(
                parse(&text, defaults()).expect("old speed defaults"),
                defaults()
            );
        }
        let video = CommandContext {
            media_kind: Some(MediaKind::Video),
            ..Default::default()
        };
        for (key, command) in [
            (",", CommandId::PreviousVideoFrame),
            (".", CommandId::NextVideoFrame),
            ("Ctrl+,", CommandId::RateDown),
            ("Ctrl+.", CommandId::RateUp),
        ] {
            let sequence = key.parse::<KeySequence>().expect("key");
            assert_eq!(
                defaults().resolve(sequence.strokes(), video),
                ShortcutMatch::Command(command)
            );
        }
        for kind in [None, Some(MediaKind::Image)] {
            let context = CommandContext {
                media_kind: kind,
                ..Default::default()
            };
            for key in [",", "."] {
                assert_eq!(
                    defaults().resolve(key.parse::<KeySequence>().expect("key").strokes(), context),
                    ShortcutMatch::None
                );
            }
        }
        for text in [
            format!("{FRAME_BINDING_HEADER}\nrate_down = ,\n"),
            format!("{MULTI_BINDING_HEADER}\nrate_down = , | Ctrl+Q\n"),
        ] {
            let custom = parse(&text, defaults()).expect("custom comma");
            assert_eq!(
                custom.resolve(",".parse::<KeySequence>().expect("key").strokes(), video),
                ShortcutMatch::Command(CommandId::RateDown)
            );
            assert_eq!(
                parse(&serialize(&custom), defaults()).expect("round trip"),
                custom
            );
        }
        let custom = parse("rate_down = Q\nrate_up = W\n", defaults()).expect("custom speed");
        assert_eq!(
            custom
                .get(CommandId::RateDown)
                .expect("binding")
                .to_string(),
            "Q"
        );
        assert_eq!(
            custom.get(CommandId::RateUp).expect("binding").to_string(),
            "W"
        );
        let mut custom = defaults();
        custom.set(
            CommandId::PreviousVideoFrame,
            ", F".parse().expect("custom prefix"),
        );
        assert_eq!(
            custom.resolve(",".parse::<KeySequence>().expect("key").strokes(), video),
            ShortcutMatch::Prefix
        );
    }

    #[test]
    fn transport_alternatives_respect_context_main_bindings_and_prefixes() {
        let mut bindings = defaults();
        let resolve = |bindings: &ShortcutBindings, key: &str, kind, timeline_open| {
            bindings.resolve(
                key.parse::<KeySequence>().expect("key").strokes(),
                CommandContext {
                    media_kind: kind,
                    timeline_open,
                    ..Default::default()
                },
            )
        };
        for kind in [Some(MediaKind::Video), Some(MediaKind::Audio)] {
            for timeline in [false, true] {
                for (key, command) in [
                    ("Left", CommandId::SeekBackward),
                    ("J", CommandId::SeekBackward),
                    ("Space", CommandId::TogglePause),
                    ("K", CommandId::TogglePause),
                    ("Right", CommandId::SeekForward),
                    (
                        "L",
                        if kind == Some(MediaKind::Video) && timeline {
                            CommandId::RotateCounterclockwise
                        } else {
                            CommandId::SeekForward
                        },
                    ),
                ] {
                    assert_eq!(
                        resolve(&bindings, key, kind, timeline),
                        ShortcutMatch::Command(command),
                        "{key} {kind:?} {timeline}"
                    );
                }
            }
        }
        for kind in [None, Some(MediaKind::Image)] {
            for key in ["J", "K"] {
                assert_eq!(resolve(&bindings, key, kind, false), ShortcutMatch::None);
            }
        }
        assert_eq!(
            resolve(&bindings, "L", Some(MediaKind::Image), false),
            ShortcutMatch::Command(CommandId::RotateCounterclockwise)
        );
        let video = CommandContext {
            media_kind: Some(MediaKind::Video),
            ..Default::default()
        };
        assert_eq!(bindings.label(CommandId::SeekForward, video), "Right / L");
        assert_eq!(
            bindings.label(
                CommandId::SeekForward,
                CommandContext {
                    timeline_open: true,
                    ..video
                }
            ),
            "Right"
        );
        bindings.set(
            CommandId::ToggleFolderView,
            "K F".parse().expect("custom prefix"),
        );
        assert_eq!(
            resolve(&bindings, "K", video.media_kind, false),
            ShortcutMatch::Prefix
        );
        assert_eq!(
            resolve(&bindings, "K F", video.media_kind, false),
            ShortcutMatch::Command(CommandId::ToggleFolderView)
        );
        bindings.set(
            CommandId::ToggleFolderView,
            "J".parse().expect("custom key"),
        );
        assert_eq!(
            resolve(&bindings, "J", video.media_kind, false),
            ShortcutMatch::Command(CommandId::ToggleFolderView)
        );
        bindings.set(CommandId::TogglePause, "P".parse().expect("replacement"));
        assert_eq!(
            resolve(&bindings, "K", video.media_kind, false),
            ShortcutMatch::None
        );
        assert_eq!(
            resolve(&bindings, "P", video.media_kind, false),
            ShortcutMatch::Command(CommandId::TogglePause)
        );
    }

    #[test]
    fn audio_step_keys_are_explicit_in_context_and_preserve_custom_speed_bindings() {
        let audio = CommandContext {
            media_kind: Some(MediaKind::Audio),
            ..Default::default()
        };
        for (key, command) in [
            (",", CommandId::StepAudioBackward),
            (".", CommandId::StepAudioForward),
        ] {
            let sequence = key.parse::<KeySequence>().expect("key");
            for timeline_open in [false, true] {
                assert_eq!(
                    defaults().resolve(
                        sequence.strokes(),
                        CommandContext {
                            timeline_open,
                            ..audio
                        }
                    ),
                    ShortcutMatch::Command(command)
                );
            }
        }
        let custom = parse("step_audio_forward = Ctrl+K F\n", defaults()).expect("custom");
        assert_eq!(
            custom.resolve(".".parse::<KeySequence>().expect("key").strokes(), audio),
            ShortcutMatch::None
        );
        assert_eq!(
            custom.resolve(
                "Ctrl+K F".parse::<KeySequence>().expect("key").strokes(),
                audio
            ),
            ShortcutMatch::Command(CommandId::StepAudioForward)
        );
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("round trip"),
            custom
        );
        let custom = parse(
            &format!("{FRAME_BINDING_HEADER}\nrate_down = ,\n"),
            defaults(),
        )
        .expect("custom speed");
        assert_eq!(
            custom.resolve(",".parse::<KeySequence>().expect("key").strokes(), audio),
            ShortcutMatch::Command(CommandId::RateDown)
        );
    }

    #[test]
    fn alternate_configuration_migrates_only_unchanged_defaults_and_round_trips() {
        let legacy = "seek_backward = Left\nseek_forward = Right\ntoggle_pause = Space\n";
        assert_eq!(parse(legacy, defaults()).expect("old defaults"), defaults());
        let custom = parse("seek_forward = N\ntoggle_pause = P\n", defaults()).expect("old custom");
        assert_eq!(custom.all(CommandId::SeekForward).len(), 1);
        assert_eq!(custom.all(CommandId::TogglePause).len(), 1);
        let single = parse(
            &format!("{MULTI_BINDING_HEADER}\nseek_forward = Right\n"),
            defaults(),
        )
        .expect("explicit single");
        assert_eq!(single.all(CommandId::SeekForward).len(), 1);
        let multiple = parse(&format!("{MULTI_BINDING_HEADER}\nseek_forward = Right | Ctrl+K L | L\ntoggle_pause = K | Space\n"), defaults()).expect("alternatives");
        assert_eq!(
            parse(&serialize(&multiple), defaults()).expect("round trip"),
            multiple
        );
        assert_eq!(
            parse(&serialize(&defaults()), defaults()).expect("default round trip"),
            defaults()
        );
        let duplicate = parse("seek_forward = N\nseek_forward = Right\n", defaults())
            .expect("last declaration wins");
        assert_eq!(
            duplicate.all(CommandId::SeekForward),
            defaults().all(CommandId::SeekForward)
        );
        for invalid in [
            "seek_forward = Right |",
            "toggle_pause = | K",
            "seek_forward = Right || L",
        ] {
            assert!(parse(&format!("{MULTI_BINDING_HEADER}\n{invalid}"), defaults()).is_err());
        }
        for legacy in [
            "toggle_pause = |",
            "toggle_pause = Ctrl+|",
            "toggle_pause = Ctrl+| P",
            "toggle_pause = J | L",
        ] {
            let pipe = parse(legacy, defaults()).expect("legacy pipe key");
            assert!(serialize(&pipe).contains("Pipe"));
            assert_eq!(
                parse(&serialize(&pipe), defaults()).expect("pipe round trip"),
                pipe
            );
        }
    }

    #[test]
    fn reopening_is_available_from_welcome_and_uses_custom_bindings() {
        let mut bindings = defaults();
        let sequence = "Ctrl+Shift+T".parse::<KeySequence>().expect("reopen key");
        for media_kind in [
            None,
            Some(MediaKind::Image),
            Some(MediaKind::Video),
            Some(MediaKind::Audio),
        ] {
            assert_eq!(
                bindings.resolve(
                    sequence.strokes(),
                    CommandContext {
                        media_kind,
                        ..Default::default()
                    }
                ),
                ShortcutMatch::Command(CommandId::ReopenClosedTab)
            );
        }
        bindings.set(
            CommandId::ReopenClosedTab,
            "Ctrl+K Ctrl+T".parse().expect("custom prefix"),
        );
        assert_eq!(
            bindings.resolve(sequence.strokes(), CommandContext::default()),
            ShortcutMatch::None
        );
        let sequence = "Ctrl+K Ctrl+T".parse::<KeySequence>().expect("custom key");
        assert_eq!(
            bindings.resolve(sequence.strokes(), CommandContext::default()),
            ShortcutMatch::Command(CommandId::ReopenClosedTab)
        );
    }

    #[test]
    fn cover_is_visual_context_only_and_uses_customizable_bindings() {
        let mut bindings = defaults();
        let key = "Shift+C".parse::<KeySequence>().expect("cover key");
        for (kind, reading, enabled) in [
            (Some(MediaKind::Image), false, true),
            (Some(MediaKind::Image), true, true),
            (Some(MediaKind::Video), false, true),
            (Some(MediaKind::Audio), false, false),
            (None, false, false),
        ] {
            assert_eq!(
                bindings.resolve(
                    key.strokes(),
                    CommandContext {
                        media_kind: kind,
                        reading_mode: reading,
                        ..Default::default()
                    }
                ),
                if enabled {
                    ShortcutMatch::Command(CommandId::CoverWindow)
                } else {
                    ShortcutMatch::None
                }
            );
        }
        let context = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        let custom = "Ctrl+K C".parse::<KeySequence>().expect("custom cover");
        bindings.set(CommandId::CoverWindow, custom.clone());
        assert_eq!(
            bindings.resolve(key.strokes(), context),
            ShortcutMatch::None
        );
        assert_eq!(
            bindings.resolve(custom.strokes(), context),
            ShortcutMatch::Command(CommandId::CoverWindow)
        );
        assert_eq!(
            parse(&serialize(&bindings), defaults()).expect("round trip"),
            bindings
        );
    }

    #[test]
    fn window_zoom_preserves_existing_alt_digit_shortcuts_and_prefixes() {
        let bindings = parse(
            "# towavue shortcuts v20\nopen_file = Alt+1 | Alt+5 X\n",
            defaults(),
        )
        .expect("custom Alt bindings");
        assert!(bindings.get(CommandId::WindowZoom25).is_none());
        assert!(bindings.get(CommandId::FitWindowToZoom).is_none());
        assert!(bindings.get(CommandId::WindowZoom50).is_some());
        assert_eq!(
            parse(&serialize(&bindings), defaults()).expect("binding round trip"),
            bindings
        );
    }

    #[test]
    fn video_zoom_keys_work_without_timeline_and_preserve_custom_bindings() {
        let mut bindings = defaults();
        for (command, key) in [
            (CommandId::ZoomIn, "Plus"),
            (CommandId::ZoomOut, "Minus"),
            (CommandId::ActualSize, "Ctrl+H"),
            (CommandId::WindowZoom25, "Alt+1"),
            (CommandId::WindowZoom50, "Alt+2"),
            (CommandId::WindowZoom100, "Alt+3"),
            (CommandId::WindowZoom200, "Alt+4"),
            (CommandId::FitWindowToZoom, "Alt+5"),
            (CommandId::FitToWindow, "Shift+W"),
            (CommandId::CoverWindow, "Shift+C"),
        ] {
            let key = key.parse::<KeySequence>().expect("key");
            for (kind, timeline, enabled) in [
                (MediaKind::Video, true, true),
                (MediaKind::Video, false, true),
                (MediaKind::Image, false, true),
                (MediaKind::Audio, true, false),
            ] {
                let context = CommandContext {
                    media_kind: Some(kind),
                    timeline_open: timeline,
                    ..Default::default()
                };
                assert_eq!(
                    bindings.resolve(key.strokes(), context),
                    if enabled {
                        ShortcutMatch::Command(command)
                    } else {
                        ShortcutMatch::None
                    },
                    "{command:?}/{kind:?}/{timeline}"
                );
            }
            let custom = "Ctrl+K Z".parse::<KeySequence>().expect("custom prefix");
            bindings.set(command, custom.clone());
            let context = CommandContext {
                media_kind: Some(MediaKind::Video),
                timeline_open: false,
                ..Default::default()
            };
            assert_eq!(
                bindings.resolve(key.strokes(), context),
                ShortcutMatch::None
            );
            assert_eq!(
                bindings.resolve(custom.strokes(), context),
                ShortcutMatch::Command(command)
            );
            bindings = defaults();
        }
    }

    #[test]
    fn first_reading_page_shortcuts_are_contextual_and_customizable() {
        let mut bindings = defaults();
        for (command, key) in [
            (CommandId::IncreaseReadingFirstPage, "Ctrl+Shift+Right"),
            (CommandId::DecreaseReadingFirstPage, "Ctrl+Shift+Left"),
        ] {
            let key = key.parse::<KeySequence>().expect("default");
            for kind in [
                None,
                Some(MediaKind::Image),
                Some(MediaKind::Video),
                Some(MediaKind::Audio),
            ] {
                for reading_mode in [false, true] {
                    let context = CommandContext {
                        media_kind: kind,
                        reading_mode,
                        ..Default::default()
                    };
                    assert_eq!(
                        bindings.resolve(key.strokes(), context),
                        if kind == Some(MediaKind::Image) && reading_mode {
                            ShortcutMatch::Command(command)
                        } else {
                            ShortcutMatch::None
                        }
                    );
                }
            }
            let custom = "Ctrl+K Y".parse::<KeySequence>().expect("custom");
            bindings.set(command, custom.clone());
            let context = CommandContext {
                media_kind: Some(MediaKind::Image),
                reading_mode: true,
                ..Default::default()
            };
            assert_eq!(
                bindings.resolve(key.strokes(), context),
                ShortcutMatch::None
            );
            assert_eq!(
                bindings.resolve(custom.strokes(), context),
                ShortcutMatch::Command(command)
            );
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("round trip"),
                bindings
            );
            bindings = defaults();
            bindings.set(CommandId::NextImage, key.clone());
            assert_eq!(
                bindings.resolve(key.strokes(), context),
                ShortcutMatch::Command(CommandId::NextImage),
                "existing custom commands retain priority over new defaults"
            );
            bindings = defaults();
        }
        assert_eq!(
            parse("# existing settings\n", defaults()).expect("old file"),
            defaults()
        );
    }

    #[test]
    fn select_all_supports_time_selection_and_keeps_custom_bindings() {
        let mut bindings = defaults();
        let select = "Ctrl+A".parse::<KeySequence>().expect("select all");
        for (kind, reading, enabled) in [
            (Some(MediaKind::Image), false, true),
            (Some(MediaKind::Video), false, true),
            (Some(MediaKind::Audio), false, true),
            (Some(MediaKind::Image), true, false),
            (None, false, false),
        ] {
            assert_eq!(
                bindings.resolve(
                    select.strokes(),
                    CommandContext {
                        media_kind: kind,
                        reading_mode: reading,
                        timeline_open: true,
                        ..Default::default()
                    }
                ),
                if enabled {
                    ShortcutMatch::Command(CommandId::SelectAll)
                } else {
                    ShortcutMatch::None
                }
            );
        }
        bindings.set(
            CommandId::SelectAll,
            "Ctrl+K A".parse().expect("custom selection"),
        );
        let context = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        assert_eq!(
            bindings.resolve(select.strokes(), context),
            ShortcutMatch::None
        );
        assert_eq!(
            bindings.resolve(
                "Ctrl+K A"
                    .parse::<KeySequence>()
                    .expect("custom selection")
                    .strokes(),
                context
            ),
            ShortcutMatch::Command(CommandId::SelectAll)
        );
    }

    #[test]
    fn delete_and_keep_time_require_a_visible_selected_timeline_and_preserve_visual_crop() {
        let bindings = defaults();
        for kind in [MediaKind::Image, MediaKind::Video, MediaKind::Audio] {
            for timeline_open in [false, true] {
                for has_time_selection in [false, true] {
                    let context = CommandContext {
                        media_kind: Some(kind),
                        timeline_open,
                        has_time_selection,
                        ..Default::default()
                    };
                    let enabled = kind != MediaKind::Image && timeline_open && has_time_selection;
                    assert_eq!(
                        bindings.resolve(
                            "Shift+Space"
                                .parse::<KeySequence>()
                                .expect("selection play")
                                .strokes(),
                            context
                        ),
                        if enabled {
                            ShortcutMatch::Command(CommandId::PlayTimeSelection)
                        } else if kind == MediaKind::Image {
                            ShortcutMatch::Command(CommandId::PreviousImage)
                        } else {
                            ShortcutMatch::None
                        }
                    );
                    assert_eq!(
                        bindings.resolve(
                            "Delete".parse::<KeySequence>().expect("delete").strokes(),
                            context
                        ),
                        if enabled {
                            ShortcutMatch::Command(CommandId::DeleteTimeSelection)
                        } else if !timeline_open {
                            ShortcutMatch::Command(CommandId::DeleteFile)
                        } else {
                            ShortcutMatch::None
                        }
                    );
                    if enabled {
                        assert_eq!(
                            bindings.resolve(
                                "Ctrl+Y".parse::<KeySequence>().expect("keep").strokes(),
                                context
                            ),
                            ShortcutMatch::Command(CommandId::KeepTimeSelection)
                        );
                    } else if kind == MediaKind::Video && !timeline_open {
                        assert_eq!(
                            bindings.resolve(
                                "Ctrl+Y".parse::<KeySequence>().expect("crop").strokes(),
                                context
                            ),
                            ShortcutMatch::None
                        );
                    } else if kind == MediaKind::Video && !has_time_selection {
                        assert_eq!(
                            bindings.resolve(
                                "Ctrl+Y"
                                    .parse::<KeySequence>()
                                    .expect("visual crop")
                                    .strokes(),
                                context
                            ),
                            ShortcutMatch::Command(CommandId::ApplyCrop)
                        );
                    }
                }
            }
        }
        assert_eq!(
            "Del".parse::<KeySequence>().expect("alias").to_string(),
            "Delete"
        );
    }

    #[test]
    fn image_boundary_shortcuts_round_trip_and_preserve_custom_bindings() {
        let bindings = parse("toggle_pause = P\n", defaults()).expect("old configuration");
        for (key, command) in [
            ("Home", CommandId::FirstImage),
            ("End", CommandId::LastImage),
        ] {
            let sequence: KeySequence = key.parse().expect("boundary key");
            assert_eq!(sequence.to_string(), key);
            assert_eq!(command.as_str().parse(), Ok(command));
            for reading_mode in [false, true] {
                for media_kind in [
                    None,
                    Some(MediaKind::Image),
                    Some(MediaKind::Video),
                    Some(MediaKind::Audio),
                ] {
                    let context = CommandContext {
                        media_kind,
                        reading_mode,
                        ..Default::default()
                    };
                    assert_eq!(
                        bindings.resolve(sequence.strokes(), context),
                        if media_kind == Some(MediaKind::Image) {
                            ShortcutMatch::Command(command)
                        } else {
                            ShortcutMatch::None
                        }
                    );
                }
            }
        }
        let bindings = parse(
            "first_image = Ctrl+K Home\nlast_image = Ctrl+End\n",
            defaults(),
        )
        .expect("custom boundaries");
        let restored = parse(&serialize(&bindings), defaults()).expect("round trip");
        let context = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        for (key, expected) in [
            ("Home", ShortcutMatch::None),
            ("End", ShortcutMatch::None),
            ("Ctrl+K Home", ShortcutMatch::Command(CommandId::FirstImage)),
            ("Ctrl+End", ShortcutMatch::Command(CommandId::LastImage)),
        ] {
            let sequence: KeySequence = key.parse().expect("custom key");
            assert_eq!(restored.resolve(sequence.strokes(), context), expected);
        }
    }

    #[test]
    fn duplicate_and_long_seek_defaults_yield_to_explicit_keys_and_prefixes() {
        let video = CommandContext {
            media_kind: Some(MediaKind::Video),
            ..Default::default()
        };
        for (key, command) in [
            ("Ctrl+D", CommandId::DuplicateTab),
            ("Shift+Left", CommandId::SeekBackwardLarge),
            ("Shift+Right", CommandId::SeekForwardLarge),
        ] {
            let sequence: KeySequence = key.parse().expect("new default");
            assert_eq!(
                defaults().resolve(sequence.strokes(), video),
                ShortcutMatch::Command(command)
            );
            for suffix in ["", " X"] {
                let custom = parse(&format!("open_file = {key}{suffix}"), defaults())
                    .expect("existing binding");
                assert!(custom.all(command).is_empty());
            }
        }
    }

    #[test]
    fn arrow_defaults_navigate_images_and_seek_playable_media() {
        let bindings = parse("toggle_pause = P\n", defaults()).expect("old configuration");
        for reading_mode in [false, true] {
            for (media_kind, commands) in [
                (None, [None, None]),
                (
                    Some(MediaKind::Image),
                    if reading_mode {
                        [Some(CommandId::ReadingLeft), Some(CommandId::ReadingRight)]
                    } else {
                        [Some(CommandId::PreviousImage), Some(CommandId::NextImage)]
                    },
                ),
                (
                    Some(MediaKind::Video),
                    [Some(CommandId::SeekBackward), Some(CommandId::SeekForward)],
                ),
                (
                    Some(MediaKind::Audio),
                    [Some(CommandId::SeekBackward), Some(CommandId::SeekForward)],
                ),
            ] {
                let context = CommandContext {
                    media_kind,
                    reading_mode,
                    ..CommandContext::default()
                };
                for (key, command) in ["Left", "Right"].into_iter().zip(commands) {
                    let sequence: KeySequence = key.parse().expect("arrow key");
                    assert_eq!(
                        bindings.resolve(sequence.strokes(), context),
                        command.map_or(ShortcutMatch::None, ShortcutMatch::Command),
                        "{key} in {context:?}"
                    );
                }
                if media_kind.is_some() {
                    for (key, command) in [
                        ("Ctrl+Left", CommandId::PreviousSameKind),
                        ("Ctrl+Right", CommandId::NextSameKind),
                    ] {
                        let sequence: KeySequence = key.parse().expect("modified arrow");
                        assert_eq!(
                            bindings.resolve(sequence.strokes(), context),
                            ShortcutMatch::Command(command)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn image_arrows_are_configurable_and_preserve_existing_custom_bindings() {
        let context = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..CommandContext::default()
        };
        let custom = parse("previous_image = Ctrl+K A\nnext_image = D\n", defaults())
            .expect("custom image bindings");
        for key in ["Left", "Right"] {
            let sequence: KeySequence = key.parse().expect("arrow key");
            assert_eq!(
                custom.resolve(sequence.strokes(), context),
                ShortcutMatch::None
            );
        }
        for (key, expected) in [
            ("Ctrl+K", ShortcutMatch::Prefix),
            ("Ctrl+K A", ShortcutMatch::Command(CommandId::PreviousImage)),
            ("D", ShortcutMatch::Command(CommandId::NextImage)),
        ] {
            let sequence: KeySequence = key.parse().expect("custom key");
            assert_eq!(custom.resolve(sequence.strokes(), context), expected);
        }
        let existing = parse("flip_vertical = Right\n", defaults()).expect("existing custom key");
        let right: KeySequence = "Right".parse().expect("right key");
        assert_eq!(
            existing.resolve(right.strokes(), context),
            ShortcutMatch::Command(CommandId::FlipVertical)
        );
    }

    #[test]
    fn generated_defaults_can_be_loaded_again_without_changing_any_binding() {
        let bindings = defaults();
        let reloaded = parse(&serialize(&bindings), defaults()).expect("reload generated defaults");
        for (command, sequence) in bindings.iter() {
            assert_eq!(reloaded.get(command), Some(sequence));
        }
        let legacy = serialize(&bindings).replace("zoom_in = Plus", "zoom_in = +");
        let reloaded = parse(&legacy, defaults()).expect("reload old generated configuration");
        assert_eq!(
            reloaded.get(CommandId::ZoomIn),
            bindings.get(CommandId::ZoomIn)
        );
    }

    #[test]
    fn delete_default_yields_to_explicit_keys_but_coexists_with_timeline_delete() {
        for key in ["Delete", "Delete X"] {
            let bindings = parse(
                &format!("{CURRENT_BINDING_HEADER}\nopen_file = {key}\n"),
                defaults(),
            )
            .expect("existing key");
            assert!(bindings.get(CommandId::DeleteFile).is_none());
        }
        let bindings = parse(
            &format!("{CURRENT_BINDING_HEADER}\ndelete_time_selection = Delete\n"),
            defaults(),
        )
        .expect("disjoint timeline key");
        assert!(bindings.get(CommandId::DeleteFile).is_some());
        let removed = parse(
            &format!("{CURRENT_BINDING_HEADER}\ndelete_file =\n"),
            defaults(),
        )
        .expect("explicit removal");
        assert!(removed.get(CommandId::DeleteFile).is_none());
    }

    #[test]
    fn relocation_defaults_preserve_explicit_bindings_and_existing_prefixes() {
        for (command, key) in [(CommandId::RenameFile, "F2"), (CommandId::MoveFile, "F7")] {
            assert_eq!(defaults().get(command).expect("default").to_string(), key);
            for value in [key.to_owned(), format!("{key} X")] {
                let bindings = parse(
                    &format!("{CURRENT_BINDING_HEADER}\nopen_file = {value}\n"),
                    defaults(),
                )
                .expect("custom prefix");
                assert!(bindings.get(command).is_none());
                assert_eq!(
                    bindings
                        .get(CommandId::OpenFile)
                        .expect("custom binding")
                        .to_string(),
                    value
                );
            }
            let removed = parse(
                &format!("{CURRENT_BINDING_HEADER}\n{} =\n", command.as_str()),
                defaults(),
            )
            .expect("explicit removal");
            assert!(removed.get(command).is_none());
            assert_eq!(
                parse(&serialize(&removed), defaults()).expect("round trip"),
                removed
            );
        }
    }

    #[test]
    fn zoom_equals_migrates_only_old_defaults_and_preserves_custom_keys_and_prefixes() {
        let keys = |bindings: &ShortcutBindings| {
            bindings
                .all(CommandId::ZoomIn)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&defaults()), ["Plus", "="]);
        for header in [
            "",
            MULTI_BINDING_HEADER,
            RECENT_FOLDER_BINDING_HEADER,
            EDITOR_BINDING_HEADER,
        ] {
            let migrated =
                parse(&format!("{header}\nzoom_in = Plus\n"), defaults()).expect("old default");
            assert_eq!(keys(&migrated), ["Plus", "="]);
            assert_eq!(
                parse(&serialize(&migrated), defaults()).expect("round trip"),
                migrated
            );
            for custom in ["=", "= X"] {
                for zoom in ["", "zoom_in = Plus\n"] {
                    let bindings = parse(
                        &format!("{header}\n{zoom}open_file = {custom}\n"),
                        defaults(),
                    )
                    .expect("custom prefix");
                    assert_eq!(keys(&bindings), ["Plus"]);
                    assert_eq!(
                        bindings
                            .get(CommandId::OpenFile)
                            .expect("custom key")
                            .to_string(),
                        custom
                    );
                }
            }
        }
        for header in [EDITOR_BINDING_HEADER, CURRENT_BINDING_HEADER] {
            for custom in ["", "=", "Ctrl+Z", "Plus | Ctrl+Q"] {
                let bindings = parse(&format!("{header}\nzoom_in = {custom}\n"), defaults())
                    .expect("custom zoom");
                let expected: Vec<_> = custom.split(" | ").filter(|key| !key.is_empty()).collect();
                assert_eq!(keys(&bindings), expected);
                assert_eq!(
                    parse(&serialize(&bindings), defaults()).expect("round trip"),
                    bindings
                );
            }
        }
        let explicit = parse(
            &format!("{CURRENT_BINDING_HEADER}\nzoom_in = Plus\n"),
            defaults(),
        )
        .expect("removed alternative");
        assert_eq!(keys(&explicit), ["Plus"]);
    }

    #[test]
    fn recent_folder_default_migrates_without_overwriting_custom_keys_or_prefixes() {
        let command = CommandId::OpenRecentFolder;
        for header in [
            "",
            MULTI_BINDING_HEADER,
            FRAME_BINDING_HEADER,
            IMAGE_BINDING_HEADER,
            FULLSCREEN_BINDING_HEADER,
            READING_BINDING_HEADER,
        ] {
            let bindings = parse(
                &format!("{header}\nopen_recent_folder = Ctrl+Alt+O\n"),
                defaults(),
            )
            .expect("old generated default");
            assert_eq!(
                bindings.get(command).expect("new default").to_string(),
                "Ctrl+Shift+F"
            );
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("round trip"),
                bindings
            );
        }
        for custom in ["Ctrl+Shift+F", "Ctrl+Shift+F X"] {
            let bindings = parse(&format!("{READING_BINDING_HEADER}\nopen_recent_folder = Ctrl+Alt+O\nopen_file = {custom}\n"), defaults()).expect("custom conflict");
            assert_eq!(
                bindings
                    .get(command)
                    .expect("retained legacy key")
                    .to_string(),
                "Ctrl+Alt+O"
            );
            assert_eq!(
                bindings
                    .get(CommandId::OpenFile)
                    .expect("custom key")
                    .to_string(),
                custom
            );
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("round trip"),
                bindings
            );
        }
        for (header, configured) in [
            (READING_BINDING_HEADER, "Ctrl+K O"),
            (READING_BINDING_HEADER, "Ctrl+Alt+O | Ctrl+Q"),
            (RECENT_FOLDER_BINDING_HEADER, "Ctrl+Alt+O"),
        ] {
            let bindings = parse(
                &format!("{header}\nopen_recent_folder = {configured}\n"),
                defaults(),
            )
            .expect("explicit binding");
            assert_eq!(
                bindings
                    .all(command)
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                configured.split(" | ").collect::<Vec<_>>()
            );
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("round trip"),
                bindings
            );
        }
    }

    #[test]
    fn add_tab_defaults_migrate_without_claiming_custom_keys_or_prefixes() {
        let old = "# towavue shortcuts v19\ngo_to_file = Ctrl+P\nopen_gallery = Ctrl+T\n";
        let migrated = parse(old, defaults()).expect("previous defaults");
        assert_eq!(migrated, defaults());
        let occupied = parse(
            &format!("{old}open_file = Ctrl+E\nopen_folder = Ctrl+T X\n"),
            defaults(),
        )
        .expect("custom keys");
        assert!(occupied.all(CommandId::OpenGallery).is_empty());
        assert_eq!(
            occupied.all(CommandId::GoToFile),
            &defaults().all(CommandId::GoToFile)[..1]
        );
        for text in [
            old.replace("v19", "v20"),
            old.replace("Ctrl+T", "").replace("Ctrl+P", "Alt+Q"),
        ] {
            let custom = parse(&text, defaults()).expect("custom keys");
            assert_eq!(custom.all(CommandId::GoToFile).len(), 1);
            assert_eq!(
                custom.get(CommandId::OpenGallery).is_some(),
                text.contains("Ctrl+T")
            );
            assert_eq!(
                parse(&serialize(&custom), defaults()).expect("round trip"),
                custom
            );
        }
    }

    #[test]
    fn quick_open_defaults_do_not_shadow_existing_custom_keys_or_prefixes() {
        for (text, removed) in [
            ("open_file = Ctrl+P\n", CommandId::GoToFile),
            (
                "open_folder = Ctrl+Shift+F X\n",
                CommandId::OpenRecentFolder,
            ),
            ("toggle_audio_shuffle = Ctrl+P\n", CommandId::GoToFile),
        ] {
            let bindings = parse(text, defaults()).expect("existing custom binding");
            assert!(
                bindings
                    .all(removed)
                    .iter()
                    .all(|key| !text.contains(&key.to_string())),
                "do not shadow {text}"
            );
        }
        let bindings = defaults();
        for (keys, command) in [
            ("Ctrl+P", CommandId::GoToFile),
            ("Ctrl+T", CommandId::GoToFile),
            ("Ctrl+E", CommandId::OpenGallery),
            ("Ctrl+Shift+F", CommandId::OpenRecentFolder),
        ] {
            assert_eq!(
                bindings.resolve(
                    keys.parse::<KeySequence>().expect("key").strokes(),
                    CommandContext::default()
                ),
                ShortcutMatch::Command(command)
            );
        }
    }

    #[test]
    fn fullscreen_enter_migrates_only_implicit_bindings_and_preserves_custom_prefixes() {
        let keys = |bindings: &ShortcutBindings| {
            bindings
                .all(CommandId::ToggleFullscreen)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        for header in [
            "",
            MULTI_BINDING_HEADER,
            FRAME_BINDING_HEADER,
            IMAGE_BINDING_HEADER,
        ] {
            let bindings = parse(&format!("{header}\ntoggle_fullscreen = F11\n"), defaults())
                .expect("old defaults");
            assert_eq!(keys(&bindings), ["F11", "Enter"]);
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("round trip"),
                bindings
            );
        }
        for configured in ["F11", "Ctrl+K Enter", "F11 | Ctrl+Enter"] {
            let bindings = parse(
                &format!("# towavue shortcuts v5\ntoggle_fullscreen = {configured}\n"),
                defaults(),
            )
            .expect("explicit binding");
            assert_eq!(keys(&bindings), configured.split(" | ").collect::<Vec<_>>());
            assert_eq!(
                parse(&serialize(&bindings), defaults()).expect("round trip"),
                bindings
            );
        }
        for declaration in ["", "toggle_fullscreen = F11\n"] {
            for configured in ["Enter", "Enter F", "Ctrl+O | Enter F"] {
                let bindings = parse(
                    &format!("{IMAGE_BINDING_HEADER}\n{declaration}open_file = {configured}\n"),
                    defaults(),
                )
                .expect("custom Enter command");
                assert_eq!(keys(&bindings), ["F11"]);
                let enter: KeySequence = "Enter".parse().expect("Enter");
                assert_eq!(
                    bindings.resolve(enter.strokes(), CommandContext::default()),
                    if configured == "Enter" {
                        ShortcutMatch::Command(CommandId::OpenFile)
                    } else {
                        ShortcutMatch::Prefix
                    }
                );
                assert_eq!(
                    parse(&serialize(&bindings), defaults()).expect("round trip"),
                    bindings
                );
            }
        }
        for kind in [
            None,
            Some(MediaKind::Image),
            Some(MediaKind::Video),
            Some(MediaKind::Audio),
        ] {
            for key in ["F11", "Enter"] {
                assert_eq!(
                    defaults().resolve(
                        key.parse::<KeySequence>().expect("key").strokes(),
                        CommandContext {
                            media_kind: kind,
                            ..Default::default()
                        }
                    ),
                    ShortcutMatch::Command(CommandId::ToggleFullscreen)
                );
            }
        }
    }

    #[test]
    fn fullscreen_defaults_survive_old_configuration_and_can_be_overridden() {
        let bindings = parse("toggle_pause = P\n", defaults()).expect("old configuration");
        assert_eq!(
            bindings
                .get(CommandId::ToggleFullscreen)
                .expect("new default")
                .to_string(),
            "F11"
        );
        let custom =
            parse("toggle_fullscreen = Ctrl+K F11\n", defaults()).expect("fullscreen binding");
        let sequence = custom
            .get(CommandId::ToggleFullscreen)
            .expect("custom binding");
        assert_eq!(sequence.to_string(), "Ctrl+K F11");
        assert_eq!(
            custom.resolve(sequence.strokes(), towavue_core::CommandContext::default()),
            towavue_core::ShortcutMatch::Command(CommandId::ToggleFullscreen)
        );
    }

    #[test]
    fn custom_file_overrides_defaults_and_accepts_prefixes() {
        let bindings = parse(
            "toggle_pause = P\nreload_shortcuts = Ctrl+K Ctrl+R\n",
            defaults(),
        )
        .expect("parse shortcuts");

        assert_eq!(
            bindings
                .get(CommandId::TogglePause)
                .expect("pause binding")
                .to_string(),
            "P"
        );
        assert_eq!(
            bindings
                .get(CommandId::ReloadShortcuts)
                .expect("reload binding")
                .to_string(),
            "Ctrl+K Ctrl+R"
        );
    }

    #[test]
    fn resize_binding_is_image_only_and_custom_prefix_replaces_default() {
        use towavue_core::{CommandContext, MediaKind, ShortcutMatch};
        let bindings = defaults();
        let sequence = bindings
            .get(CommandId::ResizeImage)
            .expect("default resize");
        assert_eq!(sequence.to_string(), "Ctrl+R");
        let image = CommandContext {
            media_kind: Some(MediaKind::Image),
            ..Default::default()
        };
        assert_eq!(
            bindings.resolve(sequence.strokes(), image),
            ShortcutMatch::Command(CommandId::ResizeImage)
        );
        assert_eq!(
            bindings.resolve(
                sequence.strokes(),
                CommandContext {
                    media_kind: Some(MediaKind::Audio),
                    ..image
                }
            ),
            ShortcutMatch::Command(CommandId::CycleAudioRepeat)
        );
        for kind in [None, Some(MediaKind::Video)] {
            assert_eq!(
                bindings.resolve(
                    sequence.strokes(),
                    CommandContext {
                        media_kind: kind,
                        ..image
                    }
                ),
                ShortcutMatch::None
            );
        }
        assert_eq!(
            bindings.resolve(
                sequence.strokes(),
                CommandContext {
                    reading_mode: true,
                    ..image
                }
            ),
            ShortcutMatch::None
        );
        let custom = parse("resize_image = Ctrl+K R\n", defaults()).expect("custom resize");
        assert_eq!(
            custom.resolve(sequence.strokes(), image),
            ShortcutMatch::None
        );
        assert_eq!(
            custom.resolve(
                custom
                    .get(CommandId::ResizeImage)
                    .expect("prefix")
                    .strokes(),
                image
            ),
            ShortcutMatch::Command(CommandId::ResizeImage)
        );
    }

    #[test]
    fn portable_search_and_repeat_migrate_only_free_generated_keys() {
        for (header, old) in [
            (PORTABLE_BINDING_HEADER, "F3"),
            (SAME_KIND_BINDING_HEADER, "Ctrl+Alt+P"),
        ] {
            for (key, expected) in [
                (old, Some("Ctrl+Alt+P")),
                ("Ctrl+F9", Some("Ctrl+F9")),
                ("", None),
            ] {
                let text = format!("{header}\nsearch_everything = {key}\n");
                assert_eq!(
                    parse(&text, defaults())
                        .expect("valid previous configuration")
                        .get(CommandId::SearchEverything)
                        .map(ToString::to_string)
                        .as_deref(),
                    expected
                );
            }
            let text = format!("{CURRENT_BINDING_HEADER}\nsearch_everything = {old}\n");
            assert_eq!(
                parse(&text, defaults())
                    .expect("valid custom configuration")
                    .get(CommandId::SearchEverything)
                    .expect("explicit binding")
                    .to_string(),
                old
            );
        }
        for (header, extra, expected) in [
            (UNBOUND_SEARCH_HEADER, "", Some("Ctrl+Alt+P")),
            (UNBOUND_SEARCH_HEADER, "open_file = Ctrl+Alt+P", None),
            (CURRENT_BINDING_HEADER, "", None),
        ] {
            let text = format!("{header}\nsearch_everything =\n{extra}\n");
            let bindings = parse(&text, defaults()).expect("valid shortcut configuration");
            assert_eq!(
                bindings
                    .get(CommandId::SearchEverything)
                    .map(ToString::to_string)
                    .as_deref(),
                expected
            );
        }
        {
            let (command, old, new) = (CommandId::ToggleVideoRepeat, "Ctrl+Alt+R", "Shift+R");
            let text = format!("{SAME_KIND_BINDING_HEADER}\n{} = {old}\n", command.as_str());
            let keys = |s: &str| {
                parse(s, defaults())
                    .expect("valid shortcuts")
                    .get(command)
                    .map(ToString::to_string)
            };
            assert_eq!(keys(&text).as_deref(), Some(new));
            assert_eq!(
                keys(&format!("{text}open_file = {new}")).as_deref(),
                Some(old)
            );
            assert_eq!(
                keys(&text.replace(SAME_KIND_BINDING_HEADER, CURRENT_BINDING_HEADER)).as_deref(),
                Some(old)
            );
            assert!(keys(&text.replace(old, "")).is_none());
        }
    }

    #[test]
    fn video_repeat_is_contextual_and_keeps_existing_resize_and_custom_bindings() {
        let key = "Shift+R".parse::<KeySequence>().expect("repeat key");
        let bindings = parse("# existing settings\n", defaults()).expect("migrate");
        for kind in [
            None,
            Some(MediaKind::Image),
            Some(MediaKind::Audio),
            Some(MediaKind::Video),
        ] {
            for timeline_open in [false, true] {
                let context = CommandContext {
                    media_kind: kind,
                    timeline_open,
                    ..Default::default()
                };
                assert_eq!(
                    bindings.resolve(key.strokes(), context),
                    if kind == Some(MediaKind::Video) {
                        ShortcutMatch::Command(CommandId::ToggleVideoRepeat)
                    } else {
                        ShortcutMatch::None
                    }
                );
            }
        }
        let video = CommandContext {
            media_kind: Some(MediaKind::Video),
            timeline_open: true,
            ..Default::default()
        };
        let custom = parse("resize_video = Shift+R\n", defaults()).expect("existing custom key");
        assert_eq!(
            custom.resolve(key.strokes(), video),
            ShortcutMatch::Command(CommandId::ResizeVideo)
        );
        let custom = parse("toggle_video_repeat = Ctrl+K R\n", defaults()).expect("custom repeat");
        assert_eq!(custom.resolve(key.strokes(), video), ShortcutMatch::None);
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("round trip"),
            custom
        );
        assert_eq!(
            bindings.resolve(
                "Ctrl+R".parse::<KeySequence>().expect("resize").strokes(),
                video
            ),
            ShortcutMatch::Command(CommandId::ResizeVideo)
        );
    }

    #[test]
    fn video_resize_binding_is_timeline_only_and_preserves_custom_keys() {
        use towavue_core::{CommandContext, MediaKind, ShortcutMatch};
        let bindings = defaults();
        let sequence = bindings
            .get(CommandId::ResizeVideo)
            .expect("resize binding");
        assert_eq!(sequence.to_string(), "Ctrl+R");
        let video = CommandContext {
            media_kind: Some(MediaKind::Video),
            timeline_open: true,
            ..Default::default()
        };
        assert_eq!(
            bindings.resolve(sequence.strokes(), video),
            ShortcutMatch::Command(CommandId::ResizeVideo)
        );
        assert_eq!(
            bindings.resolve(
                sequence.strokes(),
                CommandContext {
                    timeline_open: false,
                    ..video
                }
            ),
            ShortcutMatch::None
        );
        let custom = parse("resize_video = Ctrl+K R\n", defaults()).expect("custom");
        assert_eq!(
            custom.resolve(sequence.strokes(), video),
            ShortcutMatch::None
        );
        assert_eq!(
            custom.resolve(
                custom
                    .get(CommandId::ResizeVideo)
                    .expect("custom key")
                    .strokes(),
                video
            ),
            ShortcutMatch::Command(CommandId::ResizeVideo)
        );
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("round trip"),
            custom
        );
        assert_eq!(
            custom.resolve(
                sequence.strokes(),
                CommandContext {
                    media_kind: Some(MediaKind::Image),
                    ..video
                }
            ),
            ShortcutMatch::Command(CommandId::ResizeImage)
        );
        assert_eq!(
            custom.resolve(
                sequence.strokes(),
                CommandContext {
                    media_kind: Some(MediaKind::Audio),
                    ..video
                }
            ),
            ShortcutMatch::Command(CommandId::CycleAudioRepeat)
        );
    }

    #[test]
    fn audio_export_command_is_video_only_customizable_and_uses_an_audio_filename() {
        use towavue_core::{CommandContext, KeySequence, MediaKind, ShortcutMatch};
        let bindings = defaults();
        assert!(
            bindings.get(CommandId::ExportAudio).is_none(),
            "no new default key conflict"
        );
        let custom = parse("export_audio = Ctrl+K A\n", bindings).expect("custom audio export");
        let sequence: KeySequence = "Ctrl+K A".parse().expect("sequence");
        for kind in [
            None,
            Some(MediaKind::Image),
            Some(MediaKind::Audio),
            Some(MediaKind::Video),
        ] {
            let context = CommandContext {
                media_kind: kind,
                ..Default::default()
            };
            let resolved = custom.resolve(sequence.strokes(), context);
            assert_eq!(
                resolved == ShortcutMatch::Command(CommandId::ExportAudio),
                kind == Some(MediaKind::Video)
            );
        }
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("round trip"),
            custom
        );
        assert_eq!(
            crate::export_audio_name(std::path::Path::new("動画.final.MKV")),
            "動画.final-audio.wav"
        );
    }

    #[test]
    fn audio_export_options_binding_round_trips_for_audio_and_both_video_contexts() {
        use towavue_core::{CommandContext, KeySequence, MediaKind, ShortcutMatch};
        assert!(defaults().get(CommandId::AudioExportOptions).is_none());
        let custom =
            parse("audio_export_options = Ctrl+K O\n", defaults()).expect("custom options key");
        let sequence: KeySequence = "Ctrl+K O".parse().expect("sequence");
        for kind in [
            None,
            Some(MediaKind::Image),
            Some(MediaKind::Audio),
            Some(MediaKind::Video),
        ] {
            for timeline_open in [false, true] {
                let context = CommandContext {
                    media_kind: kind,
                    timeline_open,
                    ..Default::default()
                };
                assert_eq!(
                    custom.resolve(sequence.strokes(), context)
                        == ShortcutMatch::Command(CommandId::AudioExportOptions),
                    matches!(kind, Some(MediaKind::Audio | MediaKind::Video))
                );
            }
        }
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("round trip"),
            custom
        );
    }

    #[test]
    fn metadata_options_custom_binding_round_trips_and_requires_media() {
        use towavue_core::{CommandContext, KeySequence, MediaKind, ShortcutMatch};
        assert!(defaults().get(CommandId::MetadataExportOptions).is_none());
        let custom = parse("metadata_export_options = Ctrl+K M\n", defaults()).expect("custom key");
        let sequence: KeySequence = "Ctrl+K M".parse().expect("sequence");
        for kind in [
            None,
            Some(MediaKind::Image),
            Some(MediaKind::Audio),
            Some(MediaKind::Video),
        ] {
            for timeline_open in [false, true] {
                let context = CommandContext {
                    media_kind: kind,
                    timeline_open,
                    ..Default::default()
                };
                assert_eq!(
                    custom.resolve(sequence.strokes(), context)
                        == ShortcutMatch::Command(CommandId::MetadataExportOptions),
                    kind.is_some()
                );
            }
        }
        assert_eq!(
            parse(&serialize(&custom), defaults()).expect("round trip"),
            custom
        );
    }

    #[test]
    fn legacy_selection_zoom_binding_keeps_custom_keys_and_serializes_the_new_name() {
        let bindings =
            parse("toggle_crop_preview = Ctrl+Alt+Y\n", defaults()).expect("legacy custom binding");
        assert_eq!(
            bindings
                .get(CommandId::ZoomSelection)
                .expect("selection zoom")
                .to_string(),
            "Ctrl+Alt+Y"
        );
        let serialized = serialize(&bindings);
        assert!(serialized.contains("zoom_selection = Ctrl+Alt+Y"));
        assert!(!serialized.contains("toggle_crop_preview"));
        assert_eq!(
            parse(&serialized, defaults()).expect("round trip"),
            bindings
        );
        assert_eq!(
            "toggle_crop_preview".parse::<CommandId>(),
            "zoom_selection".parse()
        );
        let current = parse("zoom_selection = Ctrl+Y\n", defaults()).expect("new custom binding");
        assert_eq!(
            current
                .get(CommandId::ZoomSelection)
                .expect("selection zoom")
                .to_string(),
            "Ctrl+Y"
        );
    }

    #[test]
    fn migrates_m5_crop_preview_binding_to_m6_apply_crop() {
        let bindings =
            parse("toggle_crop_preview = Ctrl+Y\n", defaults()).expect("migrate shortcuts");

        assert_eq!(
            bindings
                .get(CommandId::ApplyCrop)
                .expect("apply crop binding")
                .to_string(),
            "Ctrl+Y"
        );
        assert_eq!(
            bindings
                .get(CommandId::ZoomSelection)
                .expect("selection zoom binding")
                .to_string(),
            "Ctrl+Shift+Y"
        );
    }
}

#[cfg(test)]
mod reading_tests;

#[cfg(test)]
mod percentage_tests {
    use super::*;
    use towavue_core::{CommandContext, MediaKind, ShortcutMatch};

    #[test]
    fn audio_track_default_is_video_only_and_preserves_existing_bindings() {
        for kind in [MediaKind::Video, MediaKind::Audio, MediaKind::Image] {
            for blocked in [false, true] {
                let context = CommandContext {
                    media_kind: Some(kind),
                    playback_blocked: blocked,
                    ..Default::default()
                };
                assert_eq!(
                    defaults().resolve(&["Alt+A".parse().expect("key")], context),
                    if kind == MediaKind::Video && !blocked {
                        ShortcutMatch::Command(CommandId::CycleAudioTrack)
                    } else {
                        ShortcutMatch::None
                    }
                );
            }
        }
        for declaration in [
            "toggle_mute = Alt+A",
            "toggle_mute = Alt+A M",
            "cycle_audio_track =",
            "cycle_audio_track = Ctrl+Alt+A",
        ] {
            let parsed = parse(
                &format!("{CURRENT_BINDING_HEADER}\n{declaration}\n"),
                defaults(),
            )
            .expect("custom config");
            assert!(
                parsed
                    .all(CommandId::CycleAudioTrack)
                    .iter()
                    .all(|binding| binding.to_string() != "Alt+A")
            );
        }
        assert_eq!(
            parse(
                &format!("{CURRENT_BINDING_HEADER}\ncycle_audio_track = Alt+A\n"),
                defaults()
            )
            .expect("explicit binding")
            .get(CommandId::CycleAudioTrack)
            .expect("retained")
            .to_string(),
            "Alt+A"
        );
    }

    #[test]
    fn playback_percentage_keys_are_contextual_and_preserve_custom_bindings_and_prefixes() {
        let defaults = defaults();
        for kind in [MediaKind::Image, MediaKind::Audio, MediaKind::Video] {
            let context = CommandContext {
                media_kind: Some(kind),
                ..Default::default()
            };
            for digit in 0..10 {
                let stroke = digit.to_string().parse().expect("digit");
                let resolved = defaults.resolve(&[stroke], context);
                if matches!(kind, MediaKind::Video | MediaKind::Audio) {
                    let ShortcutMatch::Command(command) = resolved else {
                        panic!("video digit {digit}")
                    };
                    assert_eq!(command.video_seek_percent(), Some(digit * 10));
                    assert!(matches!(
                        defaults.resolve(
                            &[digit.to_string().parse().expect("digit")],
                            CommandContext {
                                playback_blocked: true,
                                ..context
                            }
                        ),
                        ShortcutMatch::None
                    ));
                } else {
                    assert_eq!(resolved, ShortcutMatch::None);
                }
            }
        }
        for declaration in [
            "toggle_mute = 5",
            "toggle_mute = 5 M",
            "seek_video_50 =",
            "seek_video_50 = Ctrl+5",
        ] {
            let parsed = parse(
                &format!("{CURRENT_BINDING_HEADER}\n{declaration}\n"),
                defaults.clone(),
            )
            .expect("custom config");
            assert!(
                parsed
                    .all(CommandId::SeekVideo50)
                    .iter()
                    .all(|binding| binding.to_string() != "5")
            );
        }
        let parsed = parse(
            &format!("{CURRENT_BINDING_HEADER}\nnext_image = 5\n"),
            defaults,
        )
        .expect("separate image context");
        assert_eq!(
            parsed
                .get(CommandId::SeekVideo50)
                .expect("nonoverlapping default")
                .to_string(),
            "5"
        );
    }
}
