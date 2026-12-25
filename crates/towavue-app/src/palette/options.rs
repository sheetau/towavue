use super::*;
use towavue_core::{AudioTrackSelection, TabId};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Pin(crate::menu::pins::Action),
    Command(CommandId),
    Order(bool, towavue_core::ListingOrder),
    Language(localization::Language),
    Number(numeric_value::Field, i32),
    Audio(AudioTrackSelection),
    Video(towavue_core::VideoTrackId),
    Subtitle(crate::subtitles::Action),
}

pub(crate) struct OptionRow {
    pub label: String,
    pub value: Value,
    pub current: bool,
}

pub(super) struct Step {
    command: CommandId,
    pub(super) title: String,
    owner: (Option<TabId>, u64),
    rows: Vec<OptionRow>,
    selected: Option<usize>,
    previous_query: String,
    pins: Option<std::sync::Arc<Vec<std::path::PathBuf>>>,
}

pub(crate) fn group(command: CommandId) -> bool {
    matches!(
        command,
        CommandId::PinnedFolders
            | CommandId::MediaOrder
            | CommandId::DirectoryOrder
            | CommandId::FilmstripBottom
            | CommandId::ToggleReuseFolderTab
            | CommandId::CycleVolumeStep
            | CommandId::CycleAudioRepeat
            | CommandId::ResizeViewFit
            | CommandId::ExportQualityHigh
            | CommandId::CycleAudioTrack
            | CommandId::CycleVideoTrack
            | CommandId::DisplayLanguage
            | CommandId::SeekStep
            | CommandId::SeekMultiplier
            | CommandId::SubtitleTextSize
            | CommandId::SubtitlePosition
            | CommandId::SubtitleTiming
            | CommandId::LoadSubtitles
    )
}

pub(super) fn child(command: CommandId) -> bool {
    matches!(
        command,
        CommandId::FilmstripTop
            | CommandId::FilmstripLeft
            | CommandId::FilmstripRight
            | CommandId::ReuseFolderTabOff
            | CommandId::ReuseFolderTabAll
            | CommandId::ReuseFolderTabSameKind
            | CommandId::VolumeStepTwo
            | CommandId::VolumeStepFive
            | CommandId::VolumeStepTen
            | CommandId::AudioRepeatOff
            | CommandId::AudioRepeatAll
            | CommandId::AudioRepeatOne
            | CommandId::AudioStopAfterTrack
            | CommandId::ResizeViewKeepArea
            | CommandId::ResizeViewKeepScale
            | CommandId::ExportQualityBalanced
            | CommandId::ExportQualitySmaller
    )
}

pub(super) fn title(command: CommandId, language: localization::Language) -> Option<&'static str> {
    Some(
        match command {
            CommandId::PinnedFolders => Text::PinnedFolders,
            CommandId::MediaOrder => Text::MediaOrder,
            CommandId::DirectoryOrder => Text::DirectoryOrder,
            CommandId::FilmstripBottom => Text::FilmstripPosition,
            CommandId::ToggleReuseFolderTab => Text::CommandToggleReuseFolderTab,
            CommandId::CycleVolumeStep => Text::ListeningVolumeStep,
            CommandId::CycleAudioRepeat => Text::AudioRepeat,
            CommandId::ResizeViewFit => Text::ViewResizeBehavior,
            CommandId::ExportQualityHigh => Text::ExportQuality,
            CommandId::CycleAudioTrack => Text::AudioTracks,
            CommandId::CycleVideoTrack => Text::VideoTracks,
            CommandId::DisplayLanguage => Text::DisplayLanguage,
            CommandId::SeekStep => Text::CommandSeekStep,
            CommandId::SeekMultiplier => Text::CommandSeekMultiplier,
            CommandId::SubtitleTextSize => Text::SubtitleFontSize,
            CommandId::SubtitlePosition => Text::SubtitleVerticalPosition,
            CommandId::SubtitleTiming => Text::SubtitleDelay,
            CommandId::LoadSubtitles => Text::Subtitles,
            _ => return None,
        }
        .in_language(language),
    )
}

