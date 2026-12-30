use crate::localization::{self, Text, language, text};
use egui::AtomExt as _;
use towavue_core::{CommandContext, CommandId, ShortcutBindings, command_definitions};

use CommandId::*;

mod audio_tracks;
pub(crate) mod choices;
#[cfg(test)]
mod image_choices_tests;
#[cfg(test)]
mod language_tests;
mod numeric;
pub(crate) mod order;
pub(crate) mod pins;
pub(crate) use numeric::{SeekSettings, numeric_drag};
pub(crate) use order::{ORDER_DIRECTIONS, order_keys, order_label};
mod sizing;
mod subtitles;
mod video_tracks;
pub(crate) use choices::Choices;

fn shortcut_text(label: String) -> egui::RichText {
    egui::RichText::new(label).color(crate::chrome::DISABLED)
}

/// Register the row at creation so the shared menu pass handles keyboard
/// focus and shortcut colors for every command, including nested menus.
pub(crate) fn shortcut_button(
    ui: &mut egui::Ui,
    items: &mut Vec<(egui::Id, bool)>,
    enabled: bool,
    button: egui::Button<'_>,
    shortcut: String,
) -> egui::Response {
    let width = (ui.available_width()
        - 2.0 * ui.spacing().button_padding.x
        - 2.0 * ui.spacing().item_spacing.x
        - 40.0)
        .max(0.0);
    // Match sizing::items: an absent shortcut reserves neither a slot nor gaps.
    let button = if shortcut.is_empty() {
        button
    } else {
        button.shortcut_text(shortcut_text(shortcut).atom_max_width(width))
    };
    let response = ui.add_enabled(enabled, button);
    items.push((response.id, response.enabled()));
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenTarget {
    Tab,
    Window,
    Replace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RecentAction {
    Open(
        std::path::PathBuf,
        towavue_runtime_windows::RecentKind,
        OpenTarget,
    ),
    Remove(std::path::PathBuf, towavue_runtime_windows::RecentKind),
    Clear,
    ClearReferences,
}

#[derive(Default)]
pub(crate) struct MenuData<'a> {
    pub pins: std::sync::Arc<Vec<std::path::PathBuf>>,
    pub pin_action: Option<pins::Action>,
    pub folders: &'a [std::path::PathBuf],
    pub files: &'a [std::path::PathBuf],
    pub action: Option<RecentAction>,
    pub choices: Choices,
    pub seek: SeekSettings,
    pub language: crate::localization::Settings,
    pub language_action: Option<crate::localization::Language>,
    pub video_tracks: Option<&'a towavue_core::VideoTrackCatalog>,
    pub video_selection: Option<towavue_core::VideoTrackId>,
    pub video_action: Option<towavue_core::VideoTrackId>,
    pub audio_tracks: Option<&'a towavue_core::AudioTrackCatalog>,
    pub audio_selection: towavue_core::AudioTrackSelection,
    pub audio_action: Option<towavue_core::AudioTrackSelection>,
    pub subtitle_tracks: Option<&'a [towavue_core::SubtitleTrack]>,
    pub subtitle_settings: crate::subtitles::Settings,
    pub subtitle_action: Option<crate::subtitles::Action>,
}

/// Project folder history at delivery, without filesystem work or new persisted
/// entries. A file revisit also advances its parent's position in both pickers.
pub(crate) fn recent_folders(
    entries: &[towavue_runtime_windows::RecentEntry],
) -> Vec<std::path::PathBuf> {
    use towavue_runtime_windows::RecentKind;
    let mut ordered: Vec<_> = entries.iter().collect();
    ordered.sort_by_key(|entry| std::cmp::Reverse(entry.opened_at));
    let mut folders = Vec::new();
    let mut seen = std::collections::HashSet::with_capacity(entries.len());
    for entry in ordered {
        let folder = match entry.kind {
            // Saving a board must not replace its material browser's fallback
            // with a folder containing only documents.
            RecentKind::File if towavue_core::is_reference(&entry.path) => None,
            RecentKind::File => entry.path.parent(),
            RecentKind::Folder => Some(entry.path.as_path()),
        };
        if let Some(folder) = folder.filter(|path| !path.as_os_str().is_empty())
            && seen.insert(folder)
        {
            folders.push(folder.to_path_buf());
        }
    }
    folders
}

pub(crate) fn history_paths(
    entries: Vec<towavue_runtime_windows::RecentEntry>,
    hidden: Vec<std::path::PathBuf>,
) -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {
    let hidden: std::collections::HashSet<_> = hidden.into_iter().collect();
    let mut folders = recent_folders(&entries);
    folders.retain(|folder| !hidden.contains(folder));
    (history_files(entries), folders)
}

pub(crate) fn history_files(
    entries: Vec<towavue_runtime_windows::RecentEntry>,
) -> Vec<std::path::PathBuf> {
    entries
        .into_iter()
        .filter(|entry| entry.kind == towavue_runtime_windows::RecentKind::File)
        .map(|entry| entry.path)
        .collect()
}

const MENUS: &[(Text, &[&[CommandId]])] = &[
    (
        Text::File,
        &[
            &[
                OpenFile,
                OpenFolder,
                OpenGallery,
                OpenReference,
                PinnedFolders,
            ],
            &[
                GoToFile,
                OpenRecentFolder,
                SearchCurrentFiles,
                SearchCurrentFolders,
                SearchEverything,
            ],
            &[
                Save,
                ExportAs,
                ExportAudio,
                ExportFrame,
                AudioExportOptions,
                MetadataExportOptions,
                ExportQualityHigh,
                ToggleHardwareEncode,
            ],
            &[RenameFile, MoveFile, DeleteFile],
            &[
                CopyFile,
                PasteFiles,
                CopyFilePath,
                RevealFile,
                FileProperties,
                ToggleFolderPin,
            ],
            &[
                DuplicateTab,
                CloseTab,
                CloseOtherTabs,
                CloseTabsLeft,
                CloseTabsRight,
                CloseAllTabs,
                ReopenClosedTab,
            ],
            &[
                ToggleEverythingDialogs,
                ToggleTabIcons,
                ToggleGroupDroppedImages,
                ToggleReuseFolderTab,
                OpenKeyboardSettings,
                ReloadShortcuts,
            ],
        ],
    ),
    (
        Text::MenuEdit,
        &[
            &[Undo, Redo],
            &[CopyImage, PasteImage, PasteImageNewTab],
            &[
                ArrangeReference,
                FitReferenceSelection,
                ResetReferenceTransform,
                IncreaseReferenceOpacity,
                DecreaseReferenceOpacity,
                ReferenceFront,
                ReferenceBack,
                RemoveReference,
            ],
            &[ResizeImage, ResizeVideo],
            &[FreeRotateImage, FreeRotateVideo],
            &[
                SelectAll,
                ExpandSelection,
                ContractSelection,
                ApplyCrop,
                ClearSelection,
            ],
            &[
                SelectAspectSquare,
                SelectAspectFourThree,
                SelectAspectThreeFour,
                SelectAspectThreeTwo,
                SelectAspectTwoThree,
                SelectAspectSixteenNine,
                SelectAspectNineSixteen,
            ],
            &[
                RotateClockwise,
                RotateCounterclockwise,
                RotateFineClockwise,
                RotateFineCounterclockwise,
                FlipHorizontal,
                FlipVertical,
            ],
            &[SetTrimStart, SetTrimEnd],
            &[
                DeleteTimeSelection,
                KeepTimeSelection,
                MuteAudioTrack,
                PlayTimeSelection,
            ],
            &[EditSpeed],
            &[AdjustImageColor],
        ],
    ),
    (
        Text::MenuView,
        &[
            &[ToggleFullscreen, ToggleExpandedMedia, ResizeViewFit],
            &[
                ToggleImageInterpolation,
                ToggleImageMinification,
                ToggleTransparencyBackground,
            ],
            &[TogglePause, SeekBackward, SeekForward],
            &[
                SeekBackwardLarge,
                SeekForwardLarge,
                SeekStep,
                SeekMultiplier,
                ToggleFullscreenSeekBar,
            ],
            &[RateDown, RateUp, ResetRate],
            &[PreviousVideoFrame, NextVideoFrame],
            &[StepAudioBackward, StepAudioForward],
            &[VolumeDown, VolumeUp, ToggleMute, CycleVolumeStep],
            &[
                CycleAudioRepeat,
                ToggleVideoRepeat,
                ToggleAudioShuffle,
                CycleAudioTrack,
                CycleVideoTrack,
                LoadSubtitles,
            ],
            &[
                HistoryBack,
                HistoryForward,
                PreviousMedia,
                NextMedia,
                PreviousSameKind,
                NextSameKind,
                FolderNavigationStop,
                MediaOrder,
                DirectoryOrder,
                ReloadFolderOrder,
            ],
            &[PreviousFolder, NextFolder, ParentFolder, FirstChildFolder],
            &[PreviousImage, NextImage, FirstImage, LastImage],
            &[PreviousTab, NextTab],
            &[
                ZoomIn,
                ZoomOut,
                ActualSize,
                FitToWindow,
                CoverWindow,
                ZoomSelection,
            ],
            &[
                WindowZoom25,
                WindowZoom50,
                WindowZoom100,
                WindowZoom200,
                FitWindowToZoom,
            ],
            &[
                ToggleReadingMode,
                IncreaseReadingPages,
                DecreaseReadingPages,
                IncreaseReadingFirstPage,
                DecreaseReadingFirstPage,
                ToggleReadingAxis,
                ReverseReadingOrder,
                ReadingLeft,
                ReadingRight,
            ],
            &[
                ToggleFolderView,
                ToggleGalleryView,
                ToggleFilmstrip,
                FilmstripBottom,
                FocusSearch,
                ToggleTimeline,
                ToggleCommandPalette,
            ],
        ],
    ),
    (
        Text::MenuImageJump,
        &[
            &[
                JumpImagesBackward1,
                JumpImagesBackward2,
                JumpImagesBackward3,
                JumpImagesBackward4,
                JumpImagesBackward5,
                JumpImagesBackward6,
                JumpImagesBackward7,
                JumpImagesBackward8,
                JumpImagesBackward9,
                JumpImagesBackward10,
            ],
            &[
                JumpImagesForward1,
                JumpImagesForward2,
                JumpImagesForward3,
                JumpImagesForward4,
                JumpImagesForward5,
                JumpImagesForward6,
                JumpImagesForward7,
                JumpImagesForward8,
                JumpImagesForward9,
                JumpImagesForward10,
            ],
        ],
    ),
    (
        Text::MenuVideoSeek,
        &[&[
            SeekVideo0,
            SeekVideo10,
            SeekVideo20,
            SeekVideo30,
            SeekVideo40,
            SeekVideo50,
            SeekVideo60,
            SeekVideo70,
            SeekVideo80,
            SeekVideo90,
        ]],
    ),
    (
        Text::MenuHelp,
        &[&[Welcome], &[ShowLicenses], &[CheckForUpdates], &[About]],
    ),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Section {
    File,
    Edit,
    View,
}

impl Section {
    #[cfg(test)]
    pub(crate) fn title(self) -> &'static str {
        self.key()
            .in_language(towavue_core::localization::Language::English)
    }

    pub(crate) fn key(self) -> Text {
        match self {
            Self::File => Text::File,
            Self::Edit => Text::MenuEdit,
            Self::View => Text::MenuView,
        }
    }
}

#[cfg(test)]
pub fn show(
    ui: &mut egui::Ui,
    context: CommandContext,
    shortcuts: &ShortcutBindings,
) -> Option<CommandId> {
    show_section(ui, context, shortcuts, None)
}

#[cfg(test)]
pub(crate) fn show_section(
    ui: &mut egui::Ui,
    context: CommandContext,
    shortcuts: &ShortcutBindings,
    initial: Option<Section>,
) -> Option<CommandId> {
    show_section_with_recent(ui, context, shortcuts, initial, &mut MenuData::default())
}

pub(crate) fn show_section_with_recent(
    ui: &mut egui::Ui,
    context: CommandContext,
    shortcuts: &ShortcutBindings,
    initial: Option<Section>,
    recent: &mut MenuData<'_>,
) -> Option<CommandId> {
    crate::chrome::menu(ui);
    let mut chosen = None;
    if let Some(section) = initial {
        return show_items(ui, section.key(), context, shortcuts, recent, None).0;
    }
    let keyboard = MenuKeyboard::begin(ui);
    let requested_category = keyboard
        .right
        .then(|| ui.memory(|memory| memory.focused()))
        .flatten();
    let icon = egui::Id::new("commands-icon");
    let row = egui::Button::new(text(ui.ctx(), Text::MenuSearch))
        .right_text(egui::Atom::custom(
            icon,
            egui::Vec2::splat(crate::chrome::ICON_SIZE),
        ))
        .atom_ui(ui);
    if let Some(rect) = row.rect(icon) {
        crate::fluent::paint(
            ui,
            rect,
            crate::fluent::Kind::KeyCommand,
            ui.style().interact(&row.response).fg_stroke.color,
        );
    }
    if crate::logo_menu::drag::clicked(&row.response) {
        chosen = Some(ToggleCommandPalette);
        ui.close();
    }
    crate::chrome::separator(ui);
    let mut categories = vec![(row.response.id, true)];
    for (title, _) in MENUS
        .iter()
        .filter(|(title, _)| !matches!(*title, Text::MenuImageJump | Text::MenuVideoSeek))
    {
        let (response, command) =
            submenu(ui, *title, context, shortcuts, requested_category, recent);
        // Root categories are always available. Keep them through the popup's
        // disabled sizing pass so keyboard entry can select the first category.
        categories.push((response.id, true));
        chosen = chosen.or(command);
    }
    keyboard.finish(ui, categories);
    chosen
}

fn submenu(
    ui: &mut egui::Ui,
    title: Text,
    context: CommandContext,
    shortcuts: &ShortcutBindings,
    requested: Option<egui::Id>,
    recent: &mut MenuData<'_>,
) -> (egui::Response, Option<CommandId>) {
    let category = ui.next_auto_id();
    if requested == Some(category) || crate::logo_menu::drag::submenu(ui, category) {
        let submenu = egui::containers::menu::SubMenu::id_from_widget_id(category);
        egui::containers::menu::MenuState::mark_shown(ui.ctx(), submenu);
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = Some(submenu));
    }
    let root = egui::containers::menu::find_menu_root(ui);
    let parent = ui.ctx().read_response(root.id).expect("parent menu").rect;
    let menu = crate::chrome::menu_button(ui, text(ui.ctx(), title), |ui| {
        show_items(ui, title, context, shortcuts, recent, Some(parent))
    });
    let (chosen, back) = menu.inner.unwrap_or_default();
    if back {
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = None);
        menu.response.request_focus();
    }
    (menu.response, chosen)
}

