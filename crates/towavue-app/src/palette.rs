use crate::list_navigation::Navigation;
use crate::localization::{self, Text};
use crate::scroll_style::ScrollAreaStyle;
use egui::AtomExt;
use towavue_core::localization::formatted;
use towavue_core::{CommandContext, CommandId, ShortcutBindings, command_definitions};

use crate::hover_help::HoverHelp;
use crate::menu::{OpenTarget, RecentAction};
use std::path::{Path, PathBuf};
#[cfg(test)]
use towavue_core::file_search_score as path_score;
use towavue_core::{FileQuery, search_text as normalized};
use towavue_runtime_windows::FileSearchScope;
use towavue_runtime_windows::RecentKind;

#[cfg(test)]
mod files_tests;
mod hints;
mod history;
use hints::Hints;
mod index_order;
mod options;
mod save;
mod search;
pub(super) use save::SaveForm;
pub(crate) mod numeric_value;
mod state;
pub(crate) use options::Value;
mod highlight;
mod preview;
mod row;
pub(super) use row::Keycaps;
use row::{RowActions, label_gap, overlay_scroll_bar, row_button, row_icon};

const MAX_HEIGHT: f32 = 400.0;
const RESULT_HEIGHT: f32 = 30.0;
const HEADING_HEIGHT: f32 = 20.0;

struct PresentedResults {
    paint: crate::paint_snapshot::PaintSnapshot,
    origin: egui::Pos2,
    size: egui::Vec2,
    viewport: egui::Rect,
    density: f32,
    language: localization::Language,
}

/// Parse only leading operators. Attached folder values remain FileQuery expressions.
struct PickerQuery<'a> {
    current: bool,
    folders: bool,
    terms: &'a str,
}

impl<'a> PickerQuery<'a> {
    fn parse(input: &'a str) -> Self {
        let mut terms = input.trim();
        let mut current = false;
        let mut folders = false;
        if let Some(rest) = terms.strip_prefix(':') {
            return Self {
                current: true,
                folders: true,
                terms: rest.trim_start(),
            };
        }
        loop {
            if !current && let Some(rest) = terms.strip_prefix('@') {
                current = true;
                terms = rest.trim_start();
            } else if !folders
                && let Some((prefix, rest)) = terms.split_at_checked("folder:".len())
                && prefix.eq_ignore_ascii_case("folder:")
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            {
                folders = true;
                terms = rest.trim_start();
            } else {
                break;
            }
        }
        Self {
            current,
            folders,
            terms,
        }
    }

    fn scope(&self) -> FileSearchScope {
        match (self.current, self.folders) {
            (true, true) => FileSearchScope::CurrentFolders,
            (true, false) => FileSearchScope::CurrentEntries,
            (false, true) => FileSearchScope::RecursiveFolders,
            (false, false) => FileSearchScope::RecursiveEntries,
        }
    }
}

pub struct CommandPalette {
    original_files: crate::original_files::Labels,
    next_values: std::collections::BTreeMap<CommandId, String>,
    step: Option<options::Step>,
    query: String,
    selected: Option<usize>,
    selected_path: Option<PathBuf>,
    selected_command: Option<CommandId>,
    hidden_paths: std::collections::HashSet<String>,
    removed_selection: Option<usize>,
    everything_folders: bool,
    pub(super) everything: bool,
    picker: PickerMode,
    source_folder: PathBuf,
    index_order: index_order::IndexOrder,
    pub(super) save: Option<SaveForm>,
    index_preview: Option<preview::FilePreview>,
    fresh: bool,
    ime_composing: bool,
    list_height: f32,
    presented: Option<PresentedResults>,
    preview_column: bool,
    preview: Option<preview::FilePreview>,
}