impl CommandPalette {
    pub(crate) fn sync_pins(&mut self, pins: std::sync::Arc<Vec<std::path::PathBuf>>) {
        let Some(step) = self
            .step
            .as_mut()
            .filter(|s| s.command == CommandId::PinnedFolders)
        else {
            return;
        };
        if step
            .pins
            .as_ref()
            .is_some_and(|old| std::sync::Arc::ptr_eq(old, &pins))
        {
            return;
        }
        let old = step
            .selected
            .and_then(|index| step.rows.get(index))
            .map(|row| row.value.clone());
        step.rows = pins
            .iter()
            .map(|path| OptionRow {
                label: crate::folder_navigation::folder_name(path),
                value: Value::Pin(crate::menu::pins::Action::Open(path.clone(), false)),
                current: false,
            })
            .collect();
        step.selected = step
            .rows
            .iter()
            .position(|row| Some(&row.value) == old.as_ref())
            .or((!pins.is_empty()).then_some(0));
        step.pins = Some(pins);
    }
    pub(crate) fn options_command(&self) -> Option<CommandId> {
        self.step.as_ref().map(|step| step.command)
    }
    pub(crate) fn begin_options(
        &mut self,
        command: CommandId,
        language: localization::Language,
        owner: (Option<TabId>, u64),
        rows: Vec<OptionRow>,
    ) {
        let selected = rows
            .iter()
            .position(|row| row.current)
            .or((!rows.is_empty()).then_some(0));
        self.step = Some(Step {
            command,
            title: title(command, language).unwrap_or_default().into(),
            owner,
            rows,
            selected,
            previous_query: std::mem::take(&mut self.query),
            pins: None,
        });
        self.fresh = true;
        self.clear_preview();
    }

    pub(crate) fn options_owner_matches(&self, owner: (Option<TabId>, u64)) -> bool {
        self.step.as_ref().is_none_or(|step| step.owner == owner)
    }

    pub(super) fn back(&mut self) {
        if let Some(step) = self.step.take() {
            self.query = step.previous_query;
            self.selected_command = Some(step.command);
            self.fresh = true;
        }
    }