fn show_items(
    ui: &mut egui::Ui,
    title: Text,
    context: CommandContext,
    shortcuts: &ShortcutBindings,
    recent: &mut MenuData<'_>,
    ancestor: Option<egui::Rect>,
) -> (Option<CommandId>, bool) {
    crate::chrome::menu(ui);
    let groups = MENUS
        .iter()
        .find(|(name, _)| *name == title)
        .expect("registered menu")
        .1;
    sizing::items(ui, title, groups, context, shortcuts, ancestor);
    let height = sizing::height(ui);
    let keyboard = MenuKeyboard::begin(ui);
    let back = keyboard.left;
    let requested = keyboard
        .right
        .then(|| ui.memory(|memory| memory.focused()))
        .flatten();
    let mut chosen = None;
    let mut items = Vec::new();
    crate::logo_menu::drag::scroll(ui, egui::Id::new(title), height, |ui| {
        for (index, group) in groups.iter().enumerate() {
            if group.first() == Some(&ArrangeReference) && !context.reference {
                continue;
            }
            if index > 0 {
                crate::chrome::separator(ui);
            }
            for id in *group {
                if *id == OpenReference {
                    for response in [
                        recent_submenu(ui, requested, ancestor, recent),
                        reference_submenu(
                            ui,
                            requested,
                            recent,
                            &mut chosen,
                            shortcuts.label(OpenReference, context),
                        ),
                    ] {
                        items.push((response.id, response.enabled()));
                        if response.gained_focus() {
                            response.scroll_to_me(None);
                        }
                    }
                    continue;
                }
                if *id == PinnedFolders {
                    let response = pins::submenu(
                        ui,
                        requested,
                        ancestor,
                        &recent.pins,
                        &mut recent.pin_action,
                    );
                    items.push((response.id, response.enabled()));
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    continue;
                }
                if matches!(id, MediaOrder | DirectoryOrder) {
                    let response = order::submenu(
                        ui,
                        *id == DirectoryOrder,
                        requested,
                        ancestor,
                        &mut recent.choices,
                    );
                    items.push((response.id, response.enabled()));
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    continue;
                }
                if matches!(id, SeekStep | SeekMultiplier) {
                    let response = numeric::seek(ui, *id, requested, ancestor, &mut recent.seek);
                    items.push((response.id, response.enabled()));
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    continue;
                }
                if *id == LoadSubtitles {
                    if context.media_kind == Some(towavue_core::MediaKind::Video) {
                        let (response, command) =
                            subtitles::submenu(ui, context, requested, recent, ancestor);
                        items.push((response.id, response.enabled()));
                        if response.gained_focus() {
                            response.scroll_to_me(None);
                        }
                        chosen = chosen.or(command);
                    }
                    continue;
                }
                if *id == CycleAudioTrack {
                    if context.media_kind == Some(towavue_core::MediaKind::Video) {
                        let (response, command) = audio_tracks::submenu(
                            ui, context, shortcuts, requested, recent, ancestor,
                        );
                        items.push((response.id, response.enabled()));
                        if response.gained_focus() {
                            response.scroll_to_me(None);
                        }
                        chosen = chosen.or(command);
                    }
                    continue;
                }
                if *id == CycleVideoTrack {
                    if context.media_kind == Some(towavue_core::MediaKind::Video) {
                        let (response, command) = video_tracks::submenu(
                            ui, context, shortcuts, requested, recent, ancestor,
                        );
                        items.push((response.id, response.enabled()));
                        if response.gained_focus() {
                            response.scroll_to_me(None);
                        }
                        chosen = chosen.or(command);
                    }
                    continue;
                }
                if *id == ExportQualityHigh
                    && context.media_kind != Some(towavue_core::MediaKind::Video)
                {
                    continue;
                }
                if let Some((response, command)) = choices::submenu(
                    ui,
                    *id,
                    context,
                    &recent.choices,
                    shortcuts,
                    requested,
                    ancestor,
                ) {
                    items.push((response.id, response.enabled()));
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    chosen = chosen.or(command);
                    continue;
                }
                let definition = command_definitions()
                    .iter()
                    .find(|definition| definition.id == *id)
                    .expect("menu command is registered");
                let enabled = definition.is_enabled(context);
                let title = if *id == ToggleFolderPin && recent.choices.folder_pinned {
                    Text::UnpinFolder.in_language(language(ui.ctx()))
                } else {
                    definition.title_in(language(ui.ctx()))
                };
                let title = recent.choices.original_files.title(*id, title);
                let response = shortcut_button(
                    ui,
                    &mut items,
                    enabled,
                    egui::Button::new(&title),
                    shortcuts.label(*id, context),
                );
                if let Some(hint) = recent.choices.original_files.hint(*id, language(ui.ctx())) {
                    response
                        .clone()
                        .on_disabled_hover_text(&hint)
                        .on_hover_text(hint);
                } else if crate::hover_help::row_elided(&response) {
                    let label = crate::hover_help::shortcut(&title, &shortcuts.label(*id, context));
                    response
                        .clone()
                        .on_disabled_hover_text(&label)
                        .on_hover_text(label);
                }
                if crate::logo_menu::drag::clicked(&response) {
                    chosen = Some(*id);
                    ui.close();
                }
            }
            if title == Text::MenuView && group.contains(&SeekForward) {
                let enabled = context.media_kind == Some(towavue_core::MediaKind::Video)
                    && !context.playback_blocked;
                let (response, command) = ui
                    .add_enabled_ui(enabled, |ui| {
                        submenu(
                            ui,
                            Text::MenuVideoSeek,
                            context,
                            shortcuts,
                            requested,
                            recent,
                        )
                    })
                    .inner;
                items.push((response.id, response.enabled()));
                if response.gained_focus() {
                    response.scroll_to_me(None);
                }
                chosen = chosen.or(command);
            }
        }
        if title == Text::MenuView {
            crate::chrome::separator(ui);
            let (response, command) = submenu(
                ui,
                Text::MenuImageJump,
                context,
                shortcuts,
                requested,
                recent,
            );
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
            items.push((response.id, response.enabled()));
            chosen = chosen.or(command);
            crate::chrome::separator(ui);
            let response = language_menu(ui, requested, recent);
            items.push((response.id, response.enabled()));
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
        }
    });
    keyboard.finish(ui, items);
    (chosen, back)
}

