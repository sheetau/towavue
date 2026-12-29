use std::collections::HashSet;
use std::path::PathBuf;

use towavue_core::MediaKind;

use crate::localization::{Language, Text};
use crate::{Application, UiAction, gallery_rail, welcome};

#[derive(Default)]
pub(super) struct FolderSource {
    pub path: Option<PathBuf>,
    paths: Vec<PathBuf>,
    worker: Option<towavue_runtime_windows::FolderOrderProvider>,
    generation: Option<u64>,
    pub watcher: Option<towavue_runtime_windows::FolderWatcher>,
    refresh_on_focus: bool,
}

impl FolderSource {
    pub(super) fn loading_for_pins(&self) -> bool {
        self.generation.is_some()
    }
    pub(super) fn pin_head(&self) -> Option<(&std::path::Path, Vec<&std::path::Path>)> {
        Some((
            self.path.as_deref()?,
            self.paths
                .iter()
                .take(towavue_runtime_windows::PIN_IMAGES)
                .map(PathBuf::as_path)
                .collect(),
        ))
    }
}

type LocalDate = (u16, u16, u16);

pub(super) fn format_day(date: Option<LocalDate>, language: Language) -> String {
    date.map_or_else(
        || Text::DateUnknown.in_language(language).into(),
        |(year, month, day)| {
            towavue_core::localization::formatted::calendar_day(
                language,
                gallery_rail::month_name(month, language),
                year,
                month,
                day,
            )
        },
    )
}

#[derive(Default)]
pub(super) struct Timeline {
    pub dates: Vec<Option<LocalDate>>,
    pub months: Vec<(Option<(u16, u16)>, usize)>,
}

fn month_starts(
    dates: impl Iterator<Item = Option<LocalDate>>,
) -> Vec<(Option<(u16, u16)>, usize)> {
    let mut seen = HashSet::new();
    dates
        .enumerate()
        .filter_map(|(index, date)| {
            let month = date.map(|(year, month, _)| (year, month));
            seen.insert(month).then_some((month, index))
        })
        .collect()
}

impl Timeline {
    pub fn new(dates: Vec<Option<LocalDate>>) -> Self {
        Self {
            months: month_starts(dates.iter().copied()),
            dates,
        }
    }
}

/// Derived UI data only. Invalidate on history delivery/clear; source files are
/// never queried here. Query/type changes rebuild the filtered projection once.
#[derive(Default)]
pub(super) struct Listing {
    revision: u64,
    source_valid: bool,
    view_snapshot: Option<std::sync::Arc<towavue_core::FolderSnapshot>>,
    filter_valid: bool,
    available: Vec<PathBuf>,
    counts: crate::browser_controls::Counts,
    filtered: Vec<PathBuf>,
    warmable: Vec<usize>,
    months: Vec<(Option<(u16, u16)>, usize)>,
    query: String,
    filter: Option<MediaKind>,
    visible_dates: Option<[Option<LocalDate>; 2]>,
    hovered: Option<PathBuf>,
    today: Option<towavue_core::SearchDate>,
}

impl Listing {
    pub fn status_name(&self, history: bool) -> Option<String> {
        self.hovered.as_deref().map(if history {
            crate::display_name_with_parent
        } else {
            crate::display_name
        })
    }

    pub fn status_date(&self, language: Language) -> Option<String> {
        self.visible_dates.map(|[first, last]| {
            let format = |date| format_day(date, language);
            if first == last {
                format(first)
            } else {
                format!("{} - {}", format(first), format(last))
            }
        })
    }

    pub(super) fn contains(
        &self,
        path: &std::path::Path,
        revision: u64,
        query: &str,
        filter: Option<MediaKind>,
    ) -> bool {
        self.source_valid
            && self.filter_valid
            && self.revision == revision
            && self.query == query
            && self.filter == filter
            && self.filtered.iter().any(|item| item == path)
    }

    pub fn invalidate(&mut self) {
        self.source_valid = false;
        self.view_snapshot = None;
        self.visible_dates = None;
        self.hovered = None;
    }
}

pub(super) fn title(folder: Option<&std::path::Path>, language: Language) -> String {
    folder
        .map(crate::folder_navigation::folder_name)
        .unwrap_or_else(|| Text::Gallery.in_language(language).to_owned())
}