    pub(super) fn show_options(
        &mut self,
        ui: &mut egui::Ui,
        navigation: Navigation,
        enter: bool,
        query_changed: bool,
    ) -> Option<Choice> {
        let step = self.step.as_mut()?;
        if let Some(field) = numeric_value::Field::for_command(step.command) {
            let language = localization::language(ui.ctx());
            let Some(value) = field.parse(&self.query) else {
                row::heading(ui, field.hint().in_language(language));
                return None;
            };
            let label = format!(
                "{}  ·  {} {}",
                Text::Apply.in_language(language),
                field.format(value),
                field.unit()
            );
            let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), RESULT_HEIGHT));
            let background = ui.painter().add(egui::Shape::Noop);
            let response = row_button(ui, rect, true, egui::Atoms::new(label.as_str()))
                .help_text(field.hint().in_language(language));
            ui.painter()
                .set(background, row_background(ui, rect, &response, true));
            Hints::Number.paint(ui);
            return (enter || response.clicked())
                .then_some(Choice::Option(step.owner, Value::Number(field, value)));
        }
        let query = self.query.trim().to_lowercase();
        let matches: Vec<_> = step
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.label.to_lowercase().contains(&query))
            .collect();
        let current = step
            .selected
            .and_then(|selected| matches.iter().position(|(index, _)| *index == selected));
        let enabled = vec![true; matches.len()];
        let selected = navigate_enabled(
            current.or((!matches.is_empty()).then_some(0)),
            &enabled,
            navigation,
            self.list_height,
        );
        step.selected = selected.map(|row| matches[row].0);
        let mut chosen = enter
            .then_some(selected)
            .flatten()
            .map(|index| matches[index].1.value.clone());
        overlay_scroll_bar(ui);
        let output = egui::ScrollArea::vertical()
            .id_salt("palette-options")
            .auto_shrink([false, true])
            .min_scrolled_height(1.0)
            .max_height(Hints::list_height(ui, selected.is_some()))
            .show_popup_styled(ui, crate::chrome::PADDING as f32, |ui| {
                ui.spacing_mut().item_spacing.y = crate::chrome::ITEM_GAP;
                if matches.is_empty() {
                    let label = if step.command == CommandId::PinnedFolders && step.rows.is_empty()
                    {
                        Text::NoPinnedFolders
                    } else {
                        Text::NoMatchingCommands
                    };
                    row::heading(ui, localization::text(ui.ctx(), label));
                }
                for (index, (original, row)) in matches.iter().enumerate() {
                    let (_, rect) =
                        ui.allocate_space(egui::vec2(ui.available_width(), RESULT_HEIGHT));
                    let pin = match &row.value {
                        Value::Pin(crate::menu::pins::Action::Open(path, _)) => Some(path),
                        _ => None,
                    };
                    let mut row_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("option-row", *original, pin))
                            .max_rect(rect),
                    );
                    let ui = &mut row_ui;
                    let selected = selected == Some(index);
                    let atoms = egui::Atoms::new((
                        highlight::label(
                            &row.label,
                            &query,
                            crate::chrome::TEXT_MD,
                            egui::Color32::PLACEHOLDER,
                        ),
                        egui::Atom::grow(),
                        egui::Atom::default().atom_size(egui::Vec2::splat(20.0)),
                    ));
                    let background = ui.painter().add(egui::Shape::Noop);
                    let response = ui
                        .push_id(("palette-option", *original), |ui| {
                            row_button(
                                ui,
                                rect.with_max_x(
                                    rect.right()
                                        - crate::chrome::ITEM_PADDING as f32
                                        - if pin.is_some() { 20. } else { 0. },
                                ),
                                selected,
                                atoms,
                            )
                        })
                        .inner;
                    ui.painter()
                        .set(background, row_background(ui, rect, &response, selected));
                    if let Some(path) = pin {
                        let right = rect.right() - crate::chrome::ITEM_PADDING as f32;
                        let button = crate::browser_controls::folder_pin(
                            ui,
                            rect.with_min_x(right - 20.).with_max_x(right),
                            path,
                        );
                        response.clone().help_path(path);
                        if button.clicked() && !query_changed {
                            chosen =
                                Some(Value::Pin(crate::menu::pins::Action::Unpin(path.clone())));
                        } else if response.middle_clicked() && !query_changed {
                            chosen = Some(Value::Pin(crate::menu::pins::Action::Open(
                                path.clone(),
                                true,
                            )));
                        }
                    } else if crate::hover_help::row_elided(&response) {
                        response.clone().help_text(&row.label);
                    }
                    if pin.is_none() && row.current {
                        crate::fluent::paint(
                            ui,
                            egui::Rect::from_center_size(
                                egui::pos2(
                                    rect.right() - crate::chrome::ITEM_PADDING as f32 - 10.0,
                                    rect.center().y,
                                ),
                                egui::Vec2::splat(crate::chrome::ICON_SIZE),
                            ),
                            crate::fluent::Kind::Checkmark,
                            if selected {
                                crate::chrome::FOREGROUND
                            } else {
                                crate::chrome::MUTED
                            },
                        );
                    }
                    if selected && (navigation.moved() || query_changed) {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() && !query_changed {
                        chosen = Some(row.value.clone());
                    }
                }
            });
        self.list_height = output.inner_rect.height();
        if selected.is_some() {
            Hints::Option {
                pins: step.command == CommandId::PinnedFolders,
            }
            .paint(ui);
        }
        chosen.map(|value| Choice::Option(step.owner, value))
    }
}