pub(crate) const LANGUAGES: [(localization::Language, Text); 4] = [
    (localization::Language::English, Text::LanguageEnglish),
    (localization::Language::Japanese, Text::LanguageJapanese),
    (localization::Language::Russian, Text::LanguageRussian),
    (localization::Language::Spanish, Text::LanguageSpanish),
];

fn language_menu(
    ui: &mut egui::Ui,
    requested: Option<egui::Id>,
    data: &mut MenuData<'_>,
) -> egui::Response {
    let menu = ui
        .add_enabled_ui(!data.language.saving, |ui| {
            let category = ui.next_auto_id();
            if requested == Some(category) || crate::logo_menu::drag::submenu(ui, category) {
                let id = egui::containers::menu::SubMenu::id_from_widget_id(category);
                egui::containers::menu::MenuState::mark_shown(ui.ctx(), id);
                egui::containers::menu::MenuState::from_ui(ui, |state, _| {
                    state.open_item = Some(id)
                });
            }
            // Autonyms stay recognizable even when the current language is unfamiliar.
            crate::chrome::menu_button(ui, text(ui.ctx(), Text::DisplayLanguage), |ui| {
                let keyboard = MenuKeyboard::begin(ui);
                let back = keyboard.left;
                let mut items = Vec::new();
                let width = LANGUAGES
                    .into_iter()
                    .map(|(_, label)| sizing::text_width(ui, text(ui.ctx(), label)))
                    .fold(0.0, f32::max)
                    + ui.spacing().interact_size.y
                    + 2.0 * ui.spacing().button_padding.x;
                ui.set_width(width.ceil().min(ui.available_width()));
                for (language, label) in LANGUAGES {
                    let mut selected = data.language.next == language;
                    let response =
                        crate::chrome::menu_checkbox(ui, &mut selected, text(ui.ctx(), label));
                    items.push((response.id, response.enabled()));
                    if crate::logo_menu::drag::clicked(&response) {
                        data.language_action = Some(language);
                    }
                }
                keyboard.finish(ui, items);
                back
            })
        })
        .inner;
    if menu.inner == Some(true) {
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = None);
        menu.response.request_focus();
    }
    menu.response
}

pub(crate) const RECENT_MENU_LIMIT: usize = 10;

fn reference_submenu(
    ui: &mut egui::Ui,
    requested: Option<egui::Id>,
    recent: &mut MenuData<'_>,
    chosen: &mut Option<CommandId>,
    shortcut: String,
) -> egui::Response {
    let category = ui.next_auto_id();
    if requested == Some(category) || crate::logo_menu::drag::submenu(ui, category) {
        let id = egui::containers::menu::SubMenu::id_from_widget_id(category);
        egui::containers::menu::MenuState::mark_shown(ui.ctx(), id);
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = Some(id));
    }
    let menu = crate::chrome::menu_button(ui, text(ui.ctx(), Text::CommandOpenReference), |ui| {
        let paths = recent
            .files
            .iter()
            .filter(|p| towavue_core::is_reference(p))
            .take(RECENT_MENU_LIMIT);
        let mut width = sizing::text_width(ui, text(ui.ctx(), Text::NewReference))
            + sizing::text_width(ui, &shortcut)
            + 2.0 * ui.spacing().item_spacing.x;
        for path in paths.clone() {
            width = width.max(sizing::text_width(
                ui,
                &path.file_name().unwrap_or_default().to_string_lossy(),
            ));
        }
        if paths.clone().next().is_some() {
            width = width.max(sizing::text_width(
                ui,
                text(ui.ctx(), Text::ClearRecentlyOpened),
            ));
        }
        ui.set_width(
            (width + 2. * ui.spacing().button_padding.x)
                .ceil()
                .min(340.)
                .min(ui.available_width()),
        );
        let keyboard = MenuKeyboard::begin(ui);
        let back = keyboard.left;
        let mut items = Vec::new();
        let button = egui::Button::new(text(ui.ctx(), Text::NewReference));
        let response = shortcut_button(ui, &mut items, true, button, shortcut);
        if crate::logo_menu::drag::clicked(&response) {
            *chosen = Some(CommandId::OpenReference);
            ui.close();
        }
        let mut any = false;
        for path in paths {
            if !any {
                crate::chrome::separator(ui);
            }
            any = true;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let response = ui
                .add(egui::Button::new(name.as_ref()).truncate())
                .on_hover_text(path.display().to_string());
            items.push((response.id, response.enabled()));
            if crate::logo_menu::drag::clicked(&response) {
                recent.action = Some(RecentAction::Open(
                    path.clone(),
                    towavue_runtime_windows::RecentKind::File,
                    OpenTarget::Tab,
                ));
                ui.close();
            }
        }
        if any {
            crate::chrome::separator(ui);
            let response = ui.button(text(ui.ctx(), Text::ClearRecentlyOpened));
            items.push((response.id, response.enabled()));
            if crate::logo_menu::drag::clicked(&response) {
                recent.action = Some(RecentAction::ClearReferences);
                ui.close();
            }
        }
        keyboard.finish(ui, items);
        back
    });
    if menu.inner == Some(true) {
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = None);
        menu.response.request_focus();
    }
    menu.response
}