impl Default for CommandPalette {
    fn default() -> Self {
        Self {
            original_files: Default::default(),
            next_values: Default::default(),
            step: None,
            query: ">".into(),
            selected: None,
            selected_path: None,
            selected_command: None,
            hidden_paths: Default::default(),
            removed_selection: None,
            everything_folders: false,
            everything: false,
            picker: PickerMode::General,
            source_folder: PathBuf::new(),
            index_order: Default::default(),
            save: None,
            index_preview: None,
            fresh: true,
            ime_composing: false,
            list_height: MAX_HEIGHT,
            presented: None,
            preview_column: false,
            preview: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerMode {
    General,
    Subtitle,
    Destination,
    Rename,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct OpenSources<'a> {
    pub commands: &'a [CommandId],
    pub files: &'a [PathBuf],
    pub folders: &'a [PathBuf],
    pub saved_folders: &'a [PathBuf],
    pub native_folder: Option<&'a PathBuf>,
    pub folder: Option<&'a towavue_core::FolderSnapshot>,
    pub search: Option<&'a towavue_runtime_windows::FileSearchResult>,
    pub search_revision: Option<u64>,
    pub can_search: bool,
    pub disabled: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Choice {
    Rename,
    Command(CommandId),
    Browse(bool),
    RemoveCommand(CommandId),
    Configure(CommandId),
    Open(RecentAction),
    Option((Option<towavue_core::TabId>, u64), Value),
}

impl CommandPalette {
    pub fn preview_is_idle(&self) -> bool {
        [&self.preview, &self.index_preview]
            .into_iter()
            .flatten()
            .all(|preview| preview.is_idle())
    }

    pub fn outside_press(&self, context: &egui::Context) -> bool {
        !self.fresh
            && !egui::Popup::is_any_open(context)
            && context
                .memory(|memory| memory.area_rect("command-palette"))
                .is_some_and(|rect| {
                    context.input(|input| {
                        input.events.iter().any(|event| matches!(event,
                    egui::Event::PointerButton { pos, pressed: true, .. } if !rect.contains(*pos)
                ))
                    })
                })
    }

    pub fn search_scope(&self) -> FileSearchScope {
        if self.picker == PickerMode::Subtitle {
            FileSearchScope::EverythingSubtitles
        } else if self.everything {
            FileSearchScope::Everything
        } else {
            PickerQuery::parse(&self.query).scope()
        }
    }

    pub(crate) fn recent_candidates<'a>(
        &self,
        files: &'a [PathBuf],
        folders: &'a [PathBuf],
    ) -> (&'a [PathBuf], &'a [PathBuf]) {
        if self.everything && self.picker == PickerMode::General {
            let query = self.query.trim();
            let folders_only = self.everything_folders && query == "folder:";
            if query.is_empty() || folders_only {
                let limit = crate::menu::RECENT_MENU_LIMIT;
                return (
                    if folders_only {
                        &[]
                    } else {
                        &files[..files.len().min(limit)]
                    },
                    &folders[..folders.len().min(limit)],
                );
            }
        }
        (&[], &[])
    }

    fn suggest_saved_folders(&self) -> bool {
        self.picker == PickerMode::Destination
            && self.save.is_some()
            && (self.query.trim().is_empty() || Path::new(self.query.trim()) == self.source_folder)
    }

    fn folder_mode(&self) -> bool {
        self.picker == PickerMode::Destination
            || !self.everything && PickerQuery::parse(&self.query).folders
    }

    fn search_query(&self) -> String {
        if self.picker == PickerMode::Destination {
            return format!("folder: {}", self.query.trim());
        }
        if self.everything {
            return self.query.trim().to_owned();
        }
        normalized(PickerQuery::parse(&self.query).terms)
    }

    pub fn file_query(&self) -> Option<String> {
        if self.picker == PickerMode::Rename {
            return None;
        }
        if self.everything {
            return Some(self.search_query());
        }
        if self.step.is_some() || self.query.starts_with('>') {
            return None;
        }
        let query = PickerQuery::parse(&self.query);
        (query.current || !query.terms.is_empty()).then(|| normalized(query.terms))
    }

    pub fn open_commands(&mut self, query: &str) {
        self.reset();
        self.query = format!(">{query}");
    }

    pub fn open_everything(&mut self, folders: bool) {
        self.open_files(false);
        self.everything = true;
        self.everything_folders = folders;
        if folders {
            self.query.push_str("folder: ");
        }
    }

    pub fn open_current(&mut self, folders: bool) {
        self.open_files(false);
        self.query
            .push_str(if folders { "@ folder: " } else { "@" });
    }
    pub fn with_previews(
        cache: towavue_runtime_windows::PreviewCache,
        notify: impl Fn() + Clone + Send + 'static,
    ) -> std::io::Result<Self> {
        Ok(Self {
            index_preview: Some(preview::FilePreview::new(
                cache.transient(),
                notify.clone(),
            )?),
            preview: Some(preview::FilePreview::new(cache, notify)?),
            ..Self::default()
        })
    }

    pub fn clear_preview(&mut self) {
        for preview in [&mut self.preview, &mut self.index_preview]
            .into_iter()
            .flatten()
        {
            preview.clear();
        }
    }

    pub fn finish_preview(&mut self, context: &egui::Context) -> bool {
        let mut changed = false;
        for preview in [&mut self.preview, &mut self.index_preview]
            .into_iter()
            .flatten()
        {
            changed |= preview.finish(context);
        }
        changed
    }

    pub fn clear_presented_results(&mut self) {
        self.presented = None;
        self.preview_column = false;
    }

    pub fn reset(&mut self) {
        self.clear_preview();
        let preview = self.preview.take();
        *self = Self {
            preview,
            index_preview: self.index_preview.take(),
            presented: self.presented.take(),
            preview_column: self.preview_column,
            ..Self::default()
        };
    }

    pub fn open_files(&mut self, folders: bool) {
        self.reset();
        self.query.clear();
        if folders {
            self.query.push_str("folder: ");
        }
    }

    #[cfg(test)]
    pub fn show(
        &mut self,
        context: &egui::Context,
        commands: CommandContext,
        shortcuts: &ShortcutBindings,
        top: f32,
    ) -> (Option<CommandId>, bool) {
        let (choice, close) =
            self.show_with_sources(context, commands, shortcuts, top, OpenSources::default());
        (
            choice.and_then(|choice| match choice {
                Choice::Command(command) => Some(command),
                Choice::Open(_)
                | Choice::Browse(_)
                | Choice::RemoveCommand(_)
                | Choice::Configure(_)
                | Choice::Rename
                | Choice::Option(..) => None,
            }),
            close,
        )
    }

    pub(crate) fn show_with_sources(
        &mut self,
        context: &egui::Context,
        commands: CommandContext,
        shortcuts: &ShortcutBindings,
        top: f32,
        sources: OpenSources<'_>,
    ) -> (Option<Choice>, bool) {
        let language = localization::language(context);
        let mut chosen = None;
        let query_id = egui::Id::new("command-palette-query");
        let opened = self.fresh;
        if self.fresh {
            let mut state = egui::text_edit::TextEditState::default();
            let end = egui::text::CCursor::new(self.query.chars().count());
            let range = if self
                .options_command()
                .and_then(numeric_value::Field::for_command)
                .is_some()
            {
                egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)
            } else {
                egui::text::CCursorRange::one(end)
            };
            state.cursor.set_char_range(Some(range));
            state.store(context, query_id);
            self.fresh = false;
        }
        if self.save.is_some()
            && context.input(|input| {
                input.has_accesskit_action_request(query_id, egui::accesskit::Action::SetValue)
            })
        {
            context.memory_mut(|memory| memory.request_focus(query_id));
        }
        let popup_open = self.save.is_some() && egui::Popup::is_any_open(context);
        let editing = self.save.is_none() || context.text_edit_focused();
        let (navigation, enter, mut close) = context.input_mut(|input| {
            // The pinned TextEdit exposes UIA ValuePattern but does not handle SetValue.
            if input.has_accesskit_action_request(query_id, egui::accesskit::Action::SetValue) {
                for event in std::mem::take(&mut input.events) {
                    if let egui::Event::AccessKitActionRequest(request) = &event
                        && request.target_tree == egui::accesskit::TreeId::ROOT
                        && request.target_node == query_id.accesskit_id()
                        && request.action == egui::accesskit::Action::SetValue
                        && let Some(egui::accesskit::ActionData::Value(value)) = &request.data
                    {
                        for (key, modifiers) in [
                            (egui::Key::A, egui::Modifiers::COMMAND),
                            (egui::Key::Backspace, egui::Modifiers::NONE),
                        ] {
                            input.events.push(egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers,
                            });
                        }
                        input.events.push(egui::Event::Paste(value.to_string()));
                    } else {
                        input.events.push(event);
                    }
                }
            }
            let mut ime_event = false;
            for event in &input.events {
                if let egui::Event::Ime(event) = event {
                    ime_event = true;
                    match event {
                        egui::ImeEvent::Preedit { text, .. } => {
                            self.ime_composing = !text.is_empty()
                        }
                        _ => self.ime_composing = false,
                    }
                }
            }
            // IME confirmation/cancellation and its accompanying key can share a frame.
            if self.ime_composing || ime_event {
                for key in [
                    egui::Key::ArrowUp,
                    egui::Key::ArrowDown,
                    egui::Key::PageUp,
                    egui::Key::PageDown,
                    egui::Key::Enter,
                    egui::Key::Escape,
                ] {
                    input.consume_key(egui::Modifiers::NONE, key);
                }
                input.events.retain(|event| {
                    !matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::Enter,
                            ..
                        }
                    )
                });
                return (Navigation::default(), None, false);
            }
            if popup_open || sources.disabled {
                return (Navigation::default(), None, false);
            }
            let enter = input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    modifiers,
                    ..
                } if editing && !modifiers.shift && !modifiers.mac_cmd => Some(*modifiers),
                _ => None,
            });
            if let Some(modifiers) = enter {
                input.consume_key(modifiers, egui::Key::Enter);
            }
            (
                Navigation::read(input),
                enter,
                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        });
        if self.step.is_some()
            && (close
                || context.input_mut(|input| {
                    input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowLeft)
                }))
        {
            self.back();
            close = false;
        }
        let number_field = self
            .options_command()
            .and_then(numeric_value::Field::for_command);
        if let Some(field) = number_field {
            field.adjust(&mut self.query, navigation);
        }
        let viewport = context.content_rect();
        let content_width = (viewport.width() - 50.0)
            .clamp(120.0, 586.0)
            .min((viewport.width() - 12.0).max(1.0));
        let frame = egui::Frame::new()
            .fill(crate::chrome::BACKGROUND)
            .stroke((1.0, crate::chrome::BORDER))
            .inner_margin(crate::chrome::PADDING)
            .corner_radius(context.global_style().visuals.menu_corner_radius)
            .shadow(context.global_style().visuals.popup_shadow);
        let top = (top + 6.0).clamp(viewport.top(), viewport.bottom());
        let height = (viewport.height() - 2.0 * (top - viewport.top())).clamp(1.0, MAX_HEIGHT);
        let bounds = viewport.with_min_y(top).with_max_y(top + height);
        let left = viewport.center().x - (content_width + frame.total_margin().sum().x) * 0.5;
        use crate::chrome::PopupWindow as _;
        egui::Window::new(Text::PaletteTitle.in_language(language))
            .id("command-palette".into())
            .order(egui::Order::Foreground)
            .fade_in(false)
            .fixed_pos(egui::pos2(left, top))
            .constrain_to(bounds)
            .min_height(0.0)
            .max_height(height)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .show_framed(context, frame, |ui| {
                if sources.disabled {
                    let opacity = ui.opacity();
                    ui.disable();
                    ui.set_opacity(opacity);
                }
                ui.spacing_mut().scroll.fade.strength = 0.0;
                ui.visuals_mut().disabled_alpha = 1.0;
                // Resize retains the previous window's constrained height. Restore the
                // full content budget and clip on every pass, including after growth.
                // Keep the last settled split while a search is pending, including
                // its live input. The outer frame always keeps its original width.
                let column = if self.preview_column && self.picker != PickerMode::Rename {
                    preview::column_width(content_width)
                } else {
                    0.0
                };
                ui.set_width(content_width - column);
                ui.set_max_height((height - frame.total_margin().sum().y).max(1.0));
                ui.set_clip_rect(bounds);
                ui.spacing_mut().item_spacing =
                    egui::Vec2::splat(f32::from(crate::chrome::PADDING));
                ui.style_mut().override_font_id =
                    Some(egui::FontId::proportional(crate::chrome::TEXT_MD));
                let previous_query = self.query.clone();
                if let Some(form) = &mut self.save {
                    form.show(ui, opened);
                }
                if self.picker == PickerMode::Rename {
                    if enter.is_some() {
                        chosen = Some(Choice::Rename);
                    }
                    Hints::Single(Text::NativeRename).paint(ui);
                    return;
                }
                let focus_query = self.save.is_none();
                ui.memory_mut(|memory| {
                    if focus_query && !memory.has_focus(query_id) {
                        memory.request_focus(query_id);
                    }
                });
                let weak_text_color = ui.visuals().weak_text_color;
                ui.visuals_mut().weak_text_color = Some(crate::chrome::TRACK);
                ui.spacing_mut().text_edit_width = f32::INFINITY;
                let folder_mode = self.folder_mode();
                let mut back = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if self.step.is_some() {
                        let (_, rect) =
                            ui.allocate_space(egui::vec2(crate::chrome::ICON_SIZE, RESULT_HEIGHT));
                        back = row_icon(ui, rect, crate::fluent::Kind::ChevronLeft)
                            .on_hover_text(Text::CommandHistoryBack.in_language(language))
                            .clicked();
                    }
                    let height = RESULT_HEIGHT;
                    let actions_width = if self.picker != PickerMode::General {
                        height
                    } else if self.everything {
                        2.0 * height
                    } else {
                        0.0
                    };
                    ui.add_sized(
                        [(ui.available_width() - actions_width).max(1.0), height],
                        egui::TextEdit::singleline(&mut self.query)
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                                left: crate::chrome::ITEM_PADDING,
                                right: crate::chrome::ITEM_PADDING,
                                top: 0,
                                bottom: 0,
                            }))
                            .vertical_align(egui::Align::Center)
                            .id(query_id)
                            .text_color(crate::chrome::FOREGROUND)
                            .desired_width(f32::INFINITY)
                            .hint_text(if self.save.is_some() {
                                Text::SavePickerFolder.in_language(language)
                            } else if self.everything {
                                Text::SearchEverything.in_language(language)
                            } else if self.step.is_some() {
                                Text::PaletteOptionHint.in_language(language)
                            } else if folder_mode {
                                Text::PaletteFolderHint.in_language(language)
                            } else if previous_query.starts_with('>') {
                                Text::PaletteCommandHint.in_language(language)
                            } else {
                                Text::CommandGoToFile.in_language(language)
                            }),
                    )
                    .help_text(if let Some(field) = number_field {
                        field.hint().in_language(language).into()
                    } else if self.everything {
                        localization::query_help(language, Text::EverythingHelp)
                    } else if self.step.is_none() && !previous_query.starts_with('>') {
                        format!(
                            "{}\n{}\n{}",
                            Text::PickerFilters.in_language(language),
                            Text::PaletteHelp.in_language(language),
                            localization::query_help(language, Text::FileQueryHelp)
                        )
                    } else {
                        Text::PaletteHelp.in_language(language).into()
                    });
                    if self.everything {
                        for (folders, kind, label) in [
                            (
                                false,
                                crate::fluent::Kind::DocumentArrowRight,
                                Text::CommandOpenFile,
                            ),
                            (
                                true,
                                crate::fluent::Kind::FolderOpen,
                                Text::CommandOpenFolder,
                            ),
                        ] {
                            if (self.picker == PickerMode::Destination && !folders)
                                || (self.picker == PickerMode::Subtitle && folders)
                            {
                                continue;
                            }
                            let label = if self.save.is_some() {
                                Text::CommandExportAs
                            } else {
                                label
                            }
                            .in_language(language);
                            let (rect, response) = ui.allocate_exact_size(
                                egui::Vec2::splat(height),
                                egui::Sense::click(),
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    response.enabled(),
                                    label,
                                )
                            });
                            crate::fluent::paint(
                                ui,
                                rect,
                                kind,
                                if response.hovered() || response.has_focus() {
                                    crate::chrome::FOREGROUND
                                } else {
                                    crate::chrome::MUTED
                                },
                            );
                            if response
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .help_text(label)
                                .clicked()
                            {
                                chosen = Some(Choice::Browse(folders));
                            }
                        }
                    }
                });
                if chosen.is_some() {
                    return;
                }
                if back {
                    self.back();
                }
                ui.visuals_mut().weak_text_color = weak_text_color;
                let command_mode =
                    self.step.is_some() || !self.everything && self.query.starts_with('>');
                if command_mode {
                    self.clear_preview();
                }
                context.accesskit_node_builder(query_id, |node| {
                    node.set_label(
                        if let Some(step) = self.step.as_ref().filter(|_| number_field.is_some()) {
                            step.title.as_str()
                        } else if self.save.is_some() {
                            Text::SavePickerFolder.in_language(language)
                        } else if self.everything {
                            Text::SearchEverything.in_language(language)
                        } else if command_mode {
                            Text::SearchCommands.in_language(language)
                        } else if self.folder_mode() {
                            Text::CommandOpenRecentFolder.in_language(language)
                        } else {
                            Text::CommandGoToFile.in_language(language)
                        },
                    );
                    node.add_action(egui::accesskit::Action::SetValue);
                });
                let query_changed = opened || previous_query != self.query;
                if query_changed {
                    self.selected = None;
                    self.selected_path = None;
                    if previous_query != self.query {
                        self.selected_command = None;
                    }
                    self.hidden_paths.clear();
                    self.removed_selection = None;
                }
                let (_, divider) = ui.allocate_space(egui::vec2(ui.available_width(), 1.0));
                ui.spacing_mut().item_spacing.y = crate::chrome::ITEM_GAP;
                let padding = f32::from(crate::chrome::PADDING);
                ui.painter().hline(
                    divider.left() - padding..=divider.right() + padding,
                    divider.center().y,
                    egui::Stroke::new(1.0, crate::chrome::BORDER),
                );
                let origin = ui.cursor().min;
                let density = context.pixels_per_point();
                let pending = !(self.suggest_saved_folders()
                    && (sources.native_folder.is_some() || !sources.saved_folders.is_empty()))
                    && sources.can_search
                    && self.file_query().is_some_and(|query| {
                        sources.search.is_none_or(|r| {
                            r.request.scope != self.search_scope() || r.request.query != query
                        })
                    });
                // A complete filename does not depend on a selected or indexed folder.
                if let Some(modifiers) = enter
                    && let Some(folder) = self.save.as_ref().and_then(|form| form.absolute_folder())
                {
                    chosen = Some(Choice::Open(RecentAction::Open(
                        folder.to_owned(),
                        RecentKind::Folder,
                        open_target(modifiers),
                    )));
                    return;
                }
                if pending && self.picker == PickerMode::Destination && enter.is_some() {
                    let typed = PathBuf::from(self.query.trim());
                    if typed.is_absolute() && !index_order::explicit_expression(self.query.trim()) {
                        chosen = Some(Choice::Open(RecentAction::Open(
                            typed,
                            RecentKind::Folder,
                            open_target(enter.unwrap_or_default()),
                        )));
                        return;
                    }
                }
                if pending
                    && let Some(previous) = &self.presented
                    && previous.viewport == viewport
                    && previous.density == density
                    && previous.language == language
                {
                    // Repaint the settled rows without registering obsolete hit targets.
                    // The input stays live, including when a shortcut changes picker kind.
                    let height = previous.size.y.min(ui.available_height().max(0.0));
                    let delta = origin - previous.origin;
                    // Use each recorded scroll clip, including the scrollbar in the frame padding.
                    let painter = context.layer_painter(ui.layer_id()).with_clip_rect(bounds);
                    for entry in &previous.paint.shapes {
                        let mut shape = entry.shape.clone();
                        if delta != egui::Vec2::ZERO {
                            shape.translate(delta);
                        }
                        painter
                            .with_clip_rect(entry.clip_rect.translate(delta))
                            .add(shape);
                    }
                    ui.allocate_space(egui::vec2(previous.size.x, height));
                    return;
                }
                let first =
                    context.graphics_mut(|graphics| graphics.entry(ui.layer_id()).next_idx());
                let mut show_preview = false;
                chosen = if let Some(step) = &self.step {
                    row::category(ui, &step.title);
                    self.show_options(ui, navigation, enter.is_some(), query_changed)
                } else if command_mode {
                    self.show_commands(
                        ui,
                        commands,
                        shortcuts,
                        sources.commands,
                        (navigation, enter),
                        query_changed,
                    )
                } else {
                    let (action, has_files) =
                        self.show_files(ui, &sources, navigation, enter, query_changed, column);
                    show_preview = has_files;
                    action.map(Choice::Open)
                };
                ui.set_min_width(content_width);
                if self.preview_column != show_preview {
                    self.preview_column = show_preview;
                    if chosen.is_none() && preview::column_width(content_width) > 0.0 {
                        context
                            .request_discard("Fit the search field and results beside the preview");
                    }
                }
                if !pending && !ui.is_sizing_pass() {
                    self.presented = Some(PresentedResults {
                        paint: crate::paint_snapshot::PaintSnapshot::capture(
                            context,
                            ui.layer_id(),
                            first,
                        ),
                        origin,
                        size: (ui.min_rect().max - origin).max(egui::Vec2::ZERO),
                        viewport,
                        density,
                        language,
                    });
                }
            });
        (
            chosen,
            !sources.disabled && (close || (!opened && !popup_open && self.outside_press(context))),
        )
    }

    fn show_files(
        &mut self,
        ui: &mut egui::Ui,
        sources: &OpenSources<'_>,
        navigation: Navigation,
        enter: Option<egui::Modifiers>,
        query_changed: bool,
        column: f32,
    ) -> (Option<RecentAction>, bool) {
        let language = localization::language(ui.ctx());
        let folders = self.folder_mode();
        let scope = self.search_scope();
        let current = matches!(
            scope,
            FileSearchScope::CurrentEntries | FileSearchScope::CurrentFolders
        );
        let history = !current && !self.everything;
        let recent = if history && !folders {
            sources.files
        } else {
            &[]
        };
        let query = self.search_query();
        let expression = FileQuery::new(&query, None);
        let mut seen = std::collections::HashSet::new();
        let mut paths: Vec<_> = recent
            .iter()
            .filter(|path| {
                let score = expression.score(path);
                let key = normalized(&path.to_string_lossy());
                score.is_some() && !self.hidden_paths.contains(&key) && seen.insert(key)
            })
            .collect();
        let mut recent_count = paths.len();
        let mut exact_count = 0;
        let mut exact_label = Text::ExactPath;
        // Typed destinations can be outside the index. Check the directory on acceptance.
        let query_text = self.query.trim();
        let typed = PathBuf::from(query_text);
        if self.picker == PickerMode::Destination
            && typed.is_absolute()
            && !index_order::explicit_expression(query_text)
        {
            let key = normalized(&typed.to_string_lossy());
            if key == normalized(&self.source_folder.to_string_lossy()) {
                exact_label = Text::SourceFolder;
                exact_count = 1;
            } else if sources
                .folders
                .iter()
                .take(crate::menu::RECENT_MENU_LIMIT)
                .any(|path| normalized(&path.to_string_lossy()) == key)
            {
                recent_count = 1;
            } else {
                exact_count = 1;
            }
            seen.insert(key);
            paths.push(&typed);
        }
        let native = sources.native_folder.filter(|path| {
            let key = normalized(&path.to_string_lossy());
            self.suggest_saved_folders() && !self.hidden_paths.contains(&key) && seen.insert(key)
        });
        let saved: Vec<_> = sources
            .saved_folders
            .iter()
            .filter(|_| self.suggest_saved_folders())
            .filter(|path| {
                let key = normalized(&path.to_string_lossy());
                !self.hidden_paths.contains(&key) && seen.insert(key)
            })
            .collect();
        let search = sources
            .search
            .filter(|result| result.request.query == query && result.request.scope == scope);
        if self.everything
            && let Some(result) = search
        {
            let user_query = if self.everything_folders {
                query_text
                    .strip_prefix("folder: ")
                    .or_else(|| (query_text == "folder:").then_some(""))
                    .unwrap_or(query_text)
                    .trim()
            } else {
                query_text
            };
            self.index_order.update(result, sources, user_query);
            let mut append = |indices: &[usize]| {
                let start = paths.len();
                paths.extend(indices.iter().map(|&i| &result.paths[i]).filter(|path| {
                    let key = normalized(&path.to_string_lossy());
                    (self.picker != PickerMode::Destination
                        || result.folders.contains(path.as_path()))
                        && !self.hidden_paths.contains(&key)
                        && seen.insert(key)
                }));
                paths.len() - start
            };
            exact_count += append(&self.index_order.exact);
            recent_count += append(&self.index_order.recent);
            append(&self.index_order.other);
        } else if !folders && let Some(result) = search {
            paths.extend(
                result
                    .paths
                    .iter()
                    .filter(|path| !result.folders.contains(path.as_path()))
                    .filter(|path| {
                        let key = normalized(&path.to_string_lossy());
                        !self.hidden_paths.contains(&key) && seen.insert(key)
                    }),
            );
        } else if history
            && !folders
            && !query.is_empty()
            && let Some(folder) = sources.folder
        {
            let mut found: Vec<_> = folder
                .items
                .iter()
                .take(towavue_runtime_windows::FILE_SEARCH_LIMIT)
                .filter_map(|item| {
                    let score = expression.score(&item.path)?;
                    let key = normalized(&item.path.to_string_lossy());
                    (!self.hidden_paths.contains(&key) && seen.insert(key))
                        .then_some((score, &item.path))
                })
                .collect();
            found.sort_by_key(|(score, _)| *score);
            paths.extend(found.into_iter().map(|(_, path)| path));
        }
        // Append directories only after the complete file ranking. Track row ranges
        // so dismissing a scan hit never removes a history entry.
        let folder_start = paths.len();
        if history {
            paths.extend(sources.folders.iter().filter(|path| {
                let key = normalized(&path.to_string_lossy());
                expression.folder_score(path).is_some()
                    && !self.hidden_paths.contains(&key)
                    && seen.insert(key)
            }));
        }
        let folder_hits_start = paths.len();
        if !self.everything
            && let Some(result) = search
        {
            paths.extend(
                result
                    .paths
                    .iter()
                    .filter(|path| folders || result.folders.contains(path.as_path()))
                    .filter(|path| {
                        let key = normalized(&path.to_string_lossy());
                        !self.hidden_paths.contains(&key) && seen.insert(key)
                    }),
            );
        }
        let saved_count = saved.len();
        let saved_start = exact_count + usize::from(native.is_some());
        let recent_start = saved_start + saved_count;
        paths.splice(exact_count..exact_count, native.into_iter().chain(saved));
        let selected = self
            .selected_path
            .as_ref()
            .and_then(|selected| paths.iter().position(|path| *path == selected))
            .or_else(|| {
                let index = self.removed_selection.take().unwrap_or(0);
                (!paths.is_empty()).then_some(index.min(paths.len().saturating_sub(1)))
            });
        let selected = navigate_enabled(
            selected,
            &vec![true; paths.len()],
            navigation,
            self.list_height,
        );
        let selection_moved = self.selected != selected;
        self.selected = selected;
        self.selected_path = selected.map(|index| paths[index].clone());
        let kind_for = |index: usize| {
            if folders
                || !self.everything && index >= folder_start
                || self.everything
                    && search.is_some_and(|r| r.folders.contains(paths[index].as_path()))
            {
                RecentKind::Folder
            } else {
                RecentKind::File
            }
        };
        let has_files = self.picker != PickerMode::Subtitle
            && !folders
            && selected.is_some()
            && (0..paths.len()).any(|index| kind_for(index) == RecentKind::File);
        let mut hovered_index = None;
        let mut chosen = enter.zip(selected).map(|(modifiers, index)| {
            RecentAction::Open(
                paths[index].clone(),
                kind_for(index),
                open_target(modifiers),
            )
        });
        if paths.is_empty() && sources.can_search && search.is_none() && self.file_query().is_some()
        {
            return (None, false);
        }
        let status = search
            .and_then(|result| {
                if let Some(error) = &result.error {
                    Some(error.message(language))
                } else if result.matches > result.paths.len() as u64 || result.skipped != 0 {
                    Some(formatted::file_search_summary(
                        language,
                        result.paths.len(),
                        result.matches,
                        result.skipped,
                    ))
                } else {
                    None
                }
            })
            .or_else(|| {
                paths.is_empty().then(|| {
                    if self.everything {
                        Text::NoMatchingFiles
                    } else {
                        crate::browser_controls::query_error(&expression, false).unwrap_or(
                            if folders {
                                Text::NoMatchingFolders
                            } else {
                                Text::NoMatchingFiles
                            },
                        )
                    }
                    .in_language(language)
                    .to_owned()
                })
            });
        let row_height = RESULT_HEIGHT;
        let gap = crate::chrome::ITEM_GAP;
        let category_height = HEADING_HEIGHT;
        let groups: Vec<_> = (0..paths.len().max(1))
            .filter_map(|index| {
                let label = if self.everything && exact_count > 0 && index == 0 {
                    exact_label
                } else if native.is_some() && index == exact_count {
                    Text::NativeSaveFolder
                } else if saved_count > 0 && index == saved_start {
                    Text::RecentlySavedFolders
                } else if self.everything && recent_count > 0 && index == recent_start {
                    Text::RecentlyOpened
                } else if self.everything
                    && recent_start + recent_count > 0
                    && index == recent_start + recent_count
                {
                    Text::OtherResults
                } else if self.everything && index == exact_count {
                    if exact_count > 0 {
                        Text::OtherResults
                    } else if folders {
                        Text::FolderResults
                    } else {
                        Text::SearchResults
                    }
                } else if self.everything {
                    return None;
                } else if index == folder_start && (folders || index < paths.len()) {
                    if current {
                        Text::CurrentFolderFolders
                    } else {
                        Text::FolderResults
                    }
                } else if current && index == 0 {
                    Text::CurrentFolderFiles
                } else if index == 0 && recent_count > 0 {
                    Text::RecentlyOpened
                } else if index == recent_count {
                    Text::FileResults
                } else {
                    return None;
                };
                Some((index, label.in_language(language)))
            })
            .collect();
        let separate_status =
            self.everything && (recent_count > 0 || exact_count > 0) && status.is_some();
        let row_top = |index: usize| {
            (if separate_status {
                category_height + gap
            } else {
                0.0
            }) + index as f32 * (row_height + gap)
                + groups.iter().filter(|(start, _)| *start <= index).count() as f32
                    * (category_height + gap)
        };
        let total_height = if paths.is_empty() {
            category_height
        } else {
            row_top(paths.len() - 1) + row_height
        };
        let hints = if self
            .save
            .as_ref()
            .and_then(SaveForm::absolute_folder)
            .is_some()
        {
            Some(Hints::Single(Text::CommandSave))
        } else {
            selected.map(|index| match self.picker {
                PickerMode::General => Hints::Open {
                    destinations: kind_for(index) == RecentKind::Folder
                        || !crate::reference::is_reference(paths[index]),
                },
                PickerMode::Subtitle => Hints::Single(Text::ThumbnailOpen),
                PickerMode::Destination if self.save.is_some() => Hints::Single(Text::CommandSave),
                PickerMode::Destination => Hints::Single(Text::PaletteMove),
                PickerMode::Rename => unreachable!("separate name field"),
            })
        };
        let height = Hints::list_height(ui, hints.is_some());
        let scroll_salt = ("quick-open-results", folders, scope);
        overlay_scroll_bar(ui);
        let mut scroll = egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .id_salt(scroll_salt)
            .min_scrolled_height(1.0)
            .max_height(height);
        // Anchored windows can settle over several frames at fractional densities.
        // Keep the selection visible when that layout reduces the viewport.
        let viewport_shrank = height + 0.01 < self.list_height;
        if (navigation.moved() || query_changed || selection_moved || viewport_shrank)
            && let Some(index) = selected
        {
            // Match ScrollArea's wrapped salt in egui 0.35. Loading the raw
            // tuple gives a different ID and loses the saved viewport offset.
            // Reveal before virtualization, moving only far enough to expose the row.
            let offset = egui::scroll_area::State::load(
                ui.ctx(),
                crate::scroll_style::popup_scroll_id(ui, egui::IdSalt::new(scroll_salt)),
            )
            .map_or(0.0, |state| state.offset.y);
            let top = row_top(index);
            let bottom = top + row_height;
            // Window/ScrollArea layout can reduce the requested height at a
            // fractional density. Reveal against the settled viewport, while
            // leaving max_height free to grow after resizing or a query change.
            let reveal_height = if query_changed {
                height
            } else {
                height.min(self.list_height.max(1.0))
            } + crate::chrome::PADDING as f32;
            let was_visible = top >= offset - 1.0
                && bottom <= offset + self.list_height + crate::chrome::PADDING as f32 + 1.0;
            let manual_scroll = ui.input(|input| {
                input.pointer.any_down()
                    || input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
            });
            if navigation.moved()
                || query_changed
                || selection_moved
                || (was_visible && !manual_scroll)
            {
                scroll = scroll.vertical_scroll_offset(
                    offset.clamp((bottom - reveal_height).max(0.0).min(top), top),
                );
            }
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let output = scroll.show_viewport_popup_styled(
            ui,
            f32::from(crate::chrome::PADDING),
            |ui, viewport| {
                row::clip_to_divider(ui);
                let origin = ui.cursor().min;
                ui.set_min_height(total_height);
                if separate_status && let Some(status) = &status {
                    let rect = egui::Rect::from_min_size(
                        origin,
                        egui::vec2(ui.available_width(), category_height),
                    );
                    row::heading(
                        &mut ui.new_child(egui::UiBuilder::new().max_rect(rect)),
                        status,
                    );
                }
                for (index, label) in &groups {
                    let top = row_top(*index) - category_height - gap;
                    if top + category_height >= viewport.top() - 5.0
                        && top <= viewport.bottom() + 5.0
                    {
                        let rect = egui::Rect::from_min_size(
                            origin + egui::vec2(0.0, top),
                            egui::vec2(ui.available_width(), category_height),
                        );
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        if *index == 0
                            && !separate_status
                            && let Some(status) = &status
                        {
                            row::heading(&mut child, status);
                        } else {
                            row::category(&mut child, label);
                        }
                    }
                }
                if paths.is_empty() {
                    return;
                }
                for (index, path) in paths.iter().enumerate() {
                    let top = row_top(index);
                    if top + row_height < viewport.top() - 5.0 || top > viewport.bottom() + 5.0 {
                        continue;
                    }
                    let path = *path;
                    let kind = kind_for(index);
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    let location = if self.everything {
                        path.as_path()
                    } else {
                        path.parent().unwrap_or(Path::new(""))
                    }
                    .to_string_lossy();
                    let row = egui::Rect::from_min_size(
                        origin + egui::vec2(0.0, top),
                        egui::vec2(ui.available_width(), row_height),
                    );
                    let mut row_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("file-row", path))
                            .max_rect(row),
                    );
                    let ui = &mut row_ui;
                    let selected_row = selected == Some(index);
                    let hovered = ui.is_enabled()
                        && ui.input(|input| input.pointer.hover_pos().is_some())
                        && ui.rect_contains_pointer(row);
                    if hovered {
                        hovered_index = Some(index);
                    }
                    let close = selected_row || hovered;
                    let row_actions = RowActions::new(row, close, false);
                    let body = row_actions.body;
                    let background = ui.painter().add(egui::Shape::Noop);
                    let icon = if kind == RecentKind::Folder {
                        Some(crate::fluent::Kind::Folder)
                    } else if towavue_core::is_reference(path) {
                        Some(crate::fluent::Kind::Frame)
                    } else if crate::tab_icons::enabled(ui.ctx()) {
                        crate::tab_icons::media(Some(path.as_path()))
                    } else {
                        None
                    };
                    let icon_width = if icon.is_some() {
                        crate::chrome::ICON_SIZE + crate::chrome::PADDING as f32
                    } else {
                        0.0
                    };
                    let (name_width, parent_width, _) =
                        file_label_widths(ui, (body.width() - icon_width).max(0.0), &name, "");
                    let mut atoms = egui::Atoms::new((
                        highlight::label(
                            &name,
                            &query,
                            crate::chrome::TEXT_MD,
                            egui::Color32::PLACEHOLDER,
                        )
                        .atom_max_width(name_width)
                        .atom_shrink(false),
                        label_gap(ui),
                        highlight::path(
                            &location,
                            &query,
                            if selected_row {
                                crate::chrome::MUTED
                            } else {
                                crate::chrome::FAINT
                            },
                        )
                        .atom_max_width(parent_width)
                        .atom_shrink(true),
                        egui::Atom::grow(),
                    ));
                    if icon.is_some() {
                        atoms.push_left(
                            egui::Atom::default().atom_size(egui::vec2(icon_width, 0.0)),
                        );
                    }
                    let response = ui
                        .push_id(path, |ui| row_button(ui, body, selected_row, atoms))
                        .inner;
                    // A filename is capped independently even with a short parent.
                    if crate::hover_help::row_elided(&response)
                        || (response.hovered()
                            && egui::WidgetText::from(name.as_ref())
                                .into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Truncate),
                                    name_width,
                                    egui::TextStyle::Button,
                                )
                                .elided)
                    {
                        response.clone().help_path(path);
                    }
                    if let Some(kind) = icon {
                        let slot = egui::Rect::from_min_size(
                            body.min + egui::vec2(crate::chrome::ITEM_PADDING as f32, 0.0),
                            egui::vec2(16.0, body.height()),
                        );
                        let color = if selected_row {
                            ui.visuals().selection.stroke.color
                        } else {
                            ui.visuals().widgets.inactive.fg_stroke.color
                        };
                        crate::tab_icons::paint(ui, slot, kind, color);
                    }
                    ui.painter()
                        .set(background, row_background(ui, row, &response, selected_row));
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.clear_toggled();
                        node.set_label(path.to_string_lossy().as_ref());
                    });
                    if let Some(close_rect) = row_actions.remove {
                        let in_history = history
                            && (index < recent_count
                                || (folder_start..folder_hits_start).contains(&index));
                        let label = if in_history {
                            Text::RemoveRecentlyOpened.in_language(language)
                        } else {
                            Text::DismissSearchResult.in_language(language)
                        };
                        let remove = ui
                            .push_id(("remove-path", path), |ui| {
                                row_icon(ui, close_rect, crate::fluent::Kind::TabDismiss)
                            })
                            .inner
                            .help_text(label);
                        ui.ctx().accesskit_node_builder(remove.id, |node| {
                            node.set_label(format!("{label}: {}", path.display()));
                        });
                        if remove.clicked() && !query_changed {
                            self.hidden_paths
                                .insert(normalized(&path.to_string_lossy()));
                            if selected_row {
                                self.selected_path = None;
                                self.removed_selection = Some(index);
                            }
                            if in_history {
                                chosen = Some(RecentAction::Remove((*path).clone(), kind));
                            }
                        }
                    }
                    if response.clicked() && !query_changed {
                        let modifiers = ui.input(|input| {
                            input
                                .events
                                .iter()
                                .rev()
                                .find_map(|event| match event {
                                    egui::Event::PointerButton {
                                        button: egui::PointerButton::Primary,
                                        pressed: false,
                                        modifiers,
                                        ..
                                    } => Some(*modifiers),
                                    _ => None,
                                })
                                .unwrap_or(input.modifiers)
                        });
                        chosen = Some(RecentAction::Open(
                            (*path).clone(),
                            kind,
                            open_target(modifiers),
                        ));
                    }
                }
            },
        );
        self.list_height = output.inner_rect.height();
        if let Some(hints) = hints {
            hints.paint(ui);
        }
        // The list determines the height. Hover changes the preview only,
        // leaving the keyboard selection and Enter target untouched.
        let preview_slot = (has_files && column > 0.0).then(|| preview::reserve(ui, column));
        let preview_path = hovered_index
            .or(selected)
            .filter(|&index| kind_for(index) == RecentKind::File)
            .map(|index| paths[index].as_path())
            .filter(|path| {
                !self
                    .hidden_paths
                    .contains(&normalized(&path.to_string_lossy()))
            });
        if folders || self.picker == PickerMode::Subtitle {
            self.clear_preview();
        } else if let Some(preview) = if self.everything {
            &mut self.index_preview
        } else {
            &mut self.preview
        } {
            preview.show(ui, preview_path, preview_slot);
        } else {
            preview::paint(ui, preview_path, None, preview_slot);
        }
        (chosen, has_files)
    }
}

