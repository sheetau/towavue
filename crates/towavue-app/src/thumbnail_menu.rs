use crate::localization::Text;
use crate::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    pub tab: TabId,
    pub instance: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Gallery,
    GalleryFolder,
    ThumbnailView,
    Playlist,
    Status,
    Folder,
    Pin { tab: bool },
}

impl Scope {
    fn supports_original_file(self) -> bool {
        matches!(
            self,
            Self::Gallery | Self::GalleryFolder | Self::ThumbnailView
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Open,
    Parent(menu::OpenTarget),
    Window,
    Tab,
    Copy,
    Original,
    Folder(original_files::FolderAction),
    Properties,
    Reveal,
    RemoveHistory,
    File(file_operations::Kind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Intent {
    pub owner: Option<Owner>,
    pub scope: Scope,
    pub path: PathBuf,
    pub action: Action,
}

pub(crate) fn show(
    ui: &egui::Ui,
    response: &egui::Response,
    path: &Path,
    scope: Scope,
    owner: Option<Owner>,
    actions: &mut Vec<UiAction>,
) {
    if let Some(intent) = show_context(ui, response, path, scope, owner, None) {
        actions.push(UiAction::ThumbnailMenu(intent));
    }
}

pub(crate) fn show_context(
    ui: &egui::Ui,
    response: &egui::Response,
    path: &Path,
    scope: Scope,
    owner: Option<Owner>,
    folder: Option<(&original_files::Labels, bool)>,
) -> Option<Intent> {
    let language = localization::language(ui.ctx());
    let popup = egui::Popup::default_response_id(response);
    let owner_id = popup.with("thumbnail-owner");
    if egui::Popup::is_id_open(ui.ctx(), popup)
        && ui
            .ctx()
            .data(|data| data.get_temp::<Option<Owner>>(owner_id))
            != Some(owner)
    {
        egui::Popup::close_id(ui.ctx(), popup);
        return None;
    }
    let chosen =
        tab_menu::popup_with_pointer(ui, response, response, response.secondary_clicked(), |ui| {
            chrome::menu(ui);
            ui.set_min_width(170.0);
            let keyboard = menu::MenuKeyboard::begin(ui);
            let mut items = Vec::new();
            let mut chosen = None;
            if !matches!(scope, Scope::Playlist | Scope::Status) {
                for (label, action) in [
                    (Text::ThumbnailOpen.in_language(language), Action::Open),
                    (Text::OpenNewTab.in_language(language), Action::Tab),
                    (Text::OpenNewWindow.in_language(language), Action::Window),
                ] {
                    let response = ui.button(label);
                    items.push((response.id, response.enabled()));
                    if response.clicked() {
                        chosen = Some(action);
                    }
                }
                if scope == Scope::Gallery && path.parent().is_some() {
                    for (label, target) in [
                        (Text::CommandOpenFolder, menu::OpenTarget::Replace),
                        (Text::OpenFolderTab, menu::OpenTarget::Tab),
                        (Text::OpenFolderWindow, menu::OpenTarget::Window),
                    ] {
                        let response = ui.button(label.in_language(language));
                        items.push((response.id, response.enabled()));
                        if response.clicked() {
                            chosen = Some(Action::Parent(target));
                        }
                    }
                }
                chrome::separator(ui);
            }
            if scope.supports_original_file() {
                let row = ui
                    .add_enabled(
                        path.is_absolute(),
                        egui::Button::new(Text::CommandCopyFile.in_language(language)),
                    )
                    .on_hover_text(Text::OriginalFileHint.in_language(language));
                items.push((row.id, row.enabled()));
                if row.clicked() {
                    chosen = Some(Action::Original);
                }
            }
            if let Some((labels, pinned)) = folder {
                let target = Some(path);
                let paste = original_files::paste_row(ui, labels, target, &mut items);
                chrome::separator(ui);
                let rows = original_files::folder_rows(ui, target, pinned, &mut items, |_, _| {});
                if let Some(action) = paste.or(rows) {
                    chosen = Some(Action::Folder(action));
                }
            } else {
                for (label, action) in [
                    (
                        Text::CommandCopyFilePath.in_language(language),
                        Action::Copy,
                    ),
                    (
                        Text::CommandRevealFile.in_language(language),
                        Action::Reveal,
                    ),
                ] {
                    let response = ui.button(label);
                    items.push((response.id, response.enabled()));
                    if response.clicked() {
                        chosen = Some(action);
                    }
                }
            }
            if !matches!(
                scope,
                Scope::Folder | Scope::Pin { .. } | Scope::GalleryFolder
            ) {
                chrome::separator(ui);
            }
            match scope {
                Scope::Folder | Scope::Pin { .. } | Scope::GalleryFolder => {}
                Scope::Gallery => {
                    let response = ui.button(Text::RemoveRecentlyOpened.in_language(language));
                    items.push((response.id, response.enabled()));
                    if response.clicked() {
                        chosen = Some(Action::RemoveHistory);
                    }
                }
                Scope::ThumbnailView | Scope::Playlist | Scope::Status => {
                    for (label, kind) in [
                        (
                            Text::CommandRenameFile.in_language(language),
                            file_operations::Kind::Rename,
                        ),
                        (
                            Text::CommandMoveFile.in_language(language),
                            file_operations::Kind::Move,
                        ),
                        (
                            Text::CommandDeleteFile.in_language(language),
                            file_operations::Kind::Delete,
                        ),
                    ] {
                        let response = ui.button(label);
                        items.push((response.id, response.enabled()));
                        if response.clicked() {
                            chosen = Some(Action::File(kind));
                        }
                    }
                }
            }
            if scope.supports_original_file() {
                chrome::separator(ui);
                let row = ui.add_enabled(
                    path.is_absolute(),
                    egui::Button::new(Text::Properties.in_language(language)),
                );
                items.push((row.id, row.enabled()));
                if row.clicked() {
                    chosen = Some(Action::Properties);
                }
            }
            keyboard.finish(ui, items);
            if chosen.is_some() {
                ui.close();
            }
            chosen
        });
    if egui::Popup::is_id_open(ui.ctx(), popup) {
        ui.ctx().data_mut(|data| data.insert_temp(owner_id, owner));
    } else {
        ui.ctx()
            .data_mut(|data| data.remove::<Option<Owner>>(owner_id));
    }
    chosen.map(|(action, _)| Intent {
        owner,
        scope,
        path: path.to_owned(),
        action,
    })
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    fn remove_thumbnail_view_history(&mut self, path: PathBuf) {
        if let Some(history) = &self.recent_files {
            history.remove(path.clone(), towavue_runtime_windows::RecentKind::File);
        }
        self.viewed_media.forget(Some(&path));
        self.gallery_paths.retain(|old| old != &path);
        self.recent_paths.retain(|old| old != &path);
        self.recent_dates.remove(&path);
        self.gallery_missing_files.retain(|old| old != &path);
        self.gallery_listing.invalidate();
        self.request_redraw();
    }

    pub(super) fn thumbnail_view_files(&self, hit: &Path) -> Option<Vec<PathBuf>> {
        let Some(paths) = self.thumbnail_view.selected_files(hit) else {
            return Some(vec![hit.to_owned()]);
        };
        // Reject a stale group as a whole instead of acting on only a subset.
        if paths.iter().all(|path| {
            self.thumbnail_view_target(path).is_some()
                && !(self.current_source_deleted() && self.path.as_ref() == Some(path))
        }) {
            Some(paths.to_vec())
        } else {
            None
        }
    }

    pub(super) fn handle_thumbnail_menu(&mut self, intent: Intent) {
        let Some(owner) = intent.owner else {
            return;
        };
        if self.tabs.active_id() != Some(owner.tab)
            || self.media_generation != owner.instance
            || self.modal_input_blocked()
            || self.palette_open
            || self
                .ui_context
                .as_ref()
                .is_some_and(egui::Popup::is_any_open)
        {
            return;
        }
        let path = intent.path;
        let browsing =
            self.thumbnail_view_open && (self.gallery_view_active() || self.reference_active());
        match intent.scope {
            Scope::Gallery | Scope::GalleryFolder if browsing => {
                let history = self.gallery_view_active();
                if !history
                    || intent.scope != Scope::Gallery
                    || self.thumbnail_view_target(&path).is_none()
                {
                    return;
                }
            }
            Scope::ThumbnailView if self.gallery_view_active() => return,
            Scope::Gallery | Scope::GalleryFolder => {
                if (intent.scope == Scope::GalleryFolder) != self.gallery_folder.path.is_some()
                    || self.tabs.gallery() != Some(owner.tab)
                    || !self.gallery_has_path(&path)
                    || !self.gallery_matches(&path)
                    || self
                        .gallery_filter
                        .is_some_and(|kind| MediaKind::from_path(&path) != Some(kind))
                {
                    return;
                }
            }
            Scope::Status => {
                if self.displayed_image_path() != Some(&path)
                    || self.current_source_deleted()
                    || matches!(
                        intent.action,
                        Action::Open | Action::Window | Action::Tab | Action::RemoveHistory
                    )
                {
                    return;
                }
            }
            Scope::Playlist => {
                if self.media_kind != Some(MediaKind::Audio)
                    || self.thumbnail_view_open
                    || !self.folder_snapshot.as_ref().is_some_and(|snapshot| {
                        snapshot
                            .items
                            .iter()
                            .any(|item| item.kind == MediaKind::Audio && item.path == path)
                    })
                    || matches!(
                        intent.action,
                        Action::Open | Action::Window | Action::Tab | Action::RemoveHistory
                    )
                {
                    return;
                }
            }
            Scope::Pin { tab } => {
                if (if tab {
                    !self.gallery_active() || self.showing_guide()
                } else {
                    !self.thumbnail_view_open
                }) || !self.pinned_folders().contains(&path)
                {
                    return;
                }
                if tab && intent.action == Action::Open {
                    self.select_gallery_folder(Some(path));
                    return;
                }
                if tab && intent.action == Action::Tab {
                    self.request_folder_open(
                        path,
                        FolderIntent::Background(Some(owner.tab), owner.instance),
                    );
                    return;
                }
                if !tab
                    && intent.action == Action::Open
                    && self.gallery_view_active()
                    && self.browsing_folder() == Some(&path)
                {
                    self.switch_thumbnail_source();
                    return;
                }
            }
            Scope::Folder => {
                if !self.thumbnail_view_open
                    || !self
                        .browsing_folder()
                        .is_some_and(|folder| folder.ancestors().any(|ancestor| ancestor == path))
                    || matches!(intent.action, Action::File(_) | Action::RemoveHistory)
                {
                    return;
                }
            }
            Scope::ThumbnailView if self.thumbnail_view_target(&path).is_none() => return,
            Scope::ThumbnailView => {}
        }
        if matches!(
            intent.scope,
            Scope::ThumbnailView | Scope::Playlist | Scope::Status
        ) && self.current_source_deleted()
            && self.path.as_ref() == Some(&path)
            && !matches!(intent.action, Action::Open | Action::Copy)
        {
            return;
        }
        if let Action::Parent(target) = intent.action {
            if intent.scope == Scope::Gallery
                && let Some(parent) = path.parent()
            {
                if browsing && target == menu::OpenTarget::Replace {
                    self.show_browser(false);
                    self.handle_ui_action(UiAction::ThumbnailViewFolder(
                        Some(owner.tab),
                        owner.instance,
                        parent.to_owned(),
                        false,
                    ));
                    return;
                }
                self.handle_recent_action(menu::RecentAction::Open(
                    parent.to_owned(),
                    towavue_runtime_windows::RecentKind::Folder,
                    target,
                ));
            }
            return;
        }
        if matches!(intent.scope, Scope::Folder | Scope::Pin { .. }) {
            match intent.action {
                Action::Open | Action::Tab => self.handle_ui_action(UiAction::ThumbnailViewFolder(
                    Some(owner.tab),
                    owner.instance,
                    path,
                    intent.action == Action::Tab,
                )),
                Action::Window => {
                    self.request_folder_open(
                        path,
                        FolderIntent::Window(Some(owner.tab), owner.instance),
                    );
                }
                Action::Folder(original_files::FolderAction::Explore) => self.reveal_path(path),
                Action::Folder(action) => self.folder_action(path, action),
                _ => {}
            }
            return;
        }
        if self.thumbnail_view_open
            && matches!(
                intent.scope,
                Scope::ThumbnailView | Scope::Gallery | Scope::GalleryFolder
            )
            && !matches!(
                intent.action,
                Action::Open | Action::Reveal | Action::File(file_operations::Kind::Rename)
            )
        {
            let Some(paths) = self.thumbnail_view_files(&path) else {
                return;
            };
            if paths.len() > 1 {
                use towavue_runtime_windows::file_clipboard::Action as Shell;
                match intent.action {
                    Action::Original => self.start_shell(Shell::CopySelection(paths)),
                    Action::Properties => {
                        let notify = self.notify.clone();
                        self.folder_order.show_properties(paths, move || {
                            notify(AppEvent::ShellFiles(
                                original_files::Phase::Other,
                                towavue_runtime_windows::file_clipboard::Outcome::Failed,
                            ));
                        });
                    }
                    Action::Copy => {
                        if let Some(ctx) = &self.ui_context {
                            ctx.copy_text(
                                paths
                                    .iter()
                                    .map(|p| format!("\"{}\"", p.display()))
                                    .collect::<Vec<_>>()
                                    .join("\r\n"),
                            );
                        }
                    }
                    Action::Tab => self.open_selection_tabs(paths, true),
                    Action::Window => self.pending_selection_windows.push(paths),
                    Action::File(kind) if intent.scope == Scope::ThumbnailView => {
                        self.begin_file_selection(kind, paths)
                    }
                    Action::RemoveHistory if intent.scope == Scope::Gallery => {
                        for path in paths {
                            self.remove_thumbnail_view_history(path);
                        }
                    }
                    _ => {}
                }
                return;
            }
        }
        match intent.action {
            Action::Original | Action::Properties
                if intent.scope.supports_original_file() && path.is_absolute() =>
            {
                use towavue_runtime_windows::file_clipboard::Action as Shell;
                self.start_shell(if intent.action == Action::Original {
                    Shell::Copy(path)
                } else {
                    Shell::Properties(path)
                });
            }
            Action::Copy => {
                if let Some(context) = &self.ui_context {
                    context.copy_text(format!("\"{}\"", path.display()));
                }
            }
            Action::Reveal => self.reveal_path(path),
            Action::RemoveHistory if intent.scope == Scope::Gallery => {
                self.remove_thumbnail_view_history(path);
            }
            Action::File(kind)
                if matches!(
                    intent.scope,
                    Scope::ThumbnailView | Scope::Playlist | Scope::Status
                ) =>
            {
                self.begin_file_relocation_at(kind, path)
            }
            Action::Open if intent.scope == Scope::ThumbnailView || browsing => {
                self.handle_ui_action(UiAction::OpenThumbnailViewMedia(path, false))
            }
            Action::Tab => self.handle_ui_action(
                if !browsing && matches!(intent.scope, Scope::Gallery | Scope::GalleryFolder) {
                    UiAction::OpenGalleryBackground(path)
                } else {
                    UiAction::OpenThumbnailViewMedia(path, true)
                },
            ),
            Action::Open | Action::Window => self.handle_recent_action(menu::RecentAction::Open(
                path,
                towavue_runtime_windows::RecentKind::File,
                if intent.action == Action::Window {
                    menu::OpenTarget::Window
                } else {
                    menu::OpenTarget::Replace
                },
            )),
            Action::Parent(_)
            | Action::Folder(_)
            | Action::RemoveHistory
            | Action::File(_)
            | Action::Properties
            | Action::Original => {}
        }
    }
}