fn recent_submenu(
    ui: &mut egui::Ui,
    requested: Option<egui::Id>,
    ancestor: Option<egui::Rect>,
    recent: &mut MenuData<'_>,
) -> egui::Response {
    if recent.files.is_empty() && recent.folders.is_empty() {
        let id = egui::containers::menu::SubMenu::id_from_widget_id(ui.next_auto_id());
        egui::containers::menu::MenuState::from_ui(ui, |state, _| {
            if state.open_item == Some(id) {
                state.open_item = None;
            }
        });
        let label = text(ui.ctx(), Text::OpenRecent);
        return ui
            .add_enabled_ui(false, |ui| {
                crate::chrome::menu_button(ui, label, |_| ()).response
            })
            .inner;
    }
    let category = ui.next_auto_id();
    if requested == Some(category) || crate::logo_menu::drag::submenu(ui, category) {
        let id = egui::containers::menu::SubMenu::id_from_widget_id(category);
        egui::containers::menu::MenuState::mark_shown(ui.ctx(), id);
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = Some(id));
    }
    let root = egui::containers::menu::find_menu_root(ui);
    let parent = ui.ctx().read_response(root.id).expect("parent menu").rect;
    let screen = ui.ctx().content_rect();
    // Match the submenu's two-point gap outside the parent's frame.
    // Constraining against the whole viewport makes egui slide a wide
    // child back over its parent instead of placing it alongside.
    let right = screen.right() - parent.right();
    let left = parent.left() - screen.left();
    // Keep the normal left-to-right cascade away from its root menu.
    let side_width = if ancestor.is_some_and(|root| root.right() <= parent.left()) {
        right
    } else {
        right.max(left)
    };
    let available_width = side_width - 2.0 - 1.0 / ui.ctx().pixels_per_point();
    let menu = crate::chrome::menu_button(ui, text(ui.ctx(), Text::OpenRecent), |ui| {
        show_recent(ui, recent, available_width)
    });
    if menu.inner == Some(true) {
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = None);
        menu.response.request_focus();
    }
    menu.response
}