fn file_label_widths(ui: &egui::Ui, width: f32, name: &str, group: &str) -> (f32, f32, f32) {
    let gaps = if group.is_empty() { 1.0 } else { 2.0 };
    let available =
        (width - f32::from(crate::chrome::ITEM_PADDING) - gaps * ui.spacing().icon_spacing)
            .max(0.0);
    let measure = |text: egui::WidgetText| {
        text.into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Button,
        )
        .size()
        .x
    };
    let name = measure(name.into()).min(available * 0.8);
    let remainder = (available - name).max(0.0);
    let group = measure(
        egui::RichText::new(group)
            .size(crate::chrome::TEXT_SM)
            .into(),
    )
    .min(remainder * 0.6);
    (name, remainder - group, group)
}

fn row_background(
    ui: &egui::Ui,
    row: egui::Rect,
    response: &egui::Response,
    selected: bool,
) -> egui::Shape {
    let hovered = response.enabled() && ui.rect_contains_pointer(row);
    if !selected && !hovered && !response.has_focus() && !response.is_pointer_button_down_on() {
        return egui::Shape::Noop;
    }
    egui::epaint::RectShape::new(
        row,
        crate::chrome::RADIUS_XS,
        if selected {
            crate::chrome::SURFACE
        } else {
            crate::chrome::FLOATING_BACKGROUND
        },
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    )
    .into()
}