impl<Notify: Fn(crate::AppEvent) + Send + Sync + 'static> Application<Notify> {
    pub(super) fn pinned_folders(&self) -> std::sync::Arc<Vec<PathBuf>> {
        self.view_preferences
            .as_ref()
            .map_or_else(|| self.local_pins.clone(), |store| store.pinned_folders())
    }

    pub(super) fn current_folder_pinned(&self) -> bool {
        self.browsing_folder()
            .is_some_and(|folder| self.pinned_folders().iter().any(|pin| pin == folder))
    }

    pub(super) fn set_folder_pin(&mut self, folder: PathBuf, pinned: bool) {
        if let Some(store) = &self.view_preferences {
            store.set_folder_pin(folder, pinned);
        } else {
            let pins = std::sync::Arc::make_mut(&mut self.local_pins);
            if !pinned {
                pins.retain(|pin| *pin != folder);
            } else if !pins.contains(&folder) {
                pins.push(folder);
            }
        }
        self.request_redraw();
    }

    pub(super) fn move_folder_pin(&mut self, folder: PathBuf, target: PathBuf) {
        if let Some(store) = &self.view_preferences {
            store.move_folder_pin(folder, target);
        } else {
            towavue_runtime_windows::move_pinned_folder(
                std::sync::Arc::make_mut(&mut self.local_pins).as_mut_slice(),
                &folder,
                &target,
            );
        }
        self.request_redraw();
    }

    pub(super) fn select_gallery_folder(&mut self, folder: Option<PathBuf>) {
        if let Some(store) = &self.view_preferences {
            store.remember_gallery_folder(folder.clone());
        }
        self.set_gallery_folder(folder);
    }

    pub(super) fn set_gallery_folder(&mut self, folder: Option<PathBuf>) {
        if folder == self.gallery_folder.path {
            return;
        }
        let source = &mut self.gallery_folder;
        source.path.clone_from(&folder);
        source.paths.clear();
        source.watcher = folder
            .as_deref()
            .and_then(|path| towavue_runtime_windows::FolderWatcher::new(path).ok());
        self.gallery_listing.invalidate();
        if folder.is_some() && source.worker.is_none() {
            let notify = std::sync::Arc::clone(&self.notify);
            match towavue_runtime_windows::FolderOrderProvider::with_notify(move || {
                notify(crate::AppEvent::FolderReady)
            }) {
                Ok(worker) => {
                    worker.set_orders(self.media_order, Default::default());
                    source.worker = Some(worker);
                }
                Err(error) => {
                    self.set_status(error.to_string());
                    return;
                }
            }
        }
        source.generation = source.worker.as_ref().and_then(|worker| {
            let generation = worker.request(folder.clone());
            folder.map(|_| generation)
        });
        if source.path.is_none() {
            self.refresh_gallery_source();
        }
        self.refresh_title();
        self.request_redraw();
    }

    pub(super) fn gallery_focus_changed(&mut self, focused: bool) {
        // A first focus event already has the startup request. Recheck only
        // after leaving a visible Gallery, e.g. to delete files in Explorer.
        if !focused {
            self.gallery_folder.refresh_on_focus =
                self.gallery_active() || self.gallery_view_active();
        } else if std::mem::take(&mut self.gallery_folder.refresh_on_focus) {
            self.refresh_gallery_source();
        }
    }

    pub(super) fn refresh_gallery_source(&mut self) {
        if !self.gallery_active() && !self.gallery_view_active() {
            return;
        }
        if self.gallery_active() && self.gallery_folder.path.is_some() {
            self.refresh_gallery_folder();
        } else if let Some(recent) = &self.recent_files {
            recent.refresh_gallery();
        }
    }

    pub(super) fn reorder_gallery_folder(&mut self) {
        let source = &mut self.gallery_folder;
        if let Some(worker) = &source.worker {
            let restarted = worker.set_orders(self.media_order, Default::default());
            if let Some(folder) = &source.path {
                source.generation =
                    Some(restarted.unwrap_or_else(|| worker.request(Some(folder.clone()))));
            }
        }
    }

    pub(super) fn refresh_gallery_folder(&mut self) {
        if let (Some(worker), Some(folder)) =
            (&self.gallery_folder.worker, &self.gallery_folder.path)
        {
            self.gallery_folder.generation = Some(worker.request_refreshed(folder.clone()));
        }
    }

    pub(super) fn finish_gallery_folder(&mut self) {
        if let Some(snapshot) = self
            .gallery_folder
            .worker
            .as_ref()
            .and_then(|worker| worker.take_completed())
            && self.gallery_folder.generation == Some(snapshot.generation)
            && self.gallery_folder.path.as_ref() == Some(&snapshot.folder_path)
        {
            self.gallery_folder.paths = snapshot.items.into_iter().map(|item| item.path).collect();
            self.gallery_folder.generation = None;
            self.gallery_listing.invalidate();
            self.request_redraw();
        }
    }

    pub(super) fn gallery_has_path(&self, path: &std::path::Path) -> bool {
        if self.gallery_folder.path.is_some() {
            self.gallery_folder.paths.iter().any(|item| item == path)
        } else {
            self.gallery_paths.iter().any(|item| item == path)
                && !self.gallery_missing_files.iter().any(|item| item == path)
        }
    }

    pub(super) fn gallery_matches(&self, path: &std::path::Path) -> bool {
        let expression = towavue_core::FileQuery::new(
            &self.gallery_search,
            towavue_runtime_windows::current_local_date(),
        );
        if self.gallery_folder.path.is_some() {
            expression.matches_path(path, true)
        } else {
            expression.matches_gallery(path, self.recent_dates.get(path).copied())
        }
    }
    pub(super) fn gallery_active(&self) -> bool {
        self.media_kind.is_none()
            && self.tabs.gallery().is_some()
            && self.tabs.active_id() == self.tabs.gallery()
    }

    fn gallery_status_id(&self) -> egui::Id {
        egui::Id::new(("gallery-status-search", self.tabs.gallery()))
    }

    pub(super) fn gallery_preparation_policy(
        &self,
        context: &egui::Context,
    ) -> crate::thumbnail_view::PreparationPolicy {
        use crate::thumbnail_view::PreparationPolicy;
        if self.showing_guide()
            || self.image_loading
            || self.image_edit_pending
            || !self.image_sequence.steps.is_empty()
            || !self.image_loader.is_idle()
            || self.active_export.is_some()
            || self.pending_folder.is_some()
            || self.modal_input_blocked()
            || self.palette_open
            || (egui::Popup::is_any_open(context)
                && !egui::Popup::is_id_open(
                    context,
                    crate::browser_controls::gallery_source_popup(self.gallery_status_id()),
                ))
            || context.input(|input| !input.raw.hovered_files.is_empty())
        {
            PreparationPolicy::Paused
        } else if context.input(|input| input.pointer.any_down())
            || self.retained_playback.values().any(|saved| {
                !saved.prepared_only
                    && matches!(
                        saved.state,
                        towavue_core::PlaybackState::Loading | towavue_core::PlaybackState::Playing
                    )
            })
        {
            PreparationPolicy::Visible
        } else {
            PreparationPolicy::All
        }
    }

    pub(super) fn prepare_gallery(&mut self, context: &egui::Context) {
        let listing = &self.gallery_listing;
        if self.gallery_preparation_policy(context) == crate::thumbnail_view::PreparationPolicy::All
            && listing.source_valid
            && listing.filter_valid
            && listing.query == self.gallery_search
            && listing.filter == self.gallery_filter
        {
            self.thumbnail_view.prepare_recent(
                &listing.filtered,
                &listing.warmable,
                listing.revision,
            );
        } else {
            self.thumbnail_view.pause_warming();
        }
    }

    pub(super) fn gallery_view_active(&self) -> bool {
        self.thumbnail_view_open && self.thumbnail_header.gallery
    }

    /// Gallery view always shows recent files, independent of the Gallery tab.
    /// Never install it as the document's Shell navigation or file target.
    pub(super) fn gallery_view_snapshot(&mut self) -> std::sync::Arc<towavue_core::FolderSnapshot> {
        use towavue_core::{FolderMediaItem, FolderSnapshot, FolderSnapshotSource, ShellIdentity};
        let listing = &mut self.gallery_listing;
        listing
            .view_snapshot
            .get_or_insert_with(|| {
                std::sync::Arc::new(FolderSnapshot {
                    folder_identity: ShellIdentity::new(Vec::new()),
                    folder_path: PathBuf::new(),
                    items: {
                        let missing: HashSet<_> = self.gallery_missing_files.iter().collect();
                        self.gallery_paths
                            .iter()
                            .filter(|path| !missing.contains(path))
                            .filter_map(|path| {
                                Some(FolderMediaItem {
                                    kind: MediaKind::from_path(path)?,
                                    path: path.clone(),
                                    identity: ShellIdentity::new(Vec::new()),
                                })
                            })
                            .collect()
                    },
                    sort_columns: Vec::new(),
                    source: FolderSnapshotSource::NaturalNameFallback,
                    generation: listing.revision,
                    captured_at: std::time::SystemTime::now(),
                })
            })
            .clone()
    }

    fn prepare_gallery_listing(&mut self) {
        let listing = &mut self.gallery_listing;
        if !listing.source_valid {
            if self.gallery_folder.path.is_some() {
                listing.counts.folder_source();
                listing.available.clone_from(&self.gallery_folder.paths);
            } else {
                listing.counts.gallery_dates(&self.recent_dates);
                let missing: HashSet<_> = self.gallery_missing_files.iter().collect();
                listing.available = self
                    .gallery_paths
                    .iter()
                    .filter(|path| !missing.contains(path))
                    .cloned()
                    .collect();
            }
            listing.source_valid = true;
            listing.filter_valid = false;
        }
    }

    pub(super) fn showing_guide(&self) -> bool {
        self.gallery_active()
            && (self.gallery_guide
                || (self.gallery_folder.path.is_none()
                    && self.gallery_paths.is_empty()
                    && self.pinned_folders().is_empty()))
    }

    pub(super) fn draw_gallery_status(&mut self, ui: &mut egui::Ui, actions: &mut Vec<UiAction>) {
        self.prepare_gallery_listing();
        let language = crate::localization::language(ui.ctx());
        let notice = self.status_notice();
        let id = self.gallery_status_id();
        if self.showing_guide() {
            if self.gallery_guide && crate::guide::back_button(ui, language) {
                self.gallery_guide = false;
                self.refresh_gallery_source();
                ui.ctx().request_discard("Return to Gallery");
                return;
            }
            if let Some(message) = notice {
                crate::status_bar::item(
                    ui,
                    egui::RichText::new(message).color(crate::chrome::FOREGROUND),
                    false,
                );
            } else if !self.gallery_guide {
                crate::status_bar::item(ui, Text::GalleryDrop.in_language(language), false);
            }
            return;
        }
        let date = self
            .gallery_listing
            .status_date(language)
            .map(|date| {
                self.gallery_listing
                    .status_name(true)
                    .map_or_else(|| date.clone(), |name| format!("{date} · {name}"))
            })
            .or_else(|| self.gallery_listing.status_name(false))
            .unwrap_or_default();
        let pins = self.pinned_folders();
        let counts = &mut self.gallery_listing.counts;
        counts.update(&self.gallery_listing.available, &self.gallery_search);
        let selection = crate::browser_controls::gallery_status(
            ui,
            id,
            &counts.values,
            (&pins, self.gallery_folder.path.as_deref()),
            &mut self.gallery_search,
            &mut self.gallery_filter,
            egui::RichText::new(notice.clone().unwrap_or(date))
                .size(crate::chrome::TEXT_MD)
                .color(if notice.is_some() {
                    crate::chrome::FOREGROUND
                } else {
                    crate::chrome::MUTED
                }),
        );
        use crate::browser_controls::GalleryFolderAction;
        match selection {
            Some(GalleryFolderAction::Select(folder)) if folder != self.gallery_folder.path => {
                self.select_gallery_folder(folder);
                ui.ctx().request_discard("Change Gallery folder");
            }
            Some(GalleryFolderAction::Move(folder, target)) => {
                self.move_folder_pin(folder, target);
                ui.ctx().request_discard("Reorder Gallery pins");
            }
            Some(GalleryFolderAction::Unpin(folder)) => {
                self.set_folder_pin(folder, false);
                ui.ctx().request_discard("Unpin Gallery folder");
            }
            Some(GalleryFolderAction::OpenTab(folder)) => {
                actions.push(UiAction::Recent(crate::menu::RecentAction::Open(
                    folder,
                    towavue_runtime_windows::RecentKind::Folder,
                    crate::menu::OpenTarget::Tab,
                )));
            }
            _ => {}
        }
    }

    pub(super) fn draw_gallery(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        actions: &mut Vec<UiAction>,
    ) {
        let policy = self.gallery_preparation_policy(ui.ctx());
        self.prepare_gallery_listing();
        let history = self.gallery_folder.path.is_none();
        let menu = (enabled && !self.palette_open && self.gallery_active())
            .then(|| self.background_menu())
            .flatten();
        if self.showing_guide() {
            self.thumbnail_view.pause_preparation();
            let background = ui.interact(
                ui.max_rect(),
                ui.id().with("guide-background"),
                egui::Sense::hover(),
            );
            let enabled = enabled && !self.palette_open && !egui::Popup::is_any_open(ui.ctx());
            if let Some(command) = crate::guide::show(ui, self.language(), &self.shortcuts, enabled)
            {
                actions.push(UiAction::Command(command));
            }
            if let Some(menu) = menu {
                menu.show(ui, &background, &[], actions);
            }
            return;
        }
        let mut grid_ui;
        let ui = if self.gallery_active()
            && !self.pinned_folders().is_empty()
            && let Some(column) =
                crate::pin_sidebar::Column::new(ui.available_rect_before_wrap(), true)
        {
            let mut pins = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("gallery-pins")
                    .max_rect(column.bounds),
            );
            self.draw_pins(&mut pins, column, enabled && !self.palette_open, actions);
            grid_ui = ui.new_child(egui::UiBuilder::new().max_rect(column.grid));
            let mut clip = grid_ui.clip_rect();
            clip.min.x = column.bounds.right();
            grid_ui.set_clip_rect(clip);
            &mut grid_ui
        } else {
            ui
        };
        let listing = &mut self.gallery_listing;
        let Listing {
            available,
            counts,
            revision,
            filtered,
            warmable,
            months,
            query: old_query,
            filter: old_filter,
            filter_valid,
            visible_dates,
            hovered,
            today: old_today,
            ..
        } = listing;
        if let Some(action) = ui
            .push_id(
                ("gallery", self.tabs.gallery(), &self.gallery_folder.path),
                |ui| {
                    welcome::show(
                        ui,
                        counts,
                        (&self.gallery_search, &mut self.gallery_filter),
                        available,
                        enabled,
                        menu.as_ref(),
                        |ui, query, filter, exclusions| {
                            let today = towavue_runtime_windows::current_local_date();
                            if !*filter_valid
                                || *old_query != query
                                || *old_filter != filter
                                || *old_today != today
                            {
                                let expression = towavue_core::FileQuery::new(query, today);
                                *filtered = available
                                    .iter()
                                    .filter(|path| {
                                        (if history {
                                            expression.matches_gallery(
                                                path,
                                                self.recent_dates.get(*path).copied(),
                                            )
                                        } else {
                                            expression.matches_path(path, true)
                                        }) && filter.is_none_or(|kind| {
                                            MediaKind::from_path(path) == Some(kind)
                                        })
                                    })
                                    .cloned()
                                    .collect();
                                // Build once per projection, not while advancing a UI-side cursor.
                                // A long BMP-only history must not create a full-history scan on each frame.
                                warmable.clear();
                                warmable.extend(filtered.iter().enumerate().filter_map(
                                    |(index, path)| {
                                        (MediaKind::from_path(path).is_some()
                                            && !path.extension().is_some_and(|extension| {
                                                extension.eq_ignore_ascii_case("bmp")
                                            }))
                                        .then_some(index)
                                    },
                                ));
                                months.clear();
                                if history {
                                    *months = month_starts(
                                        filtered.iter().map(|p| self.recent_dates.get(p).copied()),
                                    );
                                }
                                if !history && !filtered.is_empty() {
                                    // One interactive rail band spans the entire folder.
                                    months.push((None, 0));
                                }
                                *old_query = query.to_owned();
                                *old_filter = filter;
                                *old_today = today;
                                *filter_valid = true;
                                *revision = revision.wrapping_add(1);
                            }
                            if !history && available.is_empty() {
                                let message = if self.gallery_folder.generation.is_some() {
                                    Text::LoadingFolderOrderNotice
                                } else {
                                    Text::NoMatchingFiles
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(crate::localization::text(
                                            ui.ctx(),
                                            message,
                                        ))
                                        .color(crate::chrome::MUTED),
                                    )
                                    .wrap(),
                                );
                            } else if !available.is_empty() && filtered.is_empty() {
                                let expression = towavue_core::FileQuery::new(query, today);
                                ui.label(crate::localization::text(
                                    ui.ctx(),
                                    crate::browser_controls::query_error(&expression, history)
                                        .unwrap_or(Text::NoMatchingFiles),
                                ));
                            }
                            let mut grid = self.thumbnail_view.show_recent_with_policy(
                                ui,
                                filtered,
                                (
                                    *revision,
                                    if history {
                                        crate::thumbnail_menu::Scope::Gallery
                                    } else {
                                        crate::thumbnail_menu::Scope::GalleryFolder
                                    },
                                ),
                                ui.is_enabled(),
                                actions,
                                policy,
                            );
                            *exclusions = std::mem::take(&mut grid.thumbnails);
                            let dates = (history && !grid.visible.is_empty()).then(|| {
                                // Only the first and last visible records are needed. Focus
                                // overscan and cached thumbnails do not affect this range.
                                [grid.visible.start, grid.visible.end - 1]
                                    .map(|index| self.recent_dates.get(&filtered[index]).copied())
                            });
                            if *visible_dates != dates {
                                *visible_dates = dates;
                                // Status precedes media input. Rebuild it before presenting
                                // this scroll position, rather than displaying the old dates.
                                ui.ctx().request_discard("Refresh Gallery visible dates");
                            }
                            if *hovered != grid.hovered {
                                *hovered = grid.hovered.clone();
                                ui.ctx().request_repaint();
                            }
                            months
                                .iter()
                                .map(|&(date, index)| gallery_rail::Month {
                                    date,
                                    offset: if index == 0 {
                                        0.0
                                    } else {
                                        crate::thumbnail_view::GALLERY_GAP + grid.offset(index)
                                    },
                                })
                                .collect()
                        },
                    )
                },
            )
            .inner
        {
            actions.push(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering_preserves_history_and_selected_folder_order_across_order_changes() {
        use crate::audio_export::tests::frame;
        use towavue_core::{ListingOrder, OrderKey, SortDirection};
        let Some(root) = crate::tests::isolated_test_root(
            "gallery::tests::filtering_preserves_history_and_selected_folder_order_across_order_changes",
        ) else {
            return;
        };
        let folder = root.join("pictures");
        std::fs::create_dir(&folder).expect("folder");
        let images = ["pic2.bmp", "pic10.bmp", "other.bmp"].map(|file| folder.join(file));
        for image in &images {
            crate::tab_transfer::tests::bitmap(image);
        }
        let mut app = Application::new(None, |_| {}).expect("app");
        app.media_order = ListingOrder {
            key: OrderKey::Name,
            direction: SortDirection::Ascending,
        };
        app.gallery_paths = images.iter().rev().cloned().collect();
        app.gallery_search = "name:pic".into();
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(crate::chrome::style);
        app.ui_context = Some(context);
        let check = |app: &mut Application<_>, indices: [usize; 2]| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.gallery_folder.generation.is_some() {
                assert!(std::time::Instant::now() < deadline, "folder order");
                app.finish_gallery_folder();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for _ in 0..3 {
                frame(app, egui::vec2(800.0, 500.0), vec![]);
            }
            assert_eq!(
                app.gallery_listing.filtered,
                indices.map(|index| images[index].clone())
            );
        };
        check(&mut app, [1, 0]);
        app.set_gallery_folder(Some(folder));
        check(&mut app, [0, 1]);
        app.media_order.direction = SortDirection::Descending;
        app.reorder_gallery_folder();
        check(&mut app, [1, 0]);
        // Refresh without relying on a directory watcher or resetting the search.
        app.gallery_folder.watcher = None;
        app.gallery_focus_changed(false);
        std::fs::remove_file(&images[2]).expect("remove fixture");
        app.gallery_focus_changed(true);
        let generation = app.gallery_folder.generation.expect("folder refresh");
        app.gallery_focus_changed(true);
        assert_eq!(app.gallery_folder.generation, Some(generation));
        check(&mut app, [1, 0]);
        assert!(!app.gallery_has_path(&images[2]));
        app.set_gallery_folder(None);
        check(&mut app, [1, 0]);
    }

    #[test]
    fn folder_source_lists_unvisited_files_and_restores_history() {
        let Some(root) = crate::tests::isolated_test_root(
            "gallery::tests::folder_source_lists_unvisited_files_and_restores_history",
        ) else {
            return;
        };
        let folder = root.join("Folder");
        std::fs::create_dir(&folder).expect("folder fixture");
        let image = folder.join("unvisited.bmp");
        crate::tab_transfer::tests::bitmap(&image);
        std::fs::write(folder.join("notes.txt"), b"not media").expect("other file");
        let mut app = Application::new(None, |_| {}).expect("app");
        let recent = root.join("recent.jpg");
        app.gallery_paths.push(recent.clone());
        use crate::audio_export::tests::frame;
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(crate::chrome::style);
        app.ui_context = Some(context);
        let window = egui::vec2(800.0, 500.0);
        let click = |app: &mut Application<_>, name: &str, role| {
            frame(app, window, vec![]);
            let output = frame(app, window, vec![]);
            let tree = output.platform_output.accesskit_update.expect("tree");
            let target = tree
                .nodes
                .iter()
                .filter(|(_, node)| node.role() == role && node.label() == Some(name))
                // The status selector is below the identically named sidebar button.
                .max_by_key(|(_, node)| node.bounds().map(|r| r.y0 as i32))
                .expect(name)
                .0;
            frame(
                app,
                window,
                vec![egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Click,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        target_node: target,
                        data: None,
                    },
                )],
            );
        };
        // Open the empty menu first to seed its narrow remembered bounds.
        click(&mut app, "Gallery", egui::accesskit::Role::Button);
        click(&mut app, "Gallery", egui::accesskit::Role::CheckBox);
        app.set_folder_pin(folder.clone(), true);
        let other = root.join("Second");
        app.set_folder_pin(other.clone(), true);
        assert_eq!(app.pinned_folders()[0], folder);
        click(&mut app, "Gallery", egui::accesskit::Role::Button);
        frame(&mut app, window, vec![]);
        let menu = frame(&mut app, window, vec![]);
        assert!(
            menu.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(t) if t.galley.text() == "Folder" && !t.galley.elided)),
            "the actual folder name must fit beside its unpin button"
        );
        let point = |name: &str| {
            let bounds = menu
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("menu")
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.label() == Some(name) && n.role() == egui::accesskit::Role::CheckBox
                })
                .and_then(|(_, n)| n.bounds())
                .expect("pin bounds");
            egui::pos2(
                (bounds.x0 + bounds.x1) as f32 / 2.,
                (bounds.y0 + bounds.y1) as f32 / 2.,
            )
        };
        let start = point("Folder");
        let end = point("Second");
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, window, vec![egui::Event::PointerMoved(start)]);
        frame(&mut app, window, vec![press(start, true)]);
        frame(&mut app, window, vec![egui::Event::PointerMoved(end)]);
        assert_eq!(
            app.pinned_folders().as_slice(),
            &[other.clone(), folder.clone()]
        );
        let held = frame(&mut app, window, vec![]);
        // Only inspect text inside the two checkbox hit boxes. The grid
        // column also paints these same names, even while the menu is open.
        let in_checkbox = |text: &egui::epaint::TextShape| {
            let center = text.pos + text.galley.size() * 0.5;
            held.platform_output
                .accesskit_update
                .as_ref()
                .expect("held menu")
                .nodes
                .iter()
                .any(|(_, node)| {
                    node.role() == egui::accesskit::Role::CheckBox
                        && node.label() == Some(text.galley.text())
                        && node.bounds().is_some_and(|b| {
                            (b.x0..=b.x1).contains(&f64::from(center.x))
                                && (b.y0..=b.y1).contains(&f64::from(center.y))
                        })
                })
        };
        let mut menu_labels = 0;
        for shape in &held.shapes {
            match &shape.shape {
                egui::Shape::Rect(bg) if bg.fill == crate::chrome::HOVER => {
                    assert!(!bg.rect.contains(start) && !bg.rect.contains(end));
                }
                egui::Shape::Text(t)
                    if matches!(t.galley.text(), "Folder" | "Second") && in_checkbox(t) =>
                {
                    menu_labels += 1;
                    let expected = if t.galley.text() == "Folder" {
                        crate::chrome::FOREGROUND
                    } else {
                        crate::chrome::MUTED
                    };
                    assert_eq!(t.galley.job.sections[0].format.color, expected);
                }
                _ => {}
            }
        }
        assert_eq!(menu_labels, 2);
        frame(
            &mut app,
            window,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(app.pinned_folders()[0], folder);
        frame(&mut app, window, vec![egui::Event::PointerMoved(end)]);
        frame(&mut app, window, vec![press(end, false)]);
        assert_eq!(app.pinned_folders()[0], folder);
        assert!(app.gallery_folder.path.is_none());
        app.set_folder_pin(other, false);
        click(&mut app, "Folder", egui::accesskit::Role::CheckBox);
        assert_eq!(app.gallery_folder.path.as_ref(), Some(&folder));
        let pending = frame(&mut app, window, vec![]);
        let has = |output: &egui::FullOutput, message: Text| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == message.in_language(Language::English))
            })
        };
        assert!(has(&pending, Text::LoadingFolderOrderNotice));
        assert!(!has(&pending, Text::NoMatchingFiles));
        // Compare identical empty listings with and without a pending request.
        let generation = app.gallery_folder.generation.take();
        let empty = frame(&mut app, window, vec![]);
        assert!(!has(&empty, Text::LoadingFolderOrderNotice));
        assert!(has(&empty, Text::NoMatchingFiles));
        app.gallery_folder.generation = generation;
        let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while app.gallery_folder.generation.is_some() && std::time::Instant::now() < end {
            app.finish_gallery_folder();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.prepare_gallery_listing();
        assert_eq!(
            app.gallery_listing.available.as_slice(),
            std::slice::from_ref(&image)
        );
        let output = frame(&mut app, window, vec![]);
        let tree = output.platform_output.accesskit_update.expect("tree");
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some("unvisited.bmp"))
        );
        assert!(app.gallery_listing.status_date(Language::English).is_none());
        assert!(app.title().contains("Folder"));
        assert!(!app.gallery_has_path(&recent));
        click(&mut app, "Folder", egui::accesskit::Role::Button);
        click(
            &mut app,
            "Unpin folder: Folder",
            egui::accesskit::Role::Button,
        );
        assert!(app.pinned_folders().is_empty());
        assert_eq!(app.gallery_folder.path.as_ref(), Some(&folder));
        let popup = frame(&mut app, window, vec![])
            .platform_output
            .accesskit_update
            .expect("menu tree");
        assert!(
            !popup
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Unpin folder: Folder"))
        );
        click(&mut app, "Gallery", egui::accesskit::Role::CheckBox);
        assert!(app.gallery_folder.path.is_none());
        app.set_folder_pin(folder.clone(), true);
        app.set_gallery_folder(Some(folder.clone()));
        app.gallery_search = "ext:bmp".into();
        assert!(app.gallery_matches(&image));
        app.set_gallery_folder(None);
        app.finish_gallery_folder();
        app.prepare_gallery_listing();
        assert_eq!(app.gallery_listing.available, [recent]);
        assert!(!app.gallery_has_path(&image));

        // A middle click uses the same foreground tab route as File > Open Recent.
        app.gallery_search.clear();
        click(&mut app, "Gallery", egui::accesskit::Role::Button);
        let opened = frame(&mut app, window, vec![]);
        let context = app.ui_context.as_ref().expect("Gallery UI");
        assert!(
            app.gallery_preparation_policy(context)
                == crate::thumbnail_view::PreparationPolicy::All
        );
        assert!(
            !app.thumbnail_view.recent_requests_paused(),
            "menu keeps visible requests active"
        );
        let nodes = opened
            .platform_output
            .accesskit_update
            .expect("menu tree")
            .nodes;
        let selector = nodes
            .iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Button && n.label() == Some("Gallery")
            })
            .expect("Gallery selector")
            .1
            .bounds()
            .expect("selector bounds");
        let text_width = context.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    "Gallery".into(),
                    egui::FontId::proportional(crate::chrome::TEXT_MD),
                    crate::chrome::MUTED,
                )
                .size()
                .x
        });
        assert!((selector.width() as f32 - (text_width.ceil() + 18.0)).abs() <= 1.0);
        let row = nodes
            .into_iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::CheckBox && n.label() == Some("Folder")
            })
            .expect("folder row")
            .1
            .bounds()
            .expect("folder row bounds");
        let pos = egui::pos2(
            ((row.x0 + row.x1) / 2.0) as f32,
            ((row.y0 + row.y1) / 2.0) as f32,
        );
        frame(&mut app, window, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                &mut app,
                window,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Middle,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        assert!(app.gallery_folder.path.is_none());
        assert!(matches!(
            app.pending_folder,
            Some((_, crate::FolderIntent::Open))
        ));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while app.pending_folder.is_some() && std::time::Instant::now() < end {
            app.finish_folder_load();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(app.path.as_ref(), Some(&image));
        assert!(app.tabs.gallery().is_some() && app.tabs.active_id() != app.tabs.gallery());
        app.dispatch(towavue_core::CommandId::ToggleFolderPin);
        assert!(!app.current_folder_pinned());
        app.dispatch(towavue_core::CommandId::ToggleFolderPin);
        assert_eq!(app.pinned_folders().as_slice(), &[folder]);
    }

    #[test]
    fn date_range_formats_single_days_cross_months_and_unknown_visits() {
        let mut listing = Listing::default();
        assert_eq!(listing.status_date(Language::English), None);
        for (dates, english, japanese) in [
            (
                [Some((2026, 9, 23)); 2],
                "September 23, 2026",
                "2026\u{5e74}9\u{6708}23\u{65e5}",
            ),
            (
                [Some((2026, 9, 23)), Some((2026, 9, 22))],
                "September 23, 2026 - September 22, 2026",
                "2026\u{5e74}9\u{6708}23\u{65e5} - 2026\u{5e74}9\u{6708}22\u{65e5}",
            ),
            (
                [Some((2026, 1, 1)), Some((2025, 12, 31))],
                "January 1, 2026 - December 31, 2025",
                "2026\u{5e74}1\u{6708}1\u{65e5} - 2025\u{5e74}12\u{6708}31\u{65e5}",
            ),
            (
                [Some((2026, 9, 23)), None],
                "September 23, 2026 - Date unknown",
                "2026\u{5e74}9\u{6708}23\u{65e5} - \u{65e5}\u{4ed8}\u{4e0d}\u{660e}",
            ),
            (
                [None; 2],
                "Date unknown",
                "\u{65e5}\u{4ed8}\u{4e0d}\u{660e}",
            ),
        ] {
            listing.visible_dates = Some(dates);
            assert_eq!(
                listing.status_date(Language::English).as_deref(),
                Some(english)
            );
            assert_eq!(
                listing.status_date(Language::Japanese).as_deref(),
                Some(japanese)
            );
        }
        listing.invalidate();
        assert_eq!(listing.status_date(Language::English), None);
    }
}