impl<N: Fn(crate::AppEvent) + Send + Sync + 'static> crate::Application<N> {
    pub(crate) fn begin_palette_options(&mut self, command: CommandId) -> bool {
        use CommandId::*;
        if !group(command) {
            return false;
        }
        let language = self.language();
        let mut rows = Vec::new();
        if let Some((_, options)) = crate::menu::choices::options(command) {
            let selected = match command {
                FilmstripBottom => self.filmstrip_position(),
                CycleVolumeStep => match self.volume_step_percent {
                    5 => VolumeStepFive,
                    10 => VolumeStepTen,
                    _ => VolumeStepTwo,
                },
                CycleAudioRepeat => match self.audio_mode().0 {
                    towavue_core::RepeatMode::Off => AudioRepeatOff,
                    towavue_core::RepeatMode::All => AudioRepeatAll,
                    towavue_core::RepeatMode::One => AudioRepeatOne,
                    towavue_core::RepeatMode::StopAfterTrack => AudioStopAfterTrack,
                },
                ToggleReuseFolderTab => match self.folder_tab_reuse_mode() {
                    1 => ReuseFolderTabAll,
                    2 => ReuseFolderTabSameKind,
                    _ => ReuseFolderTabOff,
                },
                ResizeViewFit => self.view_resize_mode.command(),
                ExportQualityHigh => match self.video_export_quality() {
                    towavue_runtime_windows::VideoExportQuality::High => ExportQualityHigh,
                    towavue_runtime_windows::VideoExportQuality::Balanced => ExportQualityBalanced,
                    towavue_runtime_windows::VideoExportQuality::Smaller => ExportQualitySmaller,
                },
                _ => command,
            };
            rows.extend(options.iter().map(|(command, label)| OptionRow {
                label: label.in_language(language).into(),
                value: Value::Command(*command),
                current: *command == selected,
            }));
        } else if matches!(command, MediaOrder | DirectoryOrder) {
            let folders = command == DirectoryOrder;
            let order = if folders {
                self.directory_order
            } else {
                self.media_order
            };
            for key in crate::menu::order_keys(folders) {
                let name = crate::menu::order_label(key).in_language(language);
                if key == towavue_core::OrderKey::Shell {
                    rows.push(OptionRow {
                        label: name.into(),
                        value: Value::Order(folders, towavue_core::ListingOrder { key, ..order }),
                        current: order.key == key,
                    });
                    continue;
                }
                for (direction, label) in crate::menu::ORDER_DIRECTIONS {
                    let choice = towavue_core::ListingOrder { key, direction };
                    rows.push(OptionRow {
                        label: format!("{name} · {}", label.in_language(language)),
                        value: Value::Order(folders, choice),
                        current: order == choice,
                    });
                }
            }
        } else if command == DisplayLanguage {
            rows.extend(crate::menu::LANGUAGES.map(|(choice, label)| OptionRow {
                label: label.in_language(language).into(),
                value: Value::Language(choice),
                current: self.language_settings.next == choice,
            }));
        } else if command == CycleVideoTrack {
            if let Some(session) = &self.session {
                let selected = self.video_selection().or(session.video_tracks().preferred);
                rows.extend(session.video_tracks().tracks.iter().enumerate().map(
                    |(index, track)| OptionRow {
                        label: crate::video_tracks::track_label(language, index, track),
                        value: Value::Video(track.id),
                        current: Some(track.id) == selected,
                    },
                ));
            }
        } else if command == CycleAudioTrack {
            let selection = self.audio_selection();
            rows.extend(
                [
                    (AudioTrackSelection::Default, Text::AudioTrackDefault),
                    (AudioTrackSelection::All, Text::AudioTrackAll),
                ]
                .map(|(value, label)| OptionRow {
                    label: label.in_language(language).into(),
                    value: Value::Audio(value),
                    current: value == selection,
                }),
            );
            if let Some(session) = &self.session {
                rows.extend(session.audio_tracks().tracks.iter().enumerate().map(
                    |(index, track)| {
                        let value = AudioTrackSelection::Track(track.id);
                        OptionRow {
                            label: crate::audio_preview::track_label(language, index, track),
                            value: Value::Audio(value),
                            current: value == selection,
                        }
                    },
                ));
            }
        } else if command == LoadSubtitles {
            use crate::subtitles::{Action, Selection};
            let settings = self.subtitle_settings();
            let mut tracks = vec![(
                Selection::None,
                Text::SubtitleNone.in_language(language).to_owned(),
            )];
            if let Some(path) = &settings.external {
                tracks.push((
                    Selection::External,
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ));
            }
            if let Some(session) = &self.session {
                tracks.extend(session.subtitle_tracks().iter().enumerate().map(
                    |(index, track)| {
                        (
                            Selection::Embedded(track.id),
                            crate::subtitles::track_label(language, index, track),
                        )
                    },
                ));
            }
            rows.extend(tracks.into_iter().map(|(selection, label)| OptionRow {
                label,
                value: Value::Subtitle(Action::Select(selection)),
                current: settings.selection == selection,
            }));
            rows.push(OptionRow {
                label: Text::CommandLoadSubtitles.in_language(language).into(),
                value: Value::Command(LoadSubtitles),
                current: false,
            });
        }
        self.palette.begin_options(
            command,
            language,
            (self.tabs.active_id(), self.media_generation),
            rows,
        );
        if command == PinnedFolders {
            self.palette.sync_pins(self.pinned_folders());
        }
        if let Some(field) = numeric_value::Field::for_command(command) {
            self.palette.query = field.format(field.initial(self));
        }
        self.request_redraw();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_options_match_the_menu_and_select_field_and_direction_in_one_step() {
        use towavue_core::{ListingOrder, OrderKey, SortDirection};
        let mut app = crate::Application::new(None, |_| {}).expect("app");
        let context = crate::fonts::test_context();
        let owner = (app.tabs.active_id(), app.media_generation);
        for (command, folders, count) in [
            (CommandId::MediaOrder, false, 13),
            (CommandId::DirectoryOrder, true, 9),
        ] {
            app.dispatch(command);
            let step = app.palette.step.as_ref().expect("order choices");
            assert_eq!(step.rows.len(), count);
            assert_eq!(step.rows.iter().filter(|r| r.current).count(), 1);
            assert!(step.rows[0].current);
            assert_eq!(
                step.rows.iter().any(|r| r.label.contains("Extension")),
                !folders
            );
            let order = ListingOrder {
                key: OrderKey::Created,
                direction: SortDirection::Descending,
            };
            app.palette.query = "created · descending".into();
            frame(&context, &mut app.palette, vec![]);
            assert_eq!(
                frame(&context, &mut app.palette, vec![key(egui::Key::Enter)]).0,
                Some(Choice::Option(owner, Value::Order(folders, order)))
            );
            app.handle_ui_action(crate::UiAction::SetListingOrder(folders, order));
            assert!(app.begin_palette_options(command));
            assert_eq!(
                app.palette
                    .step
                    .as_ref()
                    .expect("order choices")
                    .rows
                    .iter()
                    .find(|r| r.current)
                    .expect("selection")
                    .value,
                Value::Order(folders, order)
            );
            app.cancel_command_overlay();
        }
    }

    #[test]
    fn filmstrip_position_options_dispatch_without_shortcut_or_media() {
        let mut app = crate::Application::new(None, |_| {}).expect("app");
        for command in [
            CommandId::FilmstripBottom,
            CommandId::FilmstripTop,
            CommandId::FilmstripLeft,
            CommandId::FilmstripRight,
        ] {
            app.dispatch(command);
            assert_eq!(app.filmstrip_position(), command);
            assert!(app.begin_palette_options(CommandId::FilmstripBottom));
            let step = app.palette.step.as_ref().expect("position choices");
            assert_eq!(step.rows.len(), 4);
            let selected = step
                .rows
                .iter()
                .filter(|row| row.current)
                .collect::<Vec<_>>();
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].value, Value::Command(command));
        }
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn frame(
        context: &egui::Context,
        palette: &mut CommandPalette,
        events: Vec<egui::Event>,
    ) -> (Option<Choice>, bool) {
        let mut result = None;
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |_| {
                result = Some(palette.show_with_sources(
                    context,
                    CommandContext::default(),
                    &crate::shortcuts::defaults(),
                    0.0,
                    OpenSources::default(),
                ))
            },
        );
        result.expect("frame")
    }

    #[test]
    fn pinned_folders_follow_live_changes_and_open_the_selected_path_without_checks() {
        use crate::menu::pins::Action;
        let mut app = crate::Application::new(None, |_| {}).expect("app");
        let first = std::path::PathBuf::from("C:/one/Folder");
        let second = std::path::PathBuf::from("C:/two/Folder");
        app.local_pins = std::sync::Arc::new(vec![first.clone(), second.clone()]);
        app.palette.open_commands("pins");
        assert!(app.begin_palette_options(CommandId::PinnedFolders));
        let step = app.palette.step.as_ref().expect("options");
        assert_eq!(step.rows.len(), 2);
        assert!(
            step.rows
                .iter()
                .all(|row| !row.current && row.label == "Folder")
        );
        let context = crate::fonts::test_context();
        frame(&context, &mut app.palette, vec![]);
        frame(&context, &mut app.palette, vec![key(egui::Key::ArrowDown)]);
        app.use_pinned_folder(Action::Move(second.clone(), first.clone()));
        app.palette.sync_pins(app.pinned_folders());
        let reordered = app.palette.step.as_ref().expect("reordered");
        assert_eq!(reordered.selected, Some(0));
        assert_eq!(
            reordered.rows[0].value,
            Value::Pin(Action::Open(second.clone(), false))
        );
        app.palette
            .sync_pins(std::sync::Arc::new(vec![second.clone()]));
        assert_eq!(
            app.palette.step.as_ref().expect("options").selected,
            Some(0)
        );
        let owner = (app.tabs.active_id(), app.media_generation);
        assert_eq!(
            frame(&context, &mut app.palette, vec![key(egui::Key::Enter)]).0,
            Some(Choice::Option(
                owner,
                Value::Pin(Action::Open(second, false))
            ))
        );
        app.use_pinned_folder(Action::Unpin(first.clone()));
        app.use_pinned_folder(Action::Open(first, false));
        assert!(app.pending_folder.is_none());
    }

    #[test]
    fn language_options_use_next_launch_choice_and_subtitle_numbers_support_arrows_typing_and_cancel()
     {
        let mut app = crate::Application::new(None, |_| {}).expect("app");
        app.language_settings.next = localization::Language::Russian;
        app.palette.open_commands("language");
        assert!(app.begin_palette_options(CommandId::DisplayLanguage));
        let context = crate::fonts::test_context();
        let owner = (app.tabs.active_id(), app.media_generation);
        frame(&context, &mut app.palette, vec![]);
        assert_eq!(
            frame(&context, &mut app.palette, vec![key(egui::Key::Enter)]).0,
            Some(Choice::Option(
                owner,
                Value::Language(localization::Language::Russian)
            ))
        );
        frame(&context, &mut app.palette, vec![key(egui::Key::Escape)]);
        assert_eq!(app.palette.query, ">language");
        for (command, field, typed, expected, invalid) in [
            (
                CommandId::SeekStep,
                numeric_value::Field::SeekStep,
                "59",
                60,
                "61",
            ),
            (
                CommandId::SeekMultiplier,
                numeric_value::Field::SeekMultiplier,
                "19",
                20,
                "1",
            ),
            (
                CommandId::SubtitleTextSize,
                numeric_value::Field::Size,
                "299",
                300,
                "301",
            ),
            (
                CommandId::SubtitlePosition,
                numeric_value::Field::Position,
                "49",
                50,
                "-1",
            ),
            (
                CommandId::SubtitleTiming,
                numeric_value::Field::Delay,
                "-1,2",
                -11,
                "NaN",
            ),
        ] {
            app.palette.open_commands("subtitle");
            assert!(app.begin_palette_options(command));
            assert!(app.palette.file_query().is_none());
            frame(&context, &mut app.palette, vec![]);
            frame(
                &context,
                &mut app.palette,
                vec![egui::Event::Text(typed.into())],
            );
            frame(&context, &mut app.palette, vec![key(egui::Key::ArrowUp)]);
            assert_eq!(
                frame(&context, &mut app.palette, vec![key(egui::Key::Enter)]).0,
                Some(Choice::Option(owner, Value::Number(field, expected)))
            );
            app.palette.query = invalid.into();
            assert!(
                frame(&context, &mut app.palette, vec![key(egui::Key::Enter)])
                    .0
                    .is_none()
            );
            frame(&context, &mut app.palette, vec![key(egui::Key::Escape)]);
            assert_eq!(app.palette.query, ">subtitle");
        }
    }

    #[test]
    fn options_select_current_filter_without_file_search_and_return_to_parent() {
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette {
            query: ">volume".into(),
            ..Default::default()
        };
        palette.begin_options(
            CommandId::CycleVolumeStep,
            localization::Language::English,
            (None, 42),
            [
                CommandId::VolumeStepTwo,
                CommandId::VolumeStepFive,
                CommandId::VolumeStepTen,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, command)| OptionRow {
                label: format!("Option {index}"),
                value: Value::Command(command),
                current: index == 1,
            })
            .collect(),
        );
        assert!(palette.file_query().is_none());
        assert!(!palette.options_owner_matches((None, 43)));
        let frame = |palette: &mut CommandPalette, events| frame(&context, palette, events);
        frame(&mut palette, vec![]);
        let (choice, closed) = frame(&mut palette, vec![key(egui::Key::Enter)]);
        assert!(!closed);
        assert_eq!(
            choice,
            Some(Choice::Option(
                (None, 42),
                Value::Command(CommandId::VolumeStepFive)
            ))
        );
        palette.query = "Option 2".into();
        frame(&mut palette, vec![]);
        assert_eq!(
            frame(&mut palette, vec![key(egui::Key::Enter)]).0,
            Some(Choice::Option(
                (None, 42),
                Value::Command(CommandId::VolumeStepTen)
            ))
        );
        assert!(!frame(&mut palette, vec![key(egui::Key::Escape)]).1);
        assert!(palette.step.is_none());
        assert_eq!(palette.query, ">volume");
        frame(&mut palette, vec![]);
        assert_eq!(palette.selected_command, Some(CommandId::CycleVolumeStep));
        assert!(frame(&mut palette, vec![key(egui::Key::Escape)]).1);
    }
    #[test]
    fn folder_reuse_palette_exposes_three_modes_and_restores_the_current_choice() {
        let mut app = crate::Application::new(None, |_| {}).expect("app");
        for mode in 0..3 {
            app.reuse_folder_tab = mode;
            assert!(app.begin_palette_options(CommandId::ToggleReuseFolderTab));
            let step = app.palette.step.as_ref().expect("three-way choice");
            assert_eq!(step.rows.len(), 3);
            assert_eq!(step.selected, Some(mode as usize));
            assert_eq!(step.rows.iter().filter(|row| row.current).count(), 1);
            let expected = [
                CommandId::ReuseFolderTabOff,
                CommandId::ReuseFolderTabAll,
                CommandId::ReuseFolderTabSameKind,
            ];
            for (row, command) in step.rows.iter().zip(expected) {
                assert_eq!(row.value, Value::Command(command));
            }
            app.palette.back();
        }
    }
}