fn open_target(modifiers: egui::Modifiers) -> OpenTarget {
    if modifiers.ctrl {
        OpenTarget::Window
    } else if modifiers.alt {
        OpenTarget::Replace
    } else {
        OpenTarget::Tab
    }
}

fn navigate_enabled(
    mut current: Option<usize>,
    enabled: &[bool],
    navigation: Navigation,
    height: f32,
) -> Option<usize> {
    for _ in 0..navigation.steps.unsigned_abs() {
        current = next_enabled(current, enabled, navigation.steps > 0);
    }
    if navigation.pages != 0
        && let Some(index) = current
    {
        let target = Navigation {
            steps: 0,
            pages: navigation.pages,
        }
        .destination(
            index,
            enabled.len(),
            height,
            RESULT_HEIGHT + crate::chrome::ITEM_GAP,
        );
        // A page measures physical rows, including disabled commands. Clamp at the
        // ends, then find an enabled target without wrapping to the opposite edge.
        current = if navigation.pages > 0 {
            (target..enabled.len())
                .find(|i| enabled[*i])
                .or_else(|| (index..target).rev().find(|i| enabled[*i]))
        } else {
            (0..=target)
                .rev()
                .find(|i| enabled[*i])
                .or_else(|| (target..=index).find(|i| enabled[*i]))
        };
    }
    current
}