fn show_recent(ui: &mut egui::Ui, recent: &mut MenuData<'_>, available_width: f32) -> bool {
    crate::chrome::menu(ui);
    use crate::hover_help::HoverHelp;
    use towavue_runtime_windows::RecentKind;
    let keyboard = MenuKeyboard::begin(ui);
    let back = keyboard.left;
    let mut items = Vec::new();
    let frame_width = egui::Frame::popup(ui.style()).total_margin().sum().x;
    // Menu rows are justified. Measure their untruncated labels before setting
    // the limit so short lists do not stretch to the entire viewport.
    let text_width = recent
        .folders
        .iter()
        .take(RECENT_MENU_LIMIT)
        .chain(recent.files.iter().take(RECENT_MENU_LIMIT))
        .map(|path| path.display().to_string())
        .chain(std::iter::once(
            text(ui.ctx(), Text::ClearRecentlyOpened).into(),
        ))
        .map(|text| {
            egui::WidgetText::from(text)
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Button,
                )
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let width = crate::logo_menu::drag::scroll_width(
        ui,
        egui::Id::new("recent"),
        text_width + 2.0 * ui.spacing().button_padding.x,
    );
    ui.set_width(width.min((available_width - frame_width).max(1.0)));
    let height = sizing::height(ui);
    crate::logo_menu::drag::scroll(ui, egui::Id::new("recent"), height, |ui| {
        for (kind, paths) in [
            (RecentKind::Folder, recent.folders),
            (RecentKind::File, recent.files),
        ] {
            for path in paths.iter().take(RECENT_MENU_LIMIT) {
                let response = ui
                    .push_id((kind == RecentKind::Folder, path), |ui| {
                        ui.add(egui::Button::new(path.display().to_string()).truncate())
                    })
                    .inner;
                if crate::hover_help::row_elided(&response) {
                    response.clone().help_path(path);
                }
                items.push((response.id, response.enabled()));
                if response.gained_focus() {
                    response.scroll_to_me(None);
                }
                let modifiers = ui.input(|input| {
                    input
                        .events
                        .iter()
                        .rev()
                        .find_map(|event| match event {
                            egui::Event::PointerButton {
                                modifiers,
                                pressed: false,
                                ..
                            }
                            | egui::Event::Key {
                                modifiers,
                                key: egui::Key::Enter | egui::Key::Space,
                                pressed: true,
                                ..
                            } => Some(*modifiers),
                            _ => None,
                        })
                        .unwrap_or(input.modifiers)
                });
                let modified_enter = response.enabled()
                    && response.has_focus()
                    && (modifiers.ctrl || modifiers.alt)
                    && ui.input_mut(|input| input.consume_key(modifiers, egui::Key::Enter));
                if crate::logo_menu::drag::clicked(&response) || modified_enter {
                    let target = if modifiers.ctrl {
                        OpenTarget::Window
                    } else if modifiers.alt {
                        OpenTarget::Replace
                    } else {
                        OpenTarget::Tab
                    };
                    recent.action = Some(RecentAction::Open(path.clone(), kind, target));
                    ui.close();
                }
            }
            if !paths.is_empty() {
                crate::chrome::separator(ui);
            }
        }
        // Resume positions can outlive the shorter recent-path lists.
        let response =
            ui.add(egui::Button::new(text(ui.ctx(), Text::ClearRecentlyOpened)).truncate());
        items.push((response.id, response.enabled()));
        if crate::logo_menu::drag::clicked(&response) {
            recent.action = Some(RecentAction::Clear);
            ui.close();
        }
    });
    keyboard.finish(ui, items);
    back
}

pub(crate) struct MenuKeyboard {
    rows: crate::chrome::MenuRows,
    active: bool,
    left: bool,
    pub(crate) right: bool,
    requested_focus: Option<egui::Id>,
    initial_move: Option<bool>,
}

impl MenuKeyboard {
    pub(crate) fn begin(ui: &egui::Ui) -> Self {
        let modality = ui.input(|input| {
            input.events.iter().rev().find_map(|event| match event {
                // Pointer motion alone must not erase keyboard selection. A
                // button or wheel event hands ownership back to pointer interaction.
                egui::Event::PointerButton { .. } | egui::Event::MouseWheel { .. } => Some(false),
                egui::Event::Key { pressed: true, .. } | egui::Event::AccessKitActionRequest(_) => {
                    Some(true)
                }
                _ => None,
            })
        });
        let frame = ui.ctx().cumulative_frame_nr();
        let keyboard = ui.data_mut(|data| {
            let state =
                data.get_temp_mut_or(egui::Id::new("menu-keyboard-input"), (u64::MAX, true));
            if state.0 != frame {
                state.0 = frame;
                if let Some(modality) = modality {
                    state.1 = modality;
                }
            }
            state.1
        }) && !crate::logo_menu::drag::held(ui.ctx());
        let (last_pass, items, selected) = ui
            .data(|data| {
                data.get_temp::<(u64, Vec<egui::Id>, Option<egui::Id>)>(
                    ui.id().with("keyboard-items"),
                )
            })
            .unwrap_or_default();
        let reopened = last_pass + 1 < ui.ctx().cumulative_pass_nr();
        let active = egui::containers::menu::MenuState::from_ui(ui, |state, _| {
            if reopened {
                state.open_item = None;
            }
            state.open_item.is_none()
        });
        let mut result = Self {
            rows: crate::chrome::MenuRows::new(ui),
            active: active && keyboard,
            left: false,
            right: false,
            requested_focus: None,
            initial_move: None,
        };
        if !keyboard {
            ui.memory_mut(|memory| {
                for id in &items {
                    memory.surrender_focus(*id);
                }
            });
        }
        if !result.active {
            return result;
        }
        let (backward, forward, left, right) = ui.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                    | input.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab),
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                    | input.consume_key(egui::Modifiers::NONE, egui::Key::Tab),
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft),
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight),
            )
        });
        if backward || forward || left || right {
            // Consuming the event does not clear egui's already queued spatial traversal.
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        }
        result.left = left;
        result.right = right;
        // A submenu's first visible pass has no remembered items yet. Apply
        // its first arrow after collecting enabled items instead of losing it.
        result.initial_move = (items.is_empty() && (backward || forward)).then_some(forward);
        // Egui installs focus locks only after a full focused frame; keep our selection across that gap.
        if !reopened && let Some(id) = selected.filter(|id| items.contains(id)) {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        if (reopened || !ui.memory(|memory| items.iter().any(|id| memory.has_focus(*id))))
            && let Some(id) = items.first()
        {
            ui.memory_mut(|memory| memory.request_focus(*id));
            ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                input.consume_key(egui::Modifiers::NONE, egui::Key::Space);
            });
        }
        if (backward || forward) && !items.is_empty() {
            let current = items.iter().position(|id| Some(*id) == selected);
            let next = current.map_or_else(
                || if backward { items.len() - 1 } else { 0 },
                |current| {
                    if backward {
                        (current + items.len() - 1) % items.len()
                    } else {
                        (current + 1) % items.len()
                    }
                },
            );
            ui.memory_mut(|memory| memory.request_focus(items[next]));
            result.requested_focus = Some(items[next]);
        }
        result
    }

    pub(crate) fn finish(self, ui: &egui::Ui, rows: Vec<(egui::Id, bool)>) {
        self.finish_rows(ui, rows, true);
    }

    fn finish_rows(self, ui: &egui::Ui, rows: Vec<(egui::Id, bool)>, paint: bool) {
        // Keep logical availability separate from popup sizing passes. Disabled
        // leaf rows still participate in painting, but never in traversal.
        let items: Vec<_> = rows
            .iter()
            .filter_map(|(id, enabled)| enabled.then_some(*id))
            .collect();
        let rows: Vec<_> = rows.into_iter().map(|(id, _)| id).collect();
        let requested_focus = self.requested_focus.or_else(|| {
            self.initial_move.and_then(|forward| {
                let index = if forward {
                    1.min(items.len().saturating_sub(1))
                } else {
                    items.len().saturating_sub(1)
                };
                items.get(index).copied()
            })
        });
        if self.active
            && egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item.is_none())
        {
            ui.memory_mut(|memory| {
                // A newly focused button may also receive egui's queued arrow traversal.
                // Retain our one-step result even when consecutive frames contain key events.
                if let Some(id) = requested_focus.filter(|id| items.contains(id)) {
                    memory.request_focus(id);
                }
                if !items.iter().any(|id| memory.has_focus(*id))
                    && let Some(id) = items.first()
                {
                    memory.request_focus(*id);
                }
                for id in &items {
                    memory.set_focus_lock_filter(
                        *id,
                        egui::EventFilter {
                            tab: true,
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    );
                }
            });
        }
        if paint {
            self.rows.finish(ui, &rows);
        }
        let pass = ui.ctx().cumulative_pass_nr();
        let selected = requested_focus.or_else(|| {
            ui.memory(|memory| items.iter().find(|id| memory.has_focus(**id)).copied())
        });
        ui.data_mut(|data| {
            data.insert_temp(ui.id().with("keyboard-items"), (pass, items, selected))
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn recent_folder_projection_merges_parents_and_explicit_opens_by_recency() {
        use towavue_runtime_windows::{RecentEntry, RecentKind};
        let entries = vec![
            RecentEntry {
                path: "C:/documents/layout.REF".into(),
                kind: RecentKind::File,
                opened_at: Some(40),
            },
            RecentEntry {
                path: "C:/album".into(),
                kind: RecentKind::Folder,
                opened_at: Some(10),
            },
            RecentEntry {
                path: "C:/legacy/old.png".into(),
                kind: RecentKind::File,
                opened_at: None,
            },
            RecentEntry {
                path: "C:/other".into(),
                kind: RecentKind::Folder,
                opened_at: Some(20),
            },
            RecentEntry {
                path: "C:/album/new.png".into(),
                kind: RecentKind::File,
                opened_at: Some(30),
            },
            RecentEntry {
                path: "C:/album/second.png".into(),
                kind: RecentKind::File,
                opened_at: Some(25),
            },
            RecentEntry {
                path: "C:/legacy/second.png".into(),
                kind: RecentKind::File,
                opened_at: None,
            },
            RecentEntry {
                path: "C:/root.png".into(),
                kind: RecentKind::File,
                opened_at: Some(5),
            },
            RecentEntry {
                path: "bare.png".into(),
                kind: RecentKind::File,
                opened_at: None,
            },
        ];
        let original = entries.clone();
        assert_eq!(
            recent_folders(&entries),
            ["C:/album", "C:/other", "C:/", "C:/legacy"].map(std::path::PathBuf::from)
        );
        assert_eq!(entries, original);
        assert!(recent_folders(&[]).is_empty());
    }

    #[test]
    fn recent_menu_width_follows_path_text_without_overlapping_its_parent() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        for density in [1.0, 1.25, 2.0] {
            for width in [320.0, 480.0, 1200.0] {
                for (right_edge, nested) in [(false, false), (true, false), (false, true)] {
                    if nested && width < 480.0 {
                        continue; // The native application has a 480-point minimum width.
                    }
                    for long in [false, true] {
                        let context = crate::fonts::test_context();
                        context.enable_accesskit();
                        context.set_pixels_per_point(density);
                        context.global_style_mut(crate::chrome::style);
                        let path = std::path::PathBuf::from(if long {
                            format!("C:/{}/image.png", "a long folder description ".repeat(6))
                        } else {
                            "C:/short.png".into()
                        });
                        let files = [path.clone()];
                        let parent = std::cell::Cell::new(egui::Rect::NOTHING);
                        let ancestor = std::cell::Cell::new(egui::Rect::NOTHING);
                        let frame = |events| {
                            context.run_ui(
                                egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(width, 480.0),
                                    )),
                                    events,
                                    ..Default::default()
                                },
                                |ui| {
                                    ui.horizontal(|ui| {
                                        if right_edge {
                                            ui.add_space(width - 120.0);
                                        }
                                        let file_menu = |ui: &mut egui::Ui| {
                                            let root = egui::containers::menu::find_menu_root(ui);
                                            parent.set(
                                                ui.ctx()
                                                    .read_response(root.id)
                                                    .expect("parent menu")
                                                    .rect,
                                            );
                                            show_items(
                                                ui,
                                                Text::File,
                                                CommandContext::default(),
                                                &crate::shortcuts::defaults(),
                                                &mut MenuData {
                                                    files: &files,
                                                    ..Default::default()
                                                },
                                                nested.then(|| ancestor.get()),
                                            );
                                        };
                                        ui.menu_button("Menu", |ui| {
                                            if nested {
                                                ui.set_min_width(110.0);
                                                let root =
                                                    egui::containers::menu::find_menu_root(ui);
                                                ancestor.set(
                                                    ui.ctx()
                                                        .read_response(root.id)
                                                        .expect("root menu")
                                                        .rect,
                                                );
                                                ui.menu_button("File", file_menu);
                                                for title in ["Edit", "View", "Help"] {
                                                    let _ = ui.button(title);
                                                }
                                            } else {
                                                file_menu(ui);
                                            }
                                        });
                                    });
                                },
                            )
                        };
                        let labels: &[&str] = if nested {
                            &["Menu", "File", "Open Recent"]
                        } else {
                            &["Menu", "Open Recent"]
                        };
                        for label in labels {
                            for _ in 0..4 {
                                frame(vec![]);
                            }
                            let output = frame(vec![]);
                            let trigger = output
                                .platform_output
                                .accesskit_update
                                .expect("tree")
                                .nodes
                                .iter()
                                .find(|(_, node)| {
                                    node.label().is_some_and(|text| {
                                        text.trim_end_matches('⏵').trim() == *label
                                    })
                                })
                                .expect("menu trigger")
                                .0;
                            frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                                action: Action::Click,
                                target_tree: TreeId::ROOT,
                                target_node: trigger,
                                data: None,
                            })]);
                        }
                        for _ in 0..4 {
                            frame(vec![]);
                        }
                        let output = frame(vec![]);
                        let tree = output.platform_output.accesskit_update.expect("menu tree");
                        for label in [path.to_string_lossy().as_ref(), "Clear Recently Opened"] {
                            let bounds = tree
                                .nodes
                                .iter()
                                .find(|(_, node)| node.label() == Some(label))
                                .expect("recent button")
                                .1
                                .bounds()
                                .expect("button bounds");
                            assert!(
                                bounds.x0 >= 0.0
                                    && bounds.x1 <= f64::from(width) + 1.0 / f64::from(density),
                                "viewport: {width}, {density}, {right_edge}, {long}: {bounds:?}"
                            );
                            let parent = parent.get();
                            assert!(
                                bounds.x0 >= f64::from(parent.right())
                                    || bounds.x1 <= f64::from(parent.left()),
                                "overlap: {width}, {density}, {right_edge}, {long}: parent={parent:?}, child={bounds:?}"
                            );
                            if nested {
                                let ancestor = ancestor.get();
                                assert!(
                                    bounds.x0 >= f64::from(ancestor.right())
                                        || bounds.x1 <= f64::from(ancestor.left()),
                                    "ancestor overlap: {width}, {density}, {long}: ancestor={ancestor:?}, parent={parent:?}, child={bounds:?}"
                                );
                            }
                            if label != "Clear Recently Opened" && width == 1200.0 {
                                assert_eq!(
                                    bounds.width() > 520.0,
                                    long,
                                    "content-sized, not viewport-sized"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn file_menu_lists_pins_without_recent_history_and_keeps_paths_distinct() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(crate::chrome::style);
        let target = std::path::PathBuf::from("C:/Photos/Selected");
        let mut data = MenuData {
            pins: std::sync::Arc::new(vec![target.clone()]),
            ..Default::default()
        };
        let mut frame = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960., 750.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.menu_button("Menu", |ui| {
                        show_section_with_recent(
                            ui,
                            CommandContext::default(),
                            &ShortcutBindings::default(),
                            Some(Section::File),
                            &mut data,
                        );
                    });
                },
            );
            (
                output.platform_output.accesskit_update.expect("tree"),
                data.pin_action.take(),
            )
        };
        for label in ["Menu", "Pinned folders", "Selected"] {
            for _ in 0..2 {
                frame(vec![]);
            }
            let (tree, _) = frame(vec![]);
            let node = |label: &str| {
                tree.nodes
                    .iter()
                    .find(|(_, n)| n.label() == Some(label))
                    .expect(label)
            };
            if label == "Pinned folders" {
                let recent = node("Open Recent").1.bounds().expect("recent bounds");
                let reference = node("Open Reference").1.bounds().expect("reference bounds");
                let pins = node(label).1.bounds().expect("pin bounds");
                assert!(reference.y0 >= recent.y1);
                assert!(pins.y0 >= reference.y1 && pins.y0 - reference.y1 < 5.);
            }
            let id = node(label).0;
            let (_, action) = frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                target_tree: TreeId::ROOT,
                target_node: id,
                action: Action::Click,
                data: None,
            })]);
            if label == "Selected" {
                assert_eq!(action, Some(pins::Action::Open(target.clone(), false)));
            }
        }
    }

    #[test]
    fn recent_menu_groups_bounds_and_modified_keyboard_activation() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        for density in [1.0, 1.25, 2.0] {
            for (modifiers, expected, pointer) in [
                (egui::Modifiers::NONE, OpenTarget::Tab, false),
                (egui::Modifiers::CTRL, OpenTarget::Window, false),
                (egui::Modifiers::ALT, OpenTarget::Replace, false),
                (egui::Modifiers::NONE, OpenTarget::Tab, true),
                (egui::Modifiers::CTRL, OpenTarget::Window, true),
                (egui::Modifiers::ALT, OpenTarget::Replace, true),
            ] {
                let context = crate::fonts::test_context();
                context.enable_accesskit();
                context.set_pixels_per_point(density);
                let folders: Vec<_> = (0..12)
                    .map(|i| std::path::PathBuf::from(format!("C:/folders/{i:02}")))
                    .collect();
                let files: Vec<_> = (0..12)
                    .map(|i| std::path::PathBuf::from(format!("C:/files/{i:02}.png")))
                    .collect();
                let empty = std::cell::Cell::new(false);
                let mut time = 0.0;
                let mut frame = |events| {
                    time += 0.1;
                    let mut recent = MenuData {
                        folders: if empty.get() { &[] } else { &folders },
                        files: if empty.get() { &[] } else { &files },
                        action: None,
                        ..Default::default()
                    };
                    let output = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(960.0, 760.0),
                            )),
                            events,
                            time: Some(time),
                            ..Default::default()
                        },
                        |ui| {
                            ui.menu_button("Menu", |ui| {
                                show_section_with_recent(
                                    ui,
                                    CommandContext::default(),
                                    &ShortcutBindings::default(),
                                    Some(Section::File),
                                    &mut recent,
                                );
                            });
                        },
                    );
                    (output, recent.action)
                };
                let node = |output: &egui::FullOutput, label: &str| {
                    output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("tree")
                        .nodes
                        .iter()
                        .find(|(_, n)| {
                            n.label()
                                .is_some_and(|text| text.trim_end_matches('⏵').trim() == label)
                        })
                        .unwrap_or_else(|| {
                            panic!(
                                "node {label}: {:?}",
                                output
                                    .platform_output
                                    .accesskit_update
                                    .as_ref()
                                    .expect("tree")
                                    .nodes
                                    .iter()
                                    .filter_map(|(_, n)| n.label())
                                    .collect::<Vec<_>>()
                            )
                        })
                        .0
                };
                let action = |target, action| {
                    egui::Event::AccessKitActionRequest(ActionRequest {
                        target_tree: TreeId::ROOT,
                        target_node: target,
                        action,
                        data: None,
                    })
                };
                for _ in 0..3 {
                    frame(vec![]);
                }
                let output = frame(vec![]).0;
                frame(vec![action(node(&output, "Menu"), Action::Click)]);
                let output = frame(vec![]).0;
                frame(vec![action(node(&output, "Open Recent"), Action::Click)]);
                let output = frame(vec![]).0;
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("menu tree");
                let labels: Vec<_> = tree.nodes.iter().filter_map(|(_, n)| n.label()).collect();
                let folder = folders[0].display().to_string();
                let file = files[0].display().to_string();
                let top = |label: &str| {
                    tree.nodes
                        .iter()
                        .find(|(_, n)| n.label() == Some(label))
                        .expect("entry")
                        .1
                        .bounds()
                        .expect("bounds")
                        .y0
                };
                assert!(top(&folder) < top(&file), "folders precede files visually");
                for absent in [&folders[10], &files[10]] {
                    assert!(
                        !labels.contains(&absent.display().to_string().as_str()),
                        "ten per menu group"
                    );
                }
                node(&output, "Clear Recently Opened");
                let target = node(&output, &file);
                let result = if pointer {
                    let pos = text_position(&output, &file).expect("file text");
                    let button = |pressed| egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers,
                    };
                    frame(vec![egui::Event::PointerMoved(pos), button(true)]);
                    frame(vec![button(false)]).1
                } else {
                    frame(vec![action(target, Action::Focus)]);
                    frame(vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }])
                    .1
                };
                assert_eq!(
                    result,
                    Some(RecentAction::Open(
                        files[0].clone(),
                        towavue_runtime_windows::RecentKind::File,
                        expected
                    ))
                );
                for label in ["Menu", "Open Recent"] {
                    let output = frame(vec![]).0;
                    frame(vec![action(node(&output, label), Action::Click)]);
                    frame(vec![]);
                }
                let output = frame(vec![]).0;
                assert_eq!(
                    frame(vec![action(
                        node(&output, "Clear Recently Opened"),
                        Action::Click
                    )])
                    .1,
                    Some(RecentAction::Clear)
                );
                empty.set(true);
                let output = frame(vec![]).0;
                frame(vec![action(node(&output, "Menu"), Action::Click)]);
                let output = frame(vec![]).0;
                let disabled = node(&output, "Open Recent");
                assert!(
                    output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("accessibility tree")
                        .nodes
                        .iter()
                        .find(|(id, _)| *id == disabled)
                        .expect("Open Recent row")
                        .1
                        .is_disabled()
                );
                frame(vec![action(disabled, Action::Click)]);
                let output = frame(vec![]).0;
                assert!(
                    !output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("accessibility tree")
                        .nodes
                        .iter()
                        .any(|(_, n)| n.label() == Some("Clear Recently Opened"))
                );
            }
        }
    }

    #[test]
    fn keyboard_stays_in_menu_tree_and_scrolls_to_enabled_items() {
        let context = crate::fonts::test_context();
        let shortcuts = ShortcutBindings::default();
        let mut time = 0.0;
        let mut frame = |events| {
            let mut chosen = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 300.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.menu_button("Menu", |ui| {
                        if let Some(command) = show(ui, CommandContext::default(), &shortcuts) {
                            chosen.push(command);
                        }
                    });
                    assert!(!ui.button("Background action").clicked());
                },
            );
            time += 0.1;
            (output, chosen)
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let key = |key, shift| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                shift,
                ..Default::default()
            },
        };
        frame(vec![key(egui::Key::Tab, false)]);
        frame(vec![key(egui::Key::Enter, false)]);
        let mut navigate = |key_code, shift, label| {
            let (_, chosen) = frame(vec![
                key(key_code, shift),
                egui::Event::PointerMoved(egui::pos2(479.0, 1.0)),
            ]);
            assert!(chosen.is_empty());
            for _ in 0..15 {
                assert!(frame(vec![]).1.is_empty());
            }
            let (output, chosen) = frame(vec![]);
            assert!(chosen.is_empty());
            let position = text_position(&output, label)
                .unwrap_or_else(|| panic!("{label} is visible after {key_code:?}"));
            let focused = context
                .memory(|memory| memory.focused())
                .expect("menu focus");
            let response = context.read_response(focused).expect("focused response");
            let rect = context
                .layer_transform_to_global(response.layer_id)
                .unwrap_or_default()
                * response.rect;
            assert!(
                rect.contains(position),
                "focus belongs to {label} after {key_code:?}: {rect:?} vs {position:?}"
            );
            assert!(
                rect.top() >= 0.0 && rect.bottom() <= 300.0,
                "focused {label} is visible: {rect:?}"
            );
            assert!(
                frame(vec![egui::Event::PointerMoved(egui::pos2(478.0, 2.0))])
                    .1
                    .is_empty()
            );
            assert_eq!(
                context.memory(|memory| memory.focused()),
                Some(focused),
                "pointer motion keeps the keyboard selection on {label}"
            );
        };
        navigate(egui::Key::ArrowDown, false, "File");
        navigate(egui::Key::ArrowRight, false, "Open file");
        navigate(egui::Key::ArrowDown, false, "Open folder");
        navigate(egui::Key::ArrowDown, false, "Open Gallery tab");
        navigate(egui::Key::ArrowDown, false, "Open Reference");
        // Empty Open Recent is skipped by keyboard navigation.
        navigate(egui::Key::ArrowDown, false, "Search files and folders");
        navigate(egui::Key::ArrowDown, false, "Search folders");
        navigate(egui::Key::ArrowDown, false, "Search Everything");
        navigate(egui::Key::ArrowDown, false, "Close tab");
        navigate(egui::Key::ArrowDown, false, "Reopen closed tab");
        navigate(
            egui::Key::ArrowDown,
            false,
            "Use Everything for file dialogs",
        );
        navigate(egui::Key::ArrowDown, false, "Tab icons");
        navigate(egui::Key::ArrowDown, false, "Group dropped images");
        navigate(
            egui::Key::ArrowDown,
            false,
            "Reuse tabs for files in the same folder",
        );
        navigate(egui::Key::ArrowDown, false, "Keyboard Shortcuts");
        navigate(egui::Key::ArrowDown, false, "Reload keyboard shortcuts");
        navigate(egui::Key::Tab, false, "Open file");
        navigate(egui::Key::ArrowLeft, false, "File");
        navigate(egui::Key::ArrowDown, false, "Edit");
        navigate(egui::Key::ArrowRight, false, "Paste image");
        navigate(egui::Key::ArrowLeft, false, "Edit");
        navigate(egui::Key::ArrowDown, false, "View");
        navigate(egui::Key::ArrowRight, false, "Toggle fullscreen");
        navigate(egui::Key::ArrowDown, false, "Toggle expanded media area");
        navigate(egui::Key::ArrowDown, false, "On window resize");
        navigate(egui::Key::ArrowDown, false, "Transparency background");
        navigate(egui::Key::ArrowRight, false, "Off");
        navigate(egui::Key::ArrowDown, false, "On");
        navigate(egui::Key::ArrowLeft, false, "Transparency background");
        navigate(egui::Key::ArrowDown, false, "Seek interval");
        navigate(egui::Key::ArrowDown, false, "Long seek multiplier");
        navigate(egui::Key::ArrowDown, false, "Show bar on fullscreen seek");
        navigate(egui::Key::ArrowRight, false, "Off");
        navigate(egui::Key::ArrowDown, false, "On");
        navigate(egui::Key::ArrowLeft, false, "Show bar on fullscreen seek");
        navigate(egui::Key::ArrowDown, false, "Listening volume step");
        navigate(egui::Key::ArrowRight, false, "2%");
        navigate(egui::Key::ArrowDown, false, "5%");
        navigate(egui::Key::ArrowLeft, false, "Listening volume step");
        navigate(egui::Key::ArrowLeft, false, "View");
        navigate(egui::Key::ArrowRight, false, "Toggle fullscreen");
        navigate(egui::Key::Tab, true, "Language");
        navigate(egui::Key::ArrowRight, false, "English");
        navigate(egui::Key::ArrowLeft, false, "Language");
        navigate(egui::Key::Tab, true, "Image jump");
        navigate(egui::Key::Tab, true, "Show command palette");
        assert_eq!(
            frame(vec![key(egui::Key::Enter, false)]).1,
            [ToggleCommandPalette]
        );
        assert!(text_position(&frame(vec![]).0, "File").is_none());
        assert!(click(&mut frame, egui::pos2(20.0, 15.0)).is_empty());
        // Search -> Help -> View.
        frame(vec![key(egui::Key::ArrowUp, false)]);
        frame(vec![key(egui::Key::ArrowUp, false)]);
        frame(vec![key(egui::Key::ArrowRight, false)]);
        for _ in 0..15 {
            frame(vec![]);
        }
        let (output, chosen) = frame(vec![]);
        assert!(chosen.is_empty());
        assert!(
            text_position(&output, "Toggle fullscreen").is_some(),
            "reopened submenu scrolls back to its focused first item"
        );
        frame(vec![key(egui::Key::Escape, false)]);
        assert!(text_position(&frame(vec![]).0, "File").is_none());
        assert!(click(&mut frame, egui::pos2(20.0, 15.0)).is_empty());
        frame(vec![key(egui::Key::ArrowUp, false)]);
        frame(vec![key(egui::Key::ArrowRight, false)]);
        for _ in 0..15 {
            frame(vec![]);
        }
        assert!(text_position(&frame(vec![]).0, "Getting started").is_some());
        assert_eq!(frame(vec![key(egui::Key::Enter, false)]).1, [Welcome]);
        assert!(click(&mut frame, egui::pos2(20.0, 15.0)).is_empty());
        frame(vec![key(egui::Key::ArrowUp, false)]);
        frame(vec![key(egui::Key::ArrowRight, false)]);
        frame(vec![key(egui::Key::ArrowDown, false)]);
        for _ in 0..15 {
            frame(vec![]);
        }
        assert!(text_position(&frame(vec![]).0, "Show licenses and sources").is_some());
        assert_eq!(frame(vec![key(egui::Key::Enter, false)]).1, [ShowLicenses]);
    }

    #[test]
    fn menu_opens_and_dispatches_file_action() {
        let context = crate::fonts::test_context();
        context.global_style_mut(crate::chrome::style);
        let mut shortcuts = ShortcutBindings::default();
        shortcuts.set(OpenFile, "Ctrl+K Ctrl+O".parse().expect("custom shortcut"));
        shortcuts.set(ExportAs, "Ctrl+Alt+E".parse().expect("disabled shortcut"));
        shortcuts.set(
            OpenReference,
            "Ctrl+Alt+R".parse().expect("reference shortcut"),
        );
        // Keep the disabled Save As row visible while View still requires scrolling.
        let height = 16.0 * (crate::chrome::CONTROL_HEIGHT + crate::chrome::ITEM_GAP);
        let mut time = 0.0;
        let mut frame = |events| {
            let mut chosen = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, height),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.menu_button("Menu", |ui| {
                        if let Some(command) = show(ui, CommandContext::default(), &shortcuts) {
                            chosen.push(command);
                        }
                    });
                },
            );
            time += 0.1;
            (output, chosen)
        };
        for _ in 0..3 {
            frame(Vec::new());
        }
        click(&mut frame, egui::pos2(20.0, 15.0));
        let (output, _) = frame(Vec::new());
        let file = text_position(&output, "File").expect("File category is visible");
        assert!(text_position(&output, "Image jump").is_none());
        for title in ["Edit", "View", "Help"] {
            assert!(text_position(&output, title).is_some());
        }
        click(&mut frame, file);
        let (output, _) = frame(Vec::new());
        let open = text_position(&output, "Open file").expect("Open command is visible");
        let shortcut = text_position(&output, "Ctrl+K Ctrl+O").expect("custom shortcut is visible");
        assert!(shortcut.x > open.x);
        assert!(text_position(&output, "Open Reference").is_some());
        let export = text_position(&output, "Save as").expect("disabled export stays discoverable");
        let color = |output: &egui::FullOutput, label: &str| {
            let shape = output.shapes.iter().find(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)).expect("menu text");
            context
                .tessellate(vec![shape.clone()], output.pixels_per_point)
                .into_iter()
                .find_map(|shape| match shape.primitive {
                    egui::epaint::Primitive::Mesh(mesh) => {
                        mesh.vertices.first().map(|vertex| vertex.color)
                    }
                    _ => None,
                })
                .expect("painted text color")
        };
        let disabled = color(&output, "Save as");
        assert_eq!(disabled, crate::chrome::DISABLED);
        assert_eq!(color(&output, "Ctrl+K Ctrl+O"), disabled);
        assert_eq!(
            color(&output, "Ctrl+Alt+E"),
            disabled,
            "disabled shortcut is not dimmed twice"
        );
        let hovered = frame(vec![egui::Event::PointerMoved(open)]).0;
        assert_eq!(
            color(&hovered, "Ctrl+K Ctrl+O"),
            crate::chrome::FAINT,
            "hover brightens the enabled shortcut"
        );
        assert!(
            click(&mut frame, export).is_empty(),
            "no media means no export action"
        );
        frame(Vec::new());
        click(&mut frame, egui::pos2(20.0, 15.0));
        frame(Vec::new());
        click(&mut frame, file);
        let (output, _) = frame(Vec::new());
        let open = text_position(&output, "Open file").expect("reopened File menu");
        assert_eq!(click(&mut frame, open), [OpenFile]);
        let (output, _) = frame(Vec::new());
        assert!(
            text_position(&output, "File").is_none(),
            "choosing a command closes the menu tree"
        );
        click(&mut frame, egui::pos2(20.0, 15.0));
        let (output, _) = frame(Vec::new());
        click(
            &mut frame,
            text_position(&output, "View").expect("View category"),
        );
        let (output, _) = frame(Vec::new());
        let top = text_position(&output, "Play or pause").expect("top of View menu");
        assert!(text_position(&output, "Show command palette").is_none());
        frame(vec![egui::Event::PointerMoved(top)]);
        frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -10_000.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }]);
        for _ in 0..20 {
            frame(Vec::new());
        }
        let (output, _) = frame(Vec::new());
        let last = text_position(&output, "Show command palette")
            .expect("scroll exposes last View command");
        assert!(last.y < height - 50.0);
        assert_eq!(click(&mut frame, last), [ToggleCommandPalette]);
        frame(vec![]);
        click(&mut frame, egui::pos2(20.0, 15.0));
        let (output, _) = frame(vec![]);
        let search = text_position(&output, "Search").expect("root search");
        let file_y = text_position(&output, "File").expect("File").y;
        let edit_y = text_position(&output, "Edit").expect("Edit").y;
        let view_y = text_position(&output, "View").expect("View").y;
        let help_y = text_position(&output, "Help").expect("Help").y;
        let pitch = edit_y - file_y;
        assert!(file_y - search.y > pitch);
        assert!((help_y - view_y - pitch).abs() < 1.0);
        assert!((view_y - edit_y - pitch).abs() < 1.0);
        assert_eq!(click(&mut frame, search), [ToggleCommandPalette]);
        assert!(text_position(&frame(vec![]).0, "Search").is_none());

        click(&mut frame, egui::pos2(20.0, 15.0));
        click(&mut frame, file);
        let parent = text_position(&frame(vec![]).0, "Open Reference").expect("Reference menu");
        click(&mut frame, parent);
        let (output, _) = frame(vec![]);
        let new = text_position(&output, "New Reference").expect("new reference row");
        assert_eq!(color(&output, "Ctrl+Alt+R"), disabled);
        let hovered = frame(vec![egui::Event::PointerMoved(new)]).0;
        assert_eq!(color(&hovered, "Ctrl+Alt+R"), crate::chrome::FAINT);
        assert_eq!(click(&mut frame, new), [OpenReference]);
    }

    fn text_position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text)
                if text.galley.text() == label
                    && shape
                        .clip_rect
                        .contains(text.pos + text.galley.size() / 2.0) =>
            {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        })
    }

    fn click(
        frame: &mut impl FnMut(Vec<egui::Event>) -> (egui::FullOutput, Vec<CommandId>),
        pos: egui::Pos2,
    ) -> Vec<CommandId> {
        frame(vec![egui::Event::PointerMoved(pos)]);
        let mut chosen = Vec::new();
        for pressed in [true, false] {
            chosen.extend(
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }])
                .1,
            );
        }
        chosen
    }

    #[test]
    fn image_jump_aspect_and_rotation_menus_scroll_and_dispatch_the_selected_command() {
        for (category, steps, leading, prefix, expected, kind) in [
            (
                "Video seek",
                2,
                0,
                "seek_video_",
                SeekVideo90,
                towavue_core::MediaKind::Video,
            ),
            (
                "Image jump",
                2,
                0,
                "jump_images_",
                JumpImagesForward10,
                towavue_core::MediaKind::Image,
            ),
            (
                "Edit",
                1,
                8,
                "select_aspect_",
                SelectAspectNineSixteen,
                towavue_core::MediaKind::Image,
            ),
            (
                "Edit",
                1,
                4,
                "free_rotate_image",
                FreeRotateImage,
                towavue_core::MediaKind::Image,
            ),
            (
                "Edit",
                1,
                3,
                "free_rotate_video",
                FreeRotateVideo,
                towavue_core::MediaKind::Video,
            ),
            (
                "Edit",
                1,
                2,
                "resize_video",
                ResizeVideo,
                towavue_core::MediaKind::Video,
            ),
            (
                "View",
                2,
                15,
                "step_audio_",
                StepAudioForward,
                towavue_core::MediaKind::Audio,
            ),
            (
                "File",
                0,
                4,
                "export_audio",
                ExportAudio,
                towavue_core::MediaKind::Video,
            ),
            (
                "File",
                0,
                5,
                "export_frame",
                ExportFrame,
                towavue_core::MediaKind::Video,
            ),
            (
                "File",
                0,
                5,
                "audio_export_options",
                AudioExportOptions,
                towavue_core::MediaKind::Video,
            ),
            (
                "File",
                0,
                4,
                "audio_export_options",
                AudioExportOptions,
                towavue_core::MediaKind::Audio,
            ),
            (
                "File",
                0,
                6,
                "metadata_export_options",
                MetadataExportOptions,
                towavue_core::MediaKind::Video,
            ),
            (
                "File",
                0,
                5,
                "metadata_export_options",
                MetadataExportOptions,
                towavue_core::MediaKind::Audio,
            ),
            (
                "File",
                0,
                4,
                "metadata_export_options",
                MetadataExportOptions,
                towavue_core::MediaKind::Image,
            ),
        ] {
            let context = crate::fonts::test_context();
            let shortcuts = crate::shortcuts::defaults();
            let mut time = 0.0;
            let mut frame = |events| {
                let mut chosen = Vec::new();
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(640.0, 300.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.menu_button("Menu", |ui| {
                            if let Some(command) = show(
                                ui,
                                CommandContext {
                                    media_kind: Some(kind),
                                    has_video_frame: expected == ExportFrame,
                                    timeline_open: kind == towavue_core::MediaKind::Video,
                                    ..Default::default()
                                },
                                &shortcuts,
                            ) {
                                chosen.push(command);
                            }
                        });
                        assert!(!ui.button("Background action").clicked());
                    },
                );
                time += 0.1;
                (output, chosen)
            };
            let key = |key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            for _ in 0..3 {
                frame(vec![]);
            }
            assert!(click(&mut frame, egui::pos2(20.0, 15.0)).is_empty());
            frame(vec![]);
            // The first Down selects Search above the section list.
            frame(vec![key(egui::Key::ArrowDown)]);
            for _ in 0..=steps {
                frame(vec![key(egui::Key::ArrowDown)]);
            }
            frame(vec![key(egui::Key::ArrowRight)]);
            if category == "Video seek" {
                for step in 0..30 {
                    // Video seek can now fall below the initial viewport.
                    // Let the keyboard reveal settle before moving again.
                    for _ in 0..15 {
                        assert!(frame(vec![]).1.is_empty());
                    }
                    let (output, _) = frame(vec![]);
                    let focused = context
                        .memory(|memory| memory.focused())
                        .and_then(|id| context.read_response(id));
                    if let Some(position) = text_position(&output, "Video seek")
                        && focused.is_some_and(|response| {
                            let rect = context
                                .layer_transform_to_global(response.layer_id)
                                .unwrap_or_default()
                                * response.rect;
                            rect.contains(position)
                        })
                    {
                        break;
                    }
                    assert!(step < 29, "video seek submenu receives keyboard focus");
                    frame(vec![key(egui::Key::ArrowDown)]);
                }
                frame(vec![key(egui::Key::ArrowRight)]);
            }
            if category == "Image jump" {
                // Skip the final Language submenu, then enter Image jump.
                for _ in 0..2 {
                    frame(vec![egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::SHIFT,
                    }]);
                }
                frame(vec![key(egui::Key::ArrowRight)]);
            }
            for _ in
                0..leading + usize::from(category == "Edit") + 6 * usize::from(category == "File")
            {
                frame(vec![key(egui::Key::ArrowDown)]);
            }
            for (index, definition) in command_definitions()
                .iter()
                .filter(|definition| definition.id.as_str().starts_with(prefix))
                .enumerate()
            {
                if index != 0 {
                    frame(vec![key(egui::Key::ArrowDown)]);
                }
                for _ in 0..15 {
                    assert!(frame(vec![]).1.is_empty());
                }
                let (output, chosen) = frame(vec![]);
                assert!(chosen.is_empty());
                let position = text_position(&output, definition.title).unwrap_or_else(|| {
                    panic!(
                        "focused command is visible: {category} / {}",
                        definition.title
                    )
                });
                let focused = context.memory(|memory| memory.focused()).expect("focus");
                let response = context.read_response(focused).expect("response");
                let rect = context
                    .layer_transform_to_global(response.layer_id)
                    .unwrap_or_default()
                    * response.rect;
                assert!(
                    rect.contains(position),
                    "{} has focus: {rect:?} vs {position:?}",
                    definition.title
                );
            }
            assert_eq!(frame(vec![key(egui::Key::Enter)]).1, [expected]);
            assert!(text_position(&frame(vec![]).0, category).is_none());
        }
    }

    #[test]
    fn every_menu_command_has_exactly_one_leaf_location() {
        // Language and Clear Recently Opened are rendered inside dynamic menus.
        let mut placed = BTreeSet::from([DisplayLanguage, ClearRecentlyOpened]);
        assert_eq!(
            MENUS
                .iter()
                .map(|(title, _)| title.in_language(towavue_core::localization::Language::English))
                .collect::<Vec<_>>(),
            ["File", "Edit", "View", "Image jump", "Video seek", "Help"]
        );
        for (_, groups) in MENUS {
            assert!(!groups.is_empty());
            for group in *groups {
                assert!(!group.is_empty());
                for command in *group {
                    if *command == LoadSubtitles {
                        // These commands correspond to the dynamic menu’s controls.
                        for child in [
                            LoadSubtitles,
                            ToggleSubtitles,
                            SubtitleTextSize,
                            SubtitlePosition,
                            SubtitleTiming,
                            SubtitleOriginalPosition,
                        ] {
                            assert!(placed.insert(child), "duplicate subtitle command");
                        }
                    } else if let Some((_, rows)) = choices::options(*command) {
                        if matches!(
                            command,
                            ToggleImageInterpolation
                                | ToggleImageMinification
                                | ToggleFullscreenSeekBar
                                | ToggleEverythingDialogs
                                | ToggleTabIcons
                                | ToggleTransparencyBackground
                                | ToggleGroupDroppedImages
                        ) {
                            assert_eq!(rows.len(), 2);
                            assert_ne!(rows[0].1, rows[1].1);
                            assert!(rows.iter().all(|(child, _)| child == command));
                            assert!(placed.insert(*command), "duplicate toggle");
                        } else {
                            for (child, _) in rows {
                                assert!(
                                    placed.insert(*child),
                                    "duplicate choice command: {child:?}"
                                );
                            }
                        }
                    } else {
                        assert!(
                            placed.insert(*command),
                            "duplicate menu command: {command:?}"
                        );
                    }
                }
            }
        }
        assert_eq!(
            placed,
            command_definitions()
                .iter()
                .map(|definition| definition.id)
                .filter(|id| !matches!(
                    id,
                    CycleVolumeStep | CycleAudioRepeat | ToggleReuseFolderTab
                ))
                .collect()
        );
    }
}