fn next_enabled(current: Option<usize>, enabled: &[bool], forward: bool) -> Option<usize> {
    let count = enabled.len();
    let current = current.unwrap_or(if forward { count.saturating_sub(1) } else { 0 });
    (1..=count)
        .map(|step| {
            if forward {
                (current + step) % count
            } else {
                (current + count - step) % count
            }
        })
        .find(|index| enabled[*index])
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn panel_rect(output: &egui::FullOutput, context: &egui::Context) -> egui::Rect {
        let visuals = &context.global_style().visuals;
        output
            .shapes
            .iter()
            .find_map(|entry| {
                let egui::Shape::Vec(shapes) = &entry.shape else {
                    return None;
                };
                let [egui::Shape::Rect(shadow), egui::Shape::Rect(frame)] = &shapes[..] else {
                    return None;
                };
                (frame.fill == crate::chrome::BACKGROUND
                    && frame.stroke.color == crate::chrome::BORDER
                    && frame.corner_radius == visuals.menu_corner_radius
                    && shadow.fill == visuals.popup_shadow.color)
                    .then_some(frame.rect)
            })
            .expect("palette frame with the shared popup shadow")
    }

    #[test]
    fn palette_centers_text_placeholder_and_white_caret() {
        for density in [1.0, 1.25, 2.0] {
            for query in ["", ">open", "Abc12あ"] {
                let context = crate::fonts::test_context();
                context.enable_accesskit();
                context.set_pixels_per_point(density);
                context.global_style_mut(|style| {
                    crate::chrome::style(style);
                    style.animation_time = 0.0;
                    style.visuals.text_cursor.blink = false;
                });
                let mut palette = CommandPalette {
                    query: query.into(),
                    ..Default::default()
                };
                let mut frame = || {
                    context.run_ui(egui::RawInput::default(), |_| {
                        palette.show(
                            &context,
                            CommandContext {
                                palette_open: true,
                                ..Default::default()
                            },
                            &ShortcutBindings::default(),
                            0.0,
                        );
                    })
                };
                for _ in 0..3 {
                    frame();
                }
                let output = frame();
                let bounds = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree")
                    .nodes
                    .iter()
                    .find(|(_, node)| {
                        // A matching command row can carry the same accessible name.
                        node.role() == egui::accesskit::Role::TextInput
                            && matches!(
                                node.label(),
                                Some("Search commands" | "Search files and folders")
                            )
                    })
                    .expect("search field")
                    .1
                    .bounds()
                    .expect("bounds");
                let rect = egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                );
                crate::resize::tests::assert_centered_input(
                    &output,
                    rect,
                    if query.is_empty() {
                        "Search files and folders"
                    } else {
                        query
                    },
                    density,
                );
                if query.is_empty() {
                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                        egui::Shape::Text(text) if text.galley.text().starts_with("Search files and folders")
                            && text.galley.job.sections.iter().all(|section|
                                section.format.color == crate::chrome::TRACK))));
                }
            }
        }
    }

    pub(super) fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn open_frame(
        context: &egui::Context,
        palette: &mut CommandPalette,
        sources: OpenSources<'_>,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Vec<Choice>) {
        open_frame_at(
            context,
            palette,
            sources,
            events,
            (egui::vec2(600.0, 400.0), 0.0, 1.0),
        )
    }

    pub(super) fn open_frame_at(
        context: &egui::Context,
        palette: &mut CommandPalette,
        sources: OpenSources<'_>,
        events: Vec<egui::Event>,
        layout: (egui::Vec2, f32, f32),
    ) -> (egui::FullOutput, Vec<Choice>) {
        context.set_pixels_per_point(layout.2);
        let mut choices = Vec::new();
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, layout.0)),
                events,
                ..Default::default()
            },
            |_| {
                let (choice, _) = palette.show_with_sources(
                    context,
                    CommandContext {
                        palette_open: true,
                        ..Default::default()
                    },
                    &crate::shortcuts::defaults(),
                    layout.1,
                    sources,
                );
                choices.extend(choice);
            },
        );

        (output, choices)
    }

    #[test]
    fn thousand_results_virtualize_reveal_wrapped_selection_and_fit_compact_status() {
        use towavue_runtime_windows::{FileSearchRequest, FileSearchResult};
        for (size, scale) in [egui::vec2(600.0, 400.0), egui::vec2(240.0, 180.0)]
            .into_iter()
            .flat_map(|size| [1.0, 1.25, 2.0].map(move |scale| (size, scale)))
        {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.global_style_mut(|style| {
                crate::chrome::style(style);
                style.animation_time = 0.0;
                // Exercise list virtualization/input independently of the
                // owner-deferred pinned-egui tooltip hit-occlusion defect.
                style.interaction.tooltip_delay = 60.0;
            });
            let mut palette = CommandPalette::default();
            palette.open_files(false);
            palette.query = "image".into();
            let mut result = FileSearchResult {
                folders: Default::default(),
                request: FileSearchRequest {
                    scope: towavue_runtime_windows::FileSearchScope::RecursiveEntries,
                    root: "C:/media".into(),
                    query: "image".into(),
                },
                paths: (0..1000)
                    .map(|index| {
                        PathBuf::from(format!(
                            "C:/media/long parent description/image-{index:04}.png"
                        ))
                    })
                    .collect(),
                matches: 2000,
                skipped: 7,
                error: None,
            };
            let recent = result.paths[..5].to_vec();
            fn sources<'a>(recent: &'a [PathBuf], result: &'a FileSearchResult) -> OpenSources<'a> {
                OpenSources {
                    files: recent,
                    search: Some(result),
                    ..Default::default()
                }
            }
            let layout = (size, 30.0, scale);
            for _ in 0..4 {
                open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![],
                    layout,
                );
            }
            let verify = |output: &egui::FullOutput, selected: &Path| {
                let panel = panel_rect(output, &context);
                assert!(
                    panel.left() >= 0.0 && panel.right() <= size.x && panel.bottom() <= size.y,
                    "bounded panel at {size:?}/{scale}: {panel:?}"
                );
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                let rows: Vec<_> = tree
                    .nodes
                    .iter()
                    .filter(|(_, node)| {
                        node.role() == egui::accesskit::Role::Button
                            && node
                                .label()
                                .is_some_and(|label| label.starts_with("C:/media/"))
                    })
                    .collect();
                assert!(
                    rows.len() <= 16,
                    "only visible rows plus overscan: {}",
                    rows.len()
                );
                let (_, node) = rows
                    .into_iter()
                    .find(|(_, node)| node.label() == Some(selected.to_string_lossy().as_ref()))
                    .expect("selected virtual row is mounted");
                let bounds = node.bounds().expect("selected row bounds");
                let center = egui::pos2(
                    ((bounds.x0 + bounds.x1) / 2.0) as f32,
                    ((bounds.y0 + bounds.y1) / 2.0) as f32,
                );
                assert!(
                    panel.contains(center),
                    "selected row is visible: {center:?} in {panel:?}"
                );
            };
            let initial = open_frame_at(
                &context,
                &mut palette,
                sources(&recent, &result),
                vec![],
                layout,
            )
            .0;
            verify(&initial, &result.paths[0]);
            // Target a mounted row inside the scrollable side of the split.
            let row = initial
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.label() == Some(result.paths[0].to_string_lossy().as_ref()))
                        .then(|| node.bounds())
                        .flatten()
                })
                .expect("initial result bounds");
            let pointer = egui::pos2(
                ((row.x0 + row.x1) / 2.0) as f32,
                ((row.y0 + row.y1) / 2.0) as f32,
            );
            open_frame_at(
                &context,
                &mut palette,
                sources(&recent, &result),
                vec![egui::Event::PointerMoved(pointer)],
                layout,
            );
            open_frame_at(
                &context,
                &mut palette,
                sources(&recent, &result),
                vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -400.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                }],
                layout,
            );
            for _ in 0..40 {
                open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![],
                    layout,
                );
            }
            let scrolled = open_frame_at(
                &context,
                &mut palette,
                sources(&recent, &result),
                vec![],
                layout,
            )
            .0;
            assert_eq!(
                palette.selected_path.as_ref(),
                Some(&result.paths[0]),
                "manual scrolling does not change keyboard selection"
            );
            assert!(
                !scrolled
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("scrolled tree")
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label()
                        == Some(result.paths[0].to_string_lossy().as_ref())),
                "idle frames must not recenter a manually scrolled list"
            );
            let (clicked_path, point) = scrolled
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree")
                .nodes
                .iter()
                .find_map(|(_, node)| {
                    if node.role() != egui::accesskit::Role::Button {
                        return None;
                    }
                    let label = node
                        .label()
                        .filter(|label| label.starts_with("C:/media/"))?;
                    let rect = node.bounds()?;
                    let point = egui::pos2(
                        (rect.x0 + rect.x1) as f32 * 0.5,
                        (rect.y0 + rect.y1) as f32 * 0.5,
                    );
                    let name = Path::new(label).file_name()?.to_str()?;
                    let (_, clip) = picker_text(&scrolled, name)?;
                    // Virtualized overscan rows also have accessibility nodes;
                    // their centers can be outside the actual scroll viewport.
                    (clip.contains(point) && point.y < size.y - 12.0)
                        .then(|| (PathBuf::from(label), point))
                })
                .expect("visible scrolled row");
            // Settle the hovered row's inline remove control before exercising
            // its ordinary click. Batched move/press is a separate row test.
            for _ in 0..2 {
                open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![egui::Event::PointerMoved(point)],
                    layout,
                );
            }
            let button = |pressed| egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::ALT,
            };
            open_frame_at(
                &context,
                &mut palette,
                sources(&recent, &result),
                vec![egui::Event::PointerMoved(point), button(true)],
                layout,
            );
            assert_eq!(
                open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![button(false)],
                    layout
                )
                .1,
                [Choice::Open(RecentAction::Open(
                    clicked_path,
                    RecentKind::File,
                    OpenTarget::Replace
                ))],
                "scrolled pointer at {size:?}/{scale}: {point:?}"
            );
            open_frame_at(
                &context,
                &mut palette,
                sources(&recent, &result),
                vec![key(egui::Key::ArrowUp, egui::Modifiers::NONE)],
                layout,
            );
            verify(
                &open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![],
                    layout,
                )
                .0,
                &result.paths[999],
            );
            assert_eq!(
                open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![key(egui::Key::Enter, egui::Modifiers::CTRL)],
                    layout
                )
                .1,
                [Choice::Open(RecentAction::Open(
                    result.paths[999].clone(),
                    RecentKind::File,
                    OpenTarget::Window
                ))]
            );
            for index in 0..8 {
                open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
                    layout,
                );
                verify(
                    &open_frame_at(
                        &context,
                        &mut palette,
                        sources(&recent, &result),
                        vec![],
                        layout,
                    )
                    .0,
                    &result.paths[index],
                );
            }
            // An asynchronous reorder keeps the selected path and reveals its new row.
            let selected = result.paths[7].clone();
            result.paths.swap(7, 995);
            verify(
                &open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![],
                    layout,
                )
                .0,
                &selected,
            );
            result.error = Some(
                ("Cannot search this folder: ".to_owned() + &"long diagnostic ".repeat(40)).into(),
            );
            for _ in 0..3 {
                open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![],
                    layout,
                );
            }
            verify(
                &open_frame_at(
                    &context,
                    &mut palette,
                    sources(&recent, &result),
                    vec![],
                    layout,
                )
                .0,
                &selected,
            );
        }
    }

    #[test]
    fn file_search_refusal_is_localized_at_paint_time_without_changing_results() {
        use towavue_runtime_windows::{FileSearchFailure, FileSearchRequest, FileSearchResult};
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            let mut palette = CommandPalette::default();
            palette.open_files(false);
            palette.query = "image".into();
            let result = FileSearchResult {
                folders: Default::default(),
                request: FileSearchRequest {
                    scope: towavue_runtime_windows::FileSearchScope::RecursiveEntries,
                    root: PathBuf::from("C:/owned"),
                    query: "image".into(),
                },
                paths: vec![],
                matches: 0,
                skipped: 0,
                error: Some(FileSearchFailure::InvalidRequest),
            };
            let sources = OpenSources {
                search: Some(&result),
                ..Default::default()
            };
            for (language, expected) in [
                (
                    crate::localization::Language::Japanese,
                    "検索にはフォルダーの絶対パスと空でない検索語が必要です",
                ),
                (
                    crate::localization::Language::English,
                    "Search requires an absolute folder and a nonempty query",
                ),
            ] {
                crate::localization::set_language(&context, language);
                let layout = (egui::vec2(320.0, 240.0), 30.0, density);
                for _ in 0..3 {
                    open_frame_at(&context, &mut palette, sources, vec![], layout);
                }
                let output = open_frame_at(&context, &mut palette, sources, vec![], layout).0;
                let (text, clip) = picker_text(&output, expected).expect("localized error label");
                assert!(clip.intersects(text.visual_bounding_rect()));
                assert!(result.paths.is_empty());
                assert_eq!(result.matches, 0);
                assert_eq!(palette.query, "image");
            }
        }
    }

    #[test]
    fn file_and_folder_picker_preserve_event_modifiers_for_enter_and_click() {
        for folders in [false, true] {
            for pointer in [false, true] {
                for (modifiers, target) in [
                    (egui::Modifiers::NONE, OpenTarget::Tab),
                    (egui::Modifiers::CTRL, OpenTarget::Window),
                    (egui::Modifiers::ALT, OpenTarget::Replace),
                    (
                        egui::Modifiers::CTRL | egui::Modifiers::ALT,
                        OpenTarget::Window,
                    ),
                ] {
                    let context = crate::fonts::test_context();
                    context.enable_accesskit();
                    let mut palette = CommandPalette::default();
                    palette.open_files(folders);
                    let files = [PathBuf::from("C:/media/日本語 image.png")];
                    let directories = [PathBuf::from("C:/media/folder.mp4")];
                    let sources = OpenSources {
                        files: &files,
                        folders: &directories,
                        folder: None,
                        ..Default::default()
                    };
                    for _ in 0..4 {
                        open_frame(&context, &mut palette, sources, vec![]);
                    }
                    let path = if folders { &directories[0] } else { &files[0] };
                    let choices = if pointer {
                        let output = open_frame(&context, &mut palette, sources, vec![]).0;
                        let tree = output.platform_output.accesskit_update.expect("tree");
                        let (_, node) = tree
                            .nodes
                            .iter()
                            .find(|(_, node)| node.label() == Some(path.to_string_lossy().as_ref()))
                            .expect("path row");
                        let rect = node.bounds().expect("row bounds");
                        let pos = egui::pos2(
                            (rect.x0 + rect.x1) as f32 / 2.0,
                            (rect.y0 + rect.y1) as f32 / 2.0,
                        );
                        let button = |pressed| egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers,
                        };
                        open_frame(
                            &context,
                            &mut palette,
                            sources,
                            vec![egui::Event::PointerMoved(pos)],
                        );
                        open_frame(&context, &mut palette, sources, vec![button(true)]);
                        open_frame(&context, &mut palette, sources, vec![button(false)]).1
                    } else {
                        open_frame(
                            &context,
                            &mut palette,
                            sources,
                            vec![key(egui::Key::Enter, modifiers)],
                        )
                        .1
                    };
                    assert_eq!(
                        choices,
                        [Choice::Open(RecentAction::Open(
                            path.clone(),
                            if folders {
                                RecentKind::Folder
                            } else {
                                RecentKind::File
                            },
                            target
                        ))]
                    );
                }
            }
        }
    }

    #[test]
    fn picker_prefix_reset_and_ime_keep_text_editing_separate_from_opening() {
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette::default();
        let files = [PathBuf::from("C:/media/open file.png")];
        let sources = OpenSources {
            files: &files,
            ..Default::default()
        };
        palette.open_files(true);
        for _ in 0..3 {
            open_frame(&context, &mut palette, sources, vec![]);
        }
        open_frame(
            &context,
            &mut palette,
            sources,
            vec![
                key(egui::Key::A, egui::Modifiers::COMMAND),
                egui::Event::Text(">".into()),
            ],
        );
        assert_eq!(palette.query, ">");
        open_frame(
            &context,
            &mut palette,
            sources,
            vec![key(egui::Key::Backspace, egui::Modifiers::NONE)],
        );
        assert!(palette.query.is_empty());
        assert_eq!(
            open_frame(
                &context,
                &mut palette,
                sources,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)]
            )
            .1,
            [Choice::Open(RecentAction::Open(
                files[0].clone(),
                RecentKind::File,
                OpenTarget::Tab
            ))]
        );
        for modifiers in [egui::Modifiers::CTRL, egui::Modifiers::ALT] {
            palette.open_files(false);
            open_frame(&context, &mut palette, sources, vec![]);
            assert!(
                open_frame(
                    &context,
                    &mut palette,
                    sources,
                    vec![
                        egui::Event::Ime(egui::ImeEvent::Commit("open".into())),
                        key(egui::Key::Enter, modifiers),
                    ]
                )
                .1
                .is_empty()
            );
        }
        palette.reset();
        open_frame(
            &context,
            &mut palette,
            sources,
            vec![egui::Event::Text("open file".into())],
        );
        assert_eq!(
            palette.query, ">open file",
            "reopening resets the persisted text cursor"
        );
        assert_eq!(
            open_frame(
                &context,
                &mut palette,
                sources,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)]
            )
            .1,
            [Choice::Command(CommandId::OpenFile)]
        );
    }

    #[test]
    fn file_search_keeps_recent_priority_shell_ties_and_selected_path_after_refresh() {
        use towavue_core::{
            FolderMediaItem, FolderSnapshot, FolderSnapshotSource, MediaKind, ShellIdentity,
        };
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette::default();
        palette.open_files(false);
        palette.query = "image".into();
        let files = [PathBuf::from("C:/elsewhere/recent-image.png")];
        let mut folder = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![0]),
            folder_path: "C:/media".into(),
            items: ["recent-image.png", "image2.png", "image1.png"]
                .into_iter()
                .enumerate()
                .map(|(id, name)| FolderMediaItem {
                    identity: ShellIdentity::new(vec![id as u8]),
                    path: if id == 0 {
                        files[0].clone()
                    } else {
                        Path::new("C:/media").join(name)
                    },
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: std::time::SystemTime::now(),
        };
        for _ in 0..3 {
            open_frame(
                &context,
                &mut palette,
                OpenSources {
                    files: &files,
                    folder: Some(&folder),
                    ..Default::default()
                },
                vec![],
            );
        }
        assert_eq!(palette.selected_path.as_ref(), Some(&files[0]));
        open_frame(
            &context,
            &mut palette,
            OpenSources {
                files: &files,
                folder: Some(&folder),
                ..Default::default()
            },
            vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        );
        assert_eq!(
            palette.selected_path.as_ref(),
            Some(&folder.items[1].path),
            "deduplicate history and preserve Shell score ties"
        );
        let selected = palette.selected_path.clone().expect("selected path");
        folder.items.swap(1, 2);
        assert_eq!(
            open_frame(
                &context,
                &mut palette,
                OpenSources {
                    files: &files,
                    folder: Some(&folder),
                    ..Default::default()
                },
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)]
            )
            .1,
            [Choice::Open(RecentAction::Open(
                selected,
                RecentKind::File,
                OpenTarget::Tab
            ))]
        );
        assert_eq!(
            path_score(Path::new("C:/Media/日本語.png"), "日本"),
            Some(1)
        );
        assert_eq!(
            path_score(Path::new("C:/Media/holiday-image.png"), "hlimg"),
            Some(3)
        );
        assert_eq!(
            path_score(Path::new("C:/Media/holiday.png"), "media/hol"),
            Some(2)
        );
        assert_eq!(path_score(Path::new("C:/Media/holiday.png"), "other"), None);
    }

    #[test]
    fn accessibility_names_and_replaces_the_query_without_running_commands() {
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        let mut palette = CommandPalette::default();
        let frame = |palette: &mut CommandPalette, events| {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    assert_eq!(
                        palette.show(
                            &context,
                            CommandContext {
                                palette_open: true,
                                ..Default::default()
                            },
                            &ShortcutBindings::default(),
                            0.0,
                        ),
                        (None, false),
                    );
                },
            )
        };
        for _ in 0..3 {
            frame(&mut palette, vec![]);
        }
        let query_id = egui::Id::new("command-palette-query").accesskit_id();
        let request = |target_node, value: &str| {
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node,
                data: Some(egui::accesskit::ActionData::Value(value.into())),
            })
        };
        for (value, expected) in [
            ("Open", "Open"),
            ("日本語 café 🎞️", "日本語 café 🎞️"),
            ("", ""),
            ("Open\nfile", "Open file"),
        ] {
            let output = frame(&mut palette, vec![request(query_id, value)]);
            assert_eq!(palette.query, expected);
            let tree = output.platform_output.accesskit_update.expect("tree");
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(id, _)| *id == query_id)
                .expect("accessible query field");
            assert_eq!(node.label(), Some("Search files and folders"));
            assert_eq!(node.role(), egui::accesskit::Role::TextInput);
            assert!(node.supports_action(egui::accesskit::Action::SetValue));
            assert_eq!(node.value(), Some(expected));
            for (_, node) in &tree.nodes {
                if node.role() == egui::accesskit::Role::Button {
                    assert!(node.toggled().is_none(), "commands are not toggle switches");
                }
            }
            assert!(output.platform_output.commands.is_empty());
        }
        frame(
            &mut palette,
            vec![request(
                egui::Id::new("other").accesskit_id(),
                "wrong target",
            )],
        );
        assert_eq!(palette.query, "Open file");
        frame(
            &mut palette,
            vec![
                request(query_id, "first"),
                request(query_id, "Open"),
                egui::Event::Text(" folder".into()),
            ],
        );
        assert_eq!(palette.query, "Open folder");
    }

    #[test]
    fn palette_pastes_copies_and_cuts_unicode_without_running_commands() {
        for text in ["open", "日本語 café 🎞️"] {
            let context = crate::fonts::test_context();
            let mut palette = CommandPalette::default();
            palette.open_files(false);
            let commands = CommandContext {
                palette_open: true,
                ..Default::default()
            };
            let shortcuts = ShortcutBindings::default();
            let frame = |palette: &mut CommandPalette, events| {
                context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480.0, 300.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |_| {
                        assert_eq!(
                            palette.show(&context, commands, &shortcuts, 0.0),
                            (None, false)
                        );
                    },
                )
            };
            for _ in 0..3 {
                frame(&mut palette, vec![]);
            }
            frame(&mut palette, vec![egui::Event::Paste(text.into())]);
            assert_eq!(palette.query, text);
            frame(
                &mut palette,
                vec![egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers {
                        ctrl: true,
                        command: true,
                        ..Default::default()
                    },
                }],
            );
            let copied = frame(&mut palette, vec![egui::Event::Copy]);
            assert!(matches!(copied.platform_output.commands.as_slice(),
                [egui::OutputCommand::CopyText(value)] if value == text));
            assert_eq!(palette.query, text);
            let cut = frame(&mut palette, vec![egui::Event::Cut]);
            assert!(matches!(cut.platform_output.commands.as_slice(),
                [egui::OutputCommand::CopyText(value)] if value == text));
            assert!(palette.query.is_empty());
            frame(&mut palette, vec![egui::Event::Paste(text.into())]);
            assert_eq!(palette.query, text);
        }
    }

    #[test]
    fn command_groups_follow_filtered_matches_and_similar_commands_execute() {
        let context = crate::fonts::test_context();
        for (query, history, recent, other, similar) in [
            (">open", vec![], false, false, true),
            (">open", vec![CommandId::OpenFile], true, true, true),
            (">open", vec![CommandId::TogglePause], false, false, true),
            (">file open", vec![], false, false, true),
        ] {
            let mut palette = CommandPalette {
                query: query.into(),
                ..Default::default()
            };
            let sources = OpenSources {
                commands: &history,
                ..Default::default()
            };
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                output = open_frame_at(
                    &context,
                    &mut palette,
                    sources,
                    vec![],
                    (egui::vec2(800.0, 600.0), 0.0, 1.0),
                )
                .0;
            }
            assert_eq!(
                picker_text(&output, "RECENTLY USED").is_some(),
                recent,
                "{query}"
            );
            assert_eq!(
                picker_text(&output, "OTHER COMMANDS").is_some(),
                other,
                "{query}"
            );
            assert_eq!(
                picker_text(&output, "SIMILAR COMMANDS").is_some(),
                similar,
                "{query}"
            );
            if similar {
                let selected = palette.selected_command.expect("suggestion");
                let chosen = open_frame_at(
                    &context,
                    &mut palette,
                    sources,
                    vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                    (egui::vec2(800.0, 600.0), 0.0, 1.0),
                )
                .1;
                assert_eq!(chosen, [Choice::Command(selected)]);
            }
        }
    }

    #[test]
    fn command_history_groups_keep_identity_and_remove_without_running() {
        for size in [egui::vec2(600.0, 400.0), egui::vec2(240.0, 180.0)] {
            for density in [1.0, 1.25, 2.0] {
                let context = crate::fonts::test_context();
                context.enable_accesskit();
                context.global_style_mut(|style| {
                    style.animation_time = 0.0;
                    style.scroll_animation = egui::style::ScrollAnimation::none();
                    style.interaction.tooltip_delay = 60.0;
                });
                let mut palette = CommandPalette::default();
                let mut history = vec![
                    CommandId::OpenFolder,
                    CommandId::OpenFile,
                    CommandId::TogglePause,
                ];
                let layout = (size, 0.0, density);
                let frame = |palette: &mut CommandPalette, history: &[CommandId], events| {
                    open_frame_at(
                        &context,
                        palette,
                        OpenSources {
                            commands: history,
                            ..Default::default()
                        },
                        events,
                        layout,
                    )
                };
                let mut output = egui::FullOutput::default();
                for _ in 0..5 {
                    output = frame(&mut palette, &history, vec![]).0;
                }
                assert_eq!(palette.selected_command, Some(CommandId::OpenFolder));
                assert!(picker_text(&output, "RECENTLY USED").is_some());
                assert!(picker_text(&output, "OTHER COMMANDS").is_some());
                let folder_y = picker_text(&output, "Open folder")
                    .expect("first MRU")
                    .0
                    .pos
                    .y;
                let file_y = picker_text(&output, "Open file")
                    .expect("second MRU")
                    .0
                    .pos
                    .y;
                assert!(
                    (file_y - folder_y - (RESULT_HEIGHT + crate::chrome::ITEM_GAP)).abs() < 1.0
                );
                frame(
                    &mut palette,
                    &history,
                    vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
                );
                assert_eq!(palette.selected_command, Some(CommandId::OpenFile));
                history.swap(0, 1);
                frame(&mut palette, &history, vec![]);
                assert_eq!(
                    palette.selected_command,
                    Some(CommandId::OpenFile),
                    "asynchronous reorder retains command identity"
                );
                assert_eq!(
                    frame(
                        &mut palette,
                        &history,
                        vec![key(egui::Key::Enter, egui::Modifiers::NONE)]
                    )
                    .1,
                    [Choice::Command(CommandId::OpenFile)]
                );
                output = frame(&mut palette, &history, vec![]).0;
                let label = "Remove Open file from Recently Used";
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                let bounds = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some(label))
                    .expect("selected removal button")
                    .1
                    .bounds()
                    .expect("button bounds");
                let position = egui::pos2(
                    bounds.x0 as f32 + 2.0,
                    ((bounds.y0 + bounds.y1) / 2.0) as f32,
                );
                frame(
                    &mut palette,
                    &history,
                    vec![egui::Event::PointerMoved(position)],
                );
                let button = |pressed| egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                assert!(
                    frame(&mut palette, &history, vec![button(true)])
                        .1
                        .is_empty()
                );
                assert_eq!(
                    frame(&mut palette, &history, vec![button(false)]).1,
                    [Choice::RemoveCommand(CommandId::OpenFile)]
                );
                history.retain(|command| *command != CommandId::OpenFile);
                for _ in 0..3 {
                    output = frame(&mut palette, &history, vec![egui::Event::PointerGone]).0;
                }
                assert_eq!(palette.selected_command, Some(CommandId::OpenFolder));
                assert!(
                    picker_text(&output, "Open file").is_some(),
                    "removing MRU keeps the ordinary command"
                );
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                assert!(
                    !tree
                        .nodes
                        .iter()
                        .any(|(_, node)| node.label() == Some(label))
                );
            }
        }
    }

    pub(super) fn picker_text<'a>(
        output: &'a egui::FullOutput,
        label: &str,
    ) -> Option<(&'a egui::epaint::TextShape, egui::Rect)> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some((text, shape.clip_rect))
            }
            _ => None,
        })
    }

    #[test]
    fn palette_recovers_full_height_after_shrinking_with_the_window() {
        let paths: Vec<_> = (0..80)
            .map(|i| PathBuf::from(format!("C:/media/item-{i:03}.png")))
            .collect();
        let sources = OpenSources {
            files: &paths,
            ..Default::default()
        };
        for density in [1.0, 1.25, 2.0] {
            for files in [false, true] {
                let context = crate::fonts::test_context();
                context.global_style_mut(|style| {
                    crate::chrome::style(style);
                    style.animation_time = 0.0;
                });
                let mut palette = CommandPalette::default();
                if files {
                    palette.open_files(false);
                }
                for height in [720.0, 240.0, 720.0, 320.0, 720.0] {
                    let layout = (egui::vec2(640.0, height), 32.0, density);
                    for _ in 0..4 {
                        open_frame_at(&context, &mut palette, sources, vec![], layout);
                    }
                    let panel = context
                        .memory(|m| m.area_rect("command-palette"))
                        .expect("open palette");
                    let expected = (height - 76.0).min(400.0);
                    assert!(
                        (panel.top() - 38.0).abs() <= 1.0
                            && (panel.height() - expected).abs() <= 1.0,
                        "{layout:?} files={files} panel={panel:?} expected={expected}"
                    );
                }
            }
        }
    }

    #[test]
    fn picker_keyboard_reveals_only_at_edges_and_wraps_virtual_rows() {
        let mut reverse_coverage = (false, false);
        for size in [egui::vec2(600.0, 400.0), egui::vec2(240.0, 180.0)] {
            for density in [1.0, 1.25, 2.0] {
                for mode in 0..3 {
                    let context = crate::fonts::test_context();
                    context.enable_accesskit();
                    context.global_style_mut(|style| {
                        crate::chrome::style(style);
                        style.animation_time = 0.0;
                        style.scroll_animation = egui::style::ScrollAnimation::none();
                        style.interaction.tooltip_delay = 60.0;
                    });
                    let paths: Vec<_> = (0..80)
                        .map(|index| PathBuf::from(format!("C:/media/item-{index:03}.png")))
                        .collect();
                    let sources = OpenSources {
                        files: &paths,
                        folders: &paths,
                        ..Default::default()
                    };
                    let mut palette = CommandPalette::default();
                    if mode != 0 {
                        palette.open_files(mode == 2);
                    }
                    let layout = (size, 30.0, density);
                    let render = |palette: &mut CommandPalette, events| {
                        open_frame_at(&context, palette, sources, events, layout).0
                    };
                    let mut output = render(&mut palette, vec![]);
                    for _ in 0..4 {
                        output = render(&mut palette, vec![]);
                    }
                    let definitions: Vec<_> = command_definitions()
                        .iter()
                        .filter(|definition| !options::child(definition.id))
                        .collect();
                    let title = |palette: &CommandPalette| -> String {
                        if mode == 0 {
                            let definition = definitions
                                .iter()
                                .find(|definition| Some(definition.id) == palette.selected_command)
                                .expect("selected command");
                            search::title(definition, localization::Language::English).into()
                        } else {
                            palette
                                .selected_path
                                .as_ref()
                                .expect("path")
                                .file_name()
                                .expect("fixture filename")
                                .to_string_lossy()
                                .into_owned()
                        }
                    };
                    // Cover a full command cycle even when new global commands are added.
                    let steps = if mode == 0 {
                        2 * definitions
                            .iter()
                            .filter(|definition| {
                                definition.is_enabled(CommandContext {
                                    palette_open: true,
                                    ..Default::default()
                                })
                            })
                            .count()
                    } else {
                        24
                    };
                    let mut unchanged_visible_steps = 0;
                    let mut edge_steps = 0;
                    for _ in 0..steps {
                        let old_title = title(&palette);
                        let (old, clip) = picker_text(&output, &old_title).expect("selected text");
                        let old_position = old.pos;
                        let old_index = palette.selected.expect("selected row");
                        output = render(
                            &mut palette,
                            vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
                        );
                        for _ in 0..3 {
                            output = render(&mut palette, vec![]);
                        }
                        let index = palette.selected.expect("selected row");
                        let selected_title = title(&palette);
                        let (selected, selected_clip) = picker_text(&output, &selected_title)
                            .unwrap_or_else(|| {
                                panic!("revealed selection: {selected_title} at {size:?} {density}")
                            });
                        let bottom = selected.pos.y + selected.galley.size().y;
                        assert!(
                            selected.pos.y >= selected_clip.top() - 1.0
                                && bottom <= selected_clip.bottom() + 1.0,
                            "selection outside viewport: {mode} {size:?} {density} {selected_title} {bottom} {selected_clip:?}; viewport height={}",
                            palette.list_height
                        );
                        if index > old_index {
                            let expected = old_position.y
                                + (index - old_index) as f32
                                    * (RESULT_HEIGHT + crate::chrome::ITEM_GAP);
                            let row_margin = (RESULT_HEIGHT - selected.galley.size().y) * 0.5;
                            // Command rows scroll inside the actual viewport. The popup's
                            // extended paint clip includes the outer bottom padding as well.
                            let bottom = if mode == 0 {
                                selected_clip.top() + palette.list_height - crate::chrome::ITEM_GAP
                            } else {
                                selected_clip.bottom()
                            };
                            if expected + selected_clip.top() - clip.top()
                                + selected.galley.size().y
                                + row_margin
                                <= bottom
                            {
                                assert!(
                                    (selected.pos.y - expected - selected_clip.top() + clip.top())
                                        .abs()
                                        <= 1.1,
                                    "visible rows must not recenter: {mode} {size:?} {density} {old_index}->{index} expected={expected} actual={} old_clip={clip:?} new_clip={selected_clip:?}",
                                    selected.pos.y
                                );
                                unchanged_visible_steps += 1;
                            } else {
                                edge_steps += 1;
                            }
                        }
                    }
                    assert!(
                        edge_steps > 0,
                        "no forward scroll: {mode} {size:?} {density}"
                    );
                    // With symmetric margins a compact viewport can fit a heading
                    // and just one whole result. Every move may cross an edge.
                    if palette.list_height
                        >= HEADING_HEIGHT + 2.0 * (RESULT_HEIGHT + crate::chrome::ITEM_GAP)
                    {
                        assert!(
                            unchanged_visible_steps > 0,
                            "no in-view moves: {mode} {size:?} {density}"
                        );
                    }
                    let mut reverse_visible = 0;
                    let mut reverse_edges = 0;
                    for _ in 0..steps {
                        let old_title = title(&palette);
                        let (old, clip) = picker_text(&output, &old_title).expect("selected text");
                        let old_y = old.pos.y;
                        let old_index = palette.selected.expect("selected row");
                        output = render(
                            &mut palette,
                            vec![key(egui::Key::ArrowUp, egui::Modifiers::NONE)],
                        );
                        for _ in 0..3 {
                            output = render(&mut palette, vec![]);
                        }
                        let index = palette.selected.expect("selected row");
                        let (selected, selected_clip) =
                            picker_text(&output, &title(&palette)).expect("revealed selection");
                        if index < old_index {
                            let expected = old_y
                                - (old_index - index) as f32
                                    * (RESULT_HEIGHT + crate::chrome::ITEM_GAP);
                            let row_margin = (RESULT_HEIGHT - selected.galley.size().y) * 0.5;
                            if expected - row_margin
                                >= clip.top() + f32::from(crate::chrome::PADDING)
                            {
                                assert!(
                                    (selected.pos.y - expected - selected_clip.top() + clip.top())
                                        .abs()
                                        <= 1.1,
                                    "reverse inside viewport must not scroll: mode={mode}, {size:?}, {density}, {old_index}->{index}, expected={expected}, actual={}",
                                    selected.pos.y
                                );
                                reverse_visible += 1;
                            } else {
                                reverse_edges += 1;
                            }
                        }
                    }
                    // Disabled command gaps can span the entire compact viewport
                    // after grouping choices. Cover both branches across the
                    // layout matrix while checking every applicable move above.
                    reverse_coverage.0 |= reverse_visible > 0;
                    reverse_coverage.1 |= reverse_edges > 0;
                    // Reopen and wrap directly from the first to last enabled row, then back.
                    if mode == 0 {
                        palette.reset();
                    } else {
                        palette.open_files(mode == 2);
                    }
                    for _ in 0..4 {
                        render(&mut palette, vec![]);
                    }
                    let first = title(&palette);
                    render(
                        &mut palette,
                        vec![key(egui::Key::ArrowUp, egui::Modifiers::NONE)],
                    );
                    for _ in 0..3 {
                        output = render(&mut palette, vec![]);
                    }
                    let last = title(&palette);
                    assert_ne!(last, first);
                    let (text, clip) = picker_text(&output, &last).expect("last row rendered");
                    assert!(
                        text.pos.y >= clip.top() - 1.0
                            && text.pos.y + text.galley.size().y <= clip.bottom() + 1.0
                    );
                    render(
                        &mut palette,
                        vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
                    );
                    for _ in 0..3 {
                        output = render(&mut palette, vec![]);
                    }
                    assert_eq!(title(&palette), first);
                    let (text, clip) = picker_text(&output, &first).expect("first row rendered");
                    assert!(
                        text.pos.y >= clip.top() - 1.0
                            && text.pos.y + text.galley.size().y <= clip.bottom() + 1.0
                    );
                    if mode != 0 {
                        let tree = output
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .expect("accessibility tree");
                        let visible_paths = tree
                            .nodes
                            .iter()
                            .filter(|(_, node)| {
                                node.label()
                                    .is_some_and(|label| label.starts_with("C:/media/"))
                            })
                            .count();
                        assert!(visible_paths < 20, "retain bounded virtual rows");
                    }
                    let before = picker_text(&output, &first).expect("first row").0.pos.y;
                    let point = picker_text(&output, &first).expect("first row").1.center();
                    render(
                        &mut palette,
                        vec![
                            egui::Event::PointerMoved(point),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, -88.0),
                                phase: egui::TouchPhase::Move,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                    for _ in 0..40 {
                        output = render(&mut palette, vec![]);
                    }
                    assert!(
                        picker_text(&output, &first)
                            .is_none_or(|(text, _)| text.pos.y < before - 20.0),
                        "manual wheel scrolls independently of selection"
                    );
                    let visible_text = |output: &egui::FullOutput| -> Vec<(String, egui::Pos2)> {
                        output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Text(text)
                                    if shape.clip_rect.intersects(egui::Rect::from_min_size(
                                        text.pos,
                                        text.galley.size(),
                                    )) =>
                                {
                                    Some((text.galley.job.text.clone(), text.pos))
                                }
                                _ => None,
                            })
                            .collect()
                    };
                    let settled = visible_text(&output);
                    for _ in 0..5 {
                        output = render(&mut palette, vec![]);
                    }
                    assert_eq!(
                        visible_text(&output),
                        settled,
                        "idle frames retain manual scroll"
                    );
                }
            }
        }
        assert!(reverse_coverage.0 && reverse_coverage.1);
    }

    #[test]
    fn picker_paths_follow_names_with_smaller_muted_text_and_bounded_rows() {
        for folders in [false, true] {
            for size in [
                egui::vec2(600.0, 400.0),
                egui::vec2(240.0, 180.0),
                egui::vec2(180.0, 110.0),
            ] {
                for density in [1.0, 1.25, 2.0] {
                    let context = crate::fonts::test_context();
                    context.global_style_mut(crate::chrome::style);
                    let mut palette = CommandPalette::default();
                    palette.open_files(folders);
                    let paths = [
                        PathBuf::from("C:/media/short.png"),
                        PathBuf::from(
                            "C:/a much longer parent folder/a very long file name that must truncate.png",
                        ),
                    ];
                    let sources = OpenSources {
                        files: &paths,
                        folders: &paths,
                        ..Default::default()
                    };
                    let mut output = egui::FullOutput::default();
                    for _ in 0..5 {
                        output = open_frame_at(
                            &context,
                            &mut palette,
                            sources,
                            vec![],
                            (size, 0.0, density),
                        )
                        .0;
                    }
                    for (index, path) in paths.iter().enumerate() {
                        // The smallest viewport virtualizes the second row below the
                        // divider. Reveal it before checking its painted text.
                        if index > 0 && palette.list_height < 2.0 * RESULT_HEIGHT {
                            output = open_frame_at(
                                &context,
                                &mut palette,
                                sources,
                                vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
                                (size, 0.0, density),
                            )
                            .0;
                            assert_eq!(palette.selected_path.as_ref(), Some(path));
                        }
                        let (name, clip) = picker_text(
                            &output,
                            &path
                                .file_name()
                                .expect("fixture filename")
                                .to_string_lossy(),
                        )
                        .expect("name");
                        let (parent, _) = picker_text(
                            &output,
                            &path.parent().expect("fixture parent").to_string_lossy(),
                        )
                        .expect("parent");
                        let gap = parent.pos.x - (name.pos.x + name.galley.size().x);
                        assert!(
                            (0.0..=12.0).contains(&gap),
                            "adjacent description: {gap} at {size:?}"
                        );
                        assert!(
                            parent.galley.job.sections[0].format.font_id.size
                                < name.galley.job.sections[0].format.font_id.size
                        );
                        assert_eq!(
                            parent.galley.job.sections[0].format.color,
                            if palette.selected_path.as_ref() == Some(path) {
                                crate::chrome::MUTED
                            } else {
                                crate::chrome::FAINT
                            }
                        );
                        assert!(
                            name.pos.x >= clip.left() - 1.0
                                && parent.pos.x + parent.galley.size().x <= clip.right() + 1.0
                        );
                        assert!(
                            (name.pos.y + name.galley.size().y / 2.0
                                - parent.pos.y
                                - parent.galley.size().y / 2.0)
                                .abs()
                                < 1.0
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn compact_palette_keeps_search_and_shortcut_columns_inside_the_window() {
        for (size, top) in [
            egui::vec2(960.0, 576.0),
            egui::vec2(480.0, 300.0),
            egui::vec2(240.0, 180.0),
        ]
        .into_iter()
        .flat_map(|size| [0.0, 30.0].map(|top| (size, top)))
        {
            let context = crate::fonts::test_context();
            context.global_style_mut(|style| {
                crate::chrome::style(style);
                style.animation_time = 0.0;
                style.scroll_animation = egui::style::ScrollAnimation::none();
                style.interaction.tooltip_delay = 0.0;
            });
            let mut palette = CommandPalette {
                query: ">open".into(),
                ..Default::default()
            };
            let commands = CommandContext {
                palette_open: true,
                ..Default::default()
            };
            let mut shortcuts = ShortcutBindings::default();
            shortcuts.set(
                CommandId::OpenFile,
                "Ctrl+O".parse().expect("file shortcut"),
            );
            let prefix = "Ctrl+Shift+K Ctrl+Shift+P Ctrl+Shift+S";
            shortcuts.set(
                CommandId::OpenFolder,
                prefix.parse().expect("folder prefix"),
            );
            let mut frame = |events| {
                let mut chosen = Vec::new();
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |_| {
                        if let (Some(command), _) =
                            palette.show(&context, commands, &shortcuts, top)
                        {
                            chosen.push(command);
                        }
                    },
                );
                (output, chosen)
            };
            for _ in 0..4 {
                frame(vec![]);
            }
            let (output, chosen) = frame(vec![]);
            assert!(chosen.is_empty());
            let panel = panel_rect(&output, &context);
            assert!(panel.left() >= 0.0 && panel.right() <= size.x);
            assert!((panel.top() - top - 6.0).abs() <= 1.0 && panel.bottom() <= size.y);
            assert!(panel.width() <= 600.0);
            assert!(
                output.platform_output.ime.is_some(),
                "focused search supports IME"
            );
            let search = context
                .read_response("command-palette-query".into())
                .expect("search widget")
                .rect;
            assert!((search.height() - RESULT_HEIGHT).abs() <= 1.0);
            assert!(
                search.width() >= panel.width() - 24.0,
                "full-width search: {search:?} inside {panel:?} at {size:?}"
            );
            let text = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                        _ => None,
                    })
                    .expect("separate command/shortcut text")
            };
            let file = text("Open file");
            assert_eq!(
                text(">open").galley.job.sections[0].format.color,
                crate::chrome::FOREGROUND
            );
            // The footer leaves only one visible command in a short window.
            // Reveal the second row before testing its clipped content and tooltip.
            frame(vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)]);
            for _ in 0..3 {
                frame(vec![]);
            }
            let second = frame(vec![]).0;
            let folder = picker_text(&second, "Open folder")
                .expect("revealed folder")
                .0;
            assert!((file.pos.x - folder.pos.x).abs() < 1.0);
            assert!(picker_text(&output, "OTHER COMMANDS").is_none());
            for (command, output) in [(file, &output), (folder, &second)] {
                let center = command.pos.y + command.galley.size().y * 0.5;
                let keys: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(key)
                            if matches!(
                                key.galley.text(),
                                "Ctrl" | "Shift" | "O" | "K" | "P" | "S"
                            ) && (key.pos.y + key.galley.size().y * 0.5 - center).abs()
                                <= 1.0 =>
                        {
                            let visible = key.visual_bounding_rect().intersect(shape.clip_rect);
                            visible.is_positive().then_some(visible)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(!keys.is_empty(), "individual shortcut keycaps");
                for key in keys {
                    assert!(key.left() >= command.pos.x + command.galley.size().x - 1.0);
                    assert!(key.right() < panel.right());
                }
            }
            let pos = egui::pos2(folder.pos.x + 32.0, folder.pos.y + 7.0);
            for _ in 0..3 {
                frame(vec![egui::Event::PointerMoved(pos)]);
            }
            let tooltip = frame(vec![]).0;
            let label = format!("Open folder ({prefix})");
            let tooltip = tooltip
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                    _ => None,
                })
                .expect("complete shortcut tooltip");
            assert!(tooltip.pos.x >= 0.0 && tooltip.pos.x + tooltip.galley.size().x <= size.x);
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            let (_, chosen) = frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            assert_eq!(chosen, [CommandId::OpenFolder]);
        }
    }

    #[test]
    fn outside_press_closes_palette_and_hands_off_to_the_background() {
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette::default();
        let mut open = true;
        let outside = egui::pos2(40.0, 540.0);
        let frame = |palette: &mut CommandPalette, open: &mut bool, events| {
            let mut background_clicked = false;
            let mut closed = false;
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 576.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    background_clicked |= ui
                        .put(
                            egui::Rect::from_min_size(
                                egui::pos2(10.0, 520.0),
                                egui::vec2(100.0, 40.0),
                            ),
                            egui::Button::new("Background"),
                        )
                        .clicked();
                    if *open {
                        let (command, close) = palette.show(
                            &context,
                            CommandContext {
                                palette_open: true,
                                ..Default::default()
                            },
                            &ShortcutBindings::default(),
                            0.0,
                        );
                        assert!(command.is_none());
                        if close {
                            *open = false;
                            closed = true;
                        }
                    }
                },
            );
            (background_clicked, closed)
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..3 {
            frame(&mut palette, &mut open, vec![]);
        }
        let inside = context
            .read_response("command-palette-query".into())
            .expect("query")
            .rect
            .center();
        frame(
            &mut palette,
            &mut open,
            vec![egui::Event::PointerMoved(inside), button(inside, true)],
        );
        frame(
            &mut palette,
            &mut open,
            vec![egui::Event::PointerMoved(outside)],
        );
        assert_eq!(
            frame(&mut palette, &mut open, vec![button(outside, false)]),
            (false, false),
            "a drag from the query is not a backdrop click"
        );
        frame(
            &mut palette,
            &mut open,
            vec![egui::Event::PointerMoved(outside)],
        );
        assert_eq!(
            frame(&mut palette, &mut open, vec![button(outside, true)]),
            (false, true)
        );
        assert_eq!(
            frame(&mut palette, &mut open, vec![button(outside, false)]),
            (true, false)
        );
        assert!(!open);
        assert_eq!(
            frame(&mut palette, &mut open, vec![]),
            (false, false),
            "handoff is not replayed on an idle frame"
        );
        for _ in 0..2 {
            frame(&mut palette, &mut open, vec![]);
        }
        frame(&mut palette, &mut open, vec![button(outside, true)]);
        assert_eq!(
            frame(&mut palette, &mut open, vec![button(outside, false)]),
            (true, false),
            "a fresh click reaches the background once the palette is closed"
        );
    }

    #[test]
    fn palette_accepts_text_navigation_enter_and_empty_results_across_layout_passes() {
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette::default();
        let commands = CommandContext {
            media_kind: Some(towavue_core::MediaKind::Video),
            palette_open: true,
            ..Default::default()
        };
        let shortcuts = ShortcutBindings::default();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let run = |palette: &mut CommandPalette, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 576.0),
                )),
                events,
                ..Default::default()
            };
            let mut chosen = Vec::new();
            let _ = context.run_ui(input, |_| {
                if let (Some(command), _) = palette.show(&context, commands, &shortcuts, 0.0) {
                    chosen.push(command);
                }
            });
            chosen
        };
        for _ in 0..3 {
            run(&mut palette, vec![]);
        }
        run(
            &mut palette,
            vec![
                egui::Event::Text("volume".into()),
                key(egui::Key::ArrowDown),
            ],
        );
        assert_eq!(palette.query, ">volume");
        assert_eq!(palette.selected, Some(1));
        assert_eq!(
            run(&mut palette, vec![key(egui::Key::Enter)]),
            vec![CommandId::VolumeUp]
        );
        palette.query = ">qzxvnonexistent".into();
        assert!(run(&mut palette, vec![key(egui::Key::Enter)]).is_empty());
        assert_eq!(palette.selected, None);
        palette.query = ">zoom".into();
        assert_eq!(
            run(&mut palette, vec![key(egui::Key::Enter)]),
            vec![CommandId::ZoomIn]
        );
        palette.query = ">crop".into();
        assert!(run(&mut palette, vec![key(egui::Key::Enter)]).is_empty());
        assert_eq!(palette.selected, None);
        let mut closed = false;
        let _ = context.run_ui(
            egui::RawInput {
                events: vec![key(egui::Key::Escape)],
                ..Default::default()
            },
            |_| {
                closed |= palette.show(&context, commands, &shortcuts, 0.0).1;
            },
        );
        assert!(closed);
    }

    #[test]
    fn list_navigation_pages_all_picker_modes_and_clamps_without_opening() {
        for density in [1.0, 1.25, 2.0] {
            for mode in 0..3 {
                let context = crate::fonts::test_context();
                context.set_pixels_per_point(density);
                let paths: Vec<_> = (0..80)
                    .map(|index| PathBuf::from(format!("C:/media/item-{index:03}.png")))
                    .collect();
                let sources = OpenSources {
                    files: &paths,
                    folders: &paths,
                    ..Default::default()
                };
                let mut palette = CommandPalette::default();
                if mode != 0 {
                    palette.open_files(mode == 2);
                }
                let frame = |palette: &mut CommandPalette, events| {
                    let (_, choices) = open_frame_at(
                        &context,
                        palette,
                        sources,
                        events,
                        (egui::vec2(600.0, 400.0), 40.0, density),
                    );
                    assert!(choices.is_empty());
                };
                for _ in 0..4 {
                    frame(&mut palette, vec![]);
                }
                let start = palette.selected.expect("first selection");
                let key = |key| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(&mut palette, vec![key(egui::Key::PageDown)]);
                let end = palette.selected.expect("page selection");
                assert!(end > start + 1, "mode {mode}");
                if mode != 0 {
                    assert_eq!(
                        end,
                        (palette.list_height / (RESULT_HEIGHT + crate::chrome::ITEM_GAP)).floor()
                            as usize
                    );
                }
                frame(&mut palette, vec![key(egui::Key::PageUp)]);
                if mode == 0 {
                    let page = (palette.list_height / (RESULT_HEIGHT + crate::chrome::ITEM_GAP))
                        .floor()
                        .max(1.0) as usize;
                    assert!(palette.selected.expect("enabled command") <= end.saturating_sub(page));
                } else {
                    assert_eq!(palette.selected, Some(start));
                }
                for _ in 0..30 {
                    frame(&mut palette, vec![key(egui::Key::PageDown)]);
                }
                let end = palette.selected;
                frame(&mut palette, vec![key(egui::Key::PageDown)]);
                assert_eq!(palette.selected, end, "page navigation must not wrap");
                palette.ime_composing = true;
                frame(&mut palette, vec![key(egui::Key::PageUp)]);
                assert_eq!(palette.selected, end, "IME owns candidate paging");
            }
        }
    }

    #[test]
    fn focused_palette_does_not_request_native_ime_cancellation() {
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette::default();
        let commands = CommandContext {
            palette_open: true,
            ..Default::default()
        };
        let shortcuts = ShortcutBindings::default();
        let mut run = |events| {
            context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_| {
                    assert_eq!(
                        palette.show(&context, commands, &shortcuts, 0.0),
                        (None, false)
                    );
                },
            )
        };
        for _ in 0..3 {
            run(vec![]);
        }
        for text in ["ｎ", "に", "にほ", "にほん", "にほんご", "日本語"] {
            for events in [
                vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: text.into(),
                    active_range_chars: Some(0..text.chars().count()),
                })],
                vec![],
            ] {
                let output = run(events);
                assert!(
                    !output
                        .platform_output
                        .ime
                        .expect("focused text input")
                        .should_interrupt_composition
                );
            }
        }
        let output = run(vec![
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: String::new(),
                active_range_chars: None,
            }),
            egui::Event::Ime(egui::ImeEvent::Commit("日本語".into())),
        ]);
        assert!(
            !output
                .platform_output
                .ime
                .expect("committed text input")
                .should_interrupt_composition
        );
        assert_eq!(palette.query, ">日本語");
    }

    #[test]
    fn ime_confirmation_and_cancel_do_not_run_or_close_the_palette() {
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette::default();
        let commands = CommandContext {
            palette_open: true,
            ..Default::default()
        };
        let shortcuts = ShortcutBindings::default();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let run = |palette: &mut CommandPalette, events| {
            let mut result = (None, false);
            let _ = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_| {
                    let (chosen, close) = palette.show(&context, commands, &shortcuts, 0.0);
                    result.0 = result.0.or(chosen);
                    result.1 |= close;
                },
            );
            result
        };
        for _ in 0..3 {
            run(&mut palette, vec![]);
        }
        run(
            &mut palette,
            vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "o".into(),
                active_range_chars: None,
            })],
        );
        assert_eq!(
            run(
                &mut palette,
                vec![
                    key(egui::Key::ArrowDown),
                    key(egui::Key::ArrowUp),
                    key(egui::Key::Enter)
                ]
            ),
            (None, false)
        );
        assert_eq!(
            run(
                &mut palette,
                vec![
                    egui::Event::Ime(egui::ImeEvent::Commit("open file".into())),
                    key(egui::Key::Enter)
                ]
            ),
            (None, false)
        );
        assert_eq!(palette.query, ">open file");
        assert_eq!(
            run(&mut palette, vec![key(egui::Key::Enter)]),
            (Some(CommandId::OpenFile), false)
        );
        run(
            &mut palette,
            vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "a".into(),
                active_range_chars: None,
            })],
        );
        assert_eq!(
            run(&mut palette, vec![key(egui::Key::Escape)]),
            (None, false)
        );
        assert_eq!(
            run(
                &mut palette,
                vec![
                    egui::Event::Ime(egui::ImeEvent::Preedit {
                        text: String::new(),
                        active_range_chars: None
                    }),
                    key(egui::Key::Escape)
                ]
            ),
            (None, false)
        );
        assert_eq!(
            run(&mut palette, vec![key(egui::Key::Escape)]),
            (None, true)
        );
        palette.reset();
        assert!(!palette.ime_composing);
        run(&mut palette, vec![]);
        run(
            &mut palette,
            vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "にほんご".into(),
                active_range_chars: Some(0..4),
            })],
        );
        assert_eq!(palette.query, ">にほんご");
        assert_eq!(
            run(
                &mut palette,
                vec![
                    key(egui::Key::Enter),
                    egui::Event::Ime(egui::ImeEvent::Commit("日本語".into()))
                ]
            ),
            (None, false)
        );
        assert_eq!(palette.query, ">日本語");
        run(
            &mut palette,
            vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "a".into(),
                active_range_chars: None,
            })],
        );
        assert!(palette.ime_composing);
        palette.reset();
        assert!(!palette.ime_composing);
        assert_eq!(palette.query, ">");
    }

    #[test]
    fn keyboard_selection_skips_disabled_commands_and_wraps() {
        let enabled = [true, false, true, false];
        assert_eq!(next_enabled(Some(0), &enabled, true), Some(2));
        assert_eq!(next_enabled(Some(2), &enabled, true), Some(0));
        assert_eq!(next_enabled(Some(0), &enabled, false), Some(2));
        assert_eq!(next_enabled(None, &[], true), None);
        assert_eq!(next_enabled(None, &[false, false], false), None);
        assert_eq!(next_enabled(None, &[false, true], true), Some(1));
    }
}
