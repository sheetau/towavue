use crate::localization::{self, Text};
use crate::scroll_style::ScrollAreaStyle;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::{Align2, Color32, Context, FontId, Rect, TextureHandle, Vec2};
use towavue_core::{FolderSnapshot, MediaKind, ReadingAxis};
use towavue_runtime_windows::{PreviewCache, PreviewLoader, VISIBLE_PREVIEW_LIMIT};

use crate::hover_help::HoverHelp;
use crate::{UiAction, display_name, format_time, media_time};

// A key released later in this frame must not change the click's destination.
pub(super) fn click_modifiers(response: &egui::Response) -> egui::Modifiers {
    response.ctx.input(|input| {
        input
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers,
                } if response.interact_rect.contains(*pos) => Some(*modifiers),
                _ => None,
            })
            .unwrap_or(input.modifiers)
    })
}

#[cfg(test)]
const STEP: f32 = 128.0;

type Preview = Result<(TextureHandle, Option<Duration>), String>;

struct Preparation {
    current: PathBuf,
    snapshot: u64,
    next: usize,
    stopped: bool,
}

struct RecentPreparation {
    revision: u64,
    next: usize,
    stopped: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreparationPolicy {
    Paused,
    Visible,
    All,
}

mod drag;
mod grid;
#[cfg(test)]
mod grid_tests;
mod hover_zoom;
mod indicator;
mod layout;
pub(crate) mod swipe;

pub(crate) const GALLERY_GAP: f32 = 48.0;
pub(super) const GALLERY_CELL_SIZE: f32 = 136.0;
pub(super) const GALLERY_DIAMETER: f32 = layout::DIAMETER;

pub(super) fn thumbnail_outline(card: Rect, texture: Option<Rect>, density: f32) -> Rect {
    let bounds = texture.map_or(card, |target| indicator::texture_bounds(target, density));
    bounds.expand(3.0 / density)
}

pub(super) fn pin_alignment(grid: Rect) -> (f32, f32) {
    let geometry = grid::Grid::new(grid, grid);
    (geometry.left, geometry.padding())
}

pub(crate) fn gallery_side_inset(width: f32) -> f32 {
    let minimum = gallery_minimum_inset(width);
    let available = (width - 2.0 * minimum).max(1.0);
    let columns = grid::columns(available, GALLERY_CELL_SIZE, GALLERY_GAP) as f32;
    let grid = columns * GALLERY_CELL_SIZE.min(available) + (columns - 1.0) * GALLERY_GAP;
    (width - grid) / 2.0
}

pub(crate) fn gallery_minimum_inset(width: f32) -> f32 {
    80.0_f32.min(((width - GALLERY_CELL_SIZE) / 2.0).max(8.0))
}

fn gallery_thumbnail(cell: Rect, size: Vec2, scale: f32) -> Rect {
    Rect::from_center_size(
        cell.center(),
        size * (cell.width().min(GALLERY_DIAMETER) / size.length()) * scale,
    )
}

pub(crate) fn video_thumbnail_uv(image: &towavue_runtime_windows::PreviewImage) -> Rect {
    // Shared video previews contain transparent padding. Exclude it only for
    // thumbnail geometry; opaque black source pixels stay intact.
    let mut bounds = Rect::NOTHING;
    for (index, pixel) in image.rgba.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] != 0 {
            let point = egui::pos2(
                (index as u32 % image.width) as f32,
                (index as u32 / image.width) as f32,
            );
            bounds.extend_with(point);
            bounds.extend_with(point + Vec2::splat(1.0));
        }
    }
    if bounds.is_positive() {
        let size = egui::vec2(image.width as f32, image.height as f32);
        Rect::from_min_max(
            (bounds.min.to_vec2() / size).to_pos2(),
            (bounds.max.to_vec2() / size).to_pos2(),
        )
    } else {
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
    }
}

#[cfg(test)]
pub(crate) mod drag_tests;

#[cfg(test)]
mod duration_tests;

#[derive(Default)]
pub struct View {
    marquee: marquee::Selection,
    grid: bool,
    focus: Option<PathBuf>,
    selection: Option<PathBuf>,
    offset: f32,
    // The focus id can outlive the visible card list across a parked view.
    focused_card: Option<egui::Id>,
    gallery_index: Option<usize>,
    indicator: indicator::Indicator,
}

impl View {
    #[cfg(test)]
    pub(crate) fn set_position(&mut self, selection: PathBuf, offset: f32) {
        self.selection = Some(selection);
        self.offset = offset;
    }

    #[cfg(test)]
    pub(crate) fn offset(&self) -> f32 {
        self.offset
    }

    pub fn relocate(&mut self, source: &Path, target: &Path) {
        if self.selection.as_deref() == Some(source) {
            self.selection = Some(target.to_owned());
        }
        if self.focus.as_deref() == Some(source) {
            self.focus = Some(target.to_owned());
        }
    }
}

pub struct RecentGrid {
    pub thumbnails: Vec<Rect>,
    columns: usize,
    row_height: f32,
    pub visible: Range<usize>,
    pub hovered: Option<PathBuf>,
}

impl RecentGrid {
    pub fn offset(&self, index: usize) -> f32 {
        (index / self.columns) as f32 * self.row_height
    }
}

mod marquee;

pub struct ThumbnailView {
    marquee: marquee::Selection,
    pub(crate) background: Option<crate::original_files::Background>,
    #[cfg(test)]
    grid_mode: bool,
    pub(crate) reference: bool,
    pub(super) pin_column: Option<crate::pin_sidebar::Column>,
    pub(crate) browse_scope: crate::thumbnail_menu::Scope,
    restored_grid: Option<bool>,
    pub(crate) menu_owner: Option<crate::thumbnail_menu::Owner>,
    loader: PreviewLoader,
    generation: u64,
    visible: Vec<PathBuf>,
    combined: Option<Vec<(PathBuf, MediaKind)>>,
    foreground: usize,
    previews: HashMap<PathBuf, Preview>,
    gallery_video_uvs: HashMap<PathBuf, Rect>,
    preview_order: Vec<PathBuf>,
    retention_budget: usize,
    retention_sampled: Option<std::time::Instant>,
    gallery_viewport: Vec<PathBuf>,
    refreshing: Vec<PathBuf>,
    preparation: Option<Preparation>,
    recent_preparation: Option<RecentPreparation>,
    warming_recent: bool,
    warming: Option<PathBuf>,
    focus: Option<PathBuf>,
    held_deleted: Option<PathBuf>,
    held_snapshot: Option<(
        std::sync::Arc<FolderSnapshot>,
        std::sync::Arc<FolderSnapshot>,
    )>,
    preserve_refresh_view: bool,
    pub timeline: Option<std::sync::Arc<crate::gallery::Timeline>>,
    gallery_index: Option<usize>,
    focus_requested: bool,
    animate_focus: bool,
    focused_card: Option<egui::Id>,
    recent_focus: Option<PathBuf>,
    selection: Option<PathBuf>,
    indicator: indicator::Indicator,
    selection_only: bool,
    page_target: Option<f32>,
    page_frame: Option<u64>,
    pointer_position: Option<egui::Pos2>,
    window_focused: bool,
    card_paths: Vec<(egui::Id, PathBuf, usize)>,
    tab_navigation: Option<(u64, usize, bool)>,
    scroll_offset: f32,
    scroll_target: Option<usize>,
    scroll_time: Option<f64>,
    wheel_reset_frame: Option<u64>,
    layout: layout::Layout,
    drag: drag::State,
    recent_drag: drag::State,
    swipe: swipe::State,
}

impl ThumbnailView {
    pub fn selected_path(&self) -> Option<&Path> {
        self.selection.as_deref()
    }

    pub fn filter_changed(&mut self) {
        self.clear_selection();
        self.cancel_drag();
        self.layout = Default::default();
        self.scroll_offset = 0.0;
        self.scroll_target = None;
        self.page_target = None;
        self.tab_navigation = None;
        self.card_paths.clear();
        self.selection = None;
        self.gallery_index = None;
        self.indicator = Default::default();
    }

    pub(super) fn visible_loading(&self) -> bool {
        self.warming.is_none() && !self.is_idle()
    }

    pub fn is_idle(&self) -> bool {
        self.loader.is_idle()
    }

    pub fn new(cache: PreviewCache, notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        Ok(Self {
            background: None,
            marquee: Default::default(),
            reference: false,
            pin_column: None,
            browse_scope: crate::thumbnail_menu::Scope::ThumbnailView,
            menu_owner: None,
            loader: PreviewLoader::new(cache, notify)?,
            generation: 0,
            visible: Vec::new(),
            combined: None,
            foreground: 0,
            previews: HashMap::new(),
            gallery_video_uvs: HashMap::new(),
            preview_order: Vec::new(),
            retention_budget: 16 * 1024 * 1024,
            retention_sampled: None,
            gallery_viewport: Vec::new(),
            refreshing: Vec::new(),
            preparation: None,
            recent_preparation: None,
            warming_recent: false,
            warming: None,
            focus: None,
            held_deleted: None,
            held_snapshot: None,
            preserve_refresh_view: false,
            timeline: None,
            gallery_index: None,
            focus_requested: false,
            animate_focus: false,
            focused_card: None,
            recent_focus: None,
            selection: None,
            indicator: Default::default(),
            selection_only: false,
            page_target: None,
            page_frame: None,
            pointer_position: None,
            window_focused: true,
            card_paths: Vec::new(),
            tab_navigation: None,
            scroll_offset: 0.0,
            scroll_target: None,
            scroll_time: None,
            wheel_reset_frame: None,
            layout: layout::Layout::default(),
            #[cfg(test)]
            grid_mode: true,
            restored_grid: None,
            drag: drag::State::default(),
            recent_drag: drag::State::default(),
            swipe: swipe::State::default(),
        })
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.suspend_view();
        self.clear_previews();
    }

    /// Retire view/input ownership and pending work without discarding bounded
    /// ready pixels. Revalidate them asynchronously when another view uses them.
    pub fn suspend_view(&mut self) {
        self.clear_selection();
        self.restored_grid = None;
        self.gallery_index = None;
        self.held_deleted = None;
        self.held_snapshot = None;
        self.preserve_refresh_view = false;
        self.focus_requested = false;
        self.focus = None;
        self.scroll_offset = 0.0;
        self.preparation = None;
        self.pause_preparation();
        self.refreshing = self.previews.keys().cloned().collect();
    }

    // A path may appear in both sources. Its egui id must not override
    // the saved selection when switching between folder and recent files.
    pub fn surrender_card_focus(&self, context: Option<&Context>) {
        if let Some(context) = context {
            context.memory_mut(|memory| {
                if let Some(id) = memory.focused()
                    && (self.focused_card == Some(id)
                        || self.card_paths.iter().any(|(card, _, _)| *card == id))
                {
                    memory.surrender_focus(id);
                }
            });
        }
    }

    /// Native mutations keep the viewport, even if the operated card changes
    /// index or the current file moves to another folder. Explicit navigation
    /// takes ownership again on the next input gesture.
    pub fn preserve_after_file_operation(
        &mut self,
        context: Option<&Context>,
        source: &Path,
        target: Option<&Path>,
    ) {
        self.cancel_drag();
        self.selection_only = true;
        if self.selection.as_deref() == Some(source) {
            self.selection = target.map(Path::to_owned);
        }
        if self.focus.as_deref() == Some(source)
            && let Some(target) = target
        {
            self.focus = Some(target.to_owned());
        }
        self.surrender_card_focus(context);
        self.focus_requested = false;
        self.focused_card = None;
        self.card_paths.clear();
        self.tab_navigation = None;
        self.preserve_refresh_view = true;
    }

    pub fn take_preserved_refresh(&mut self) -> bool {
        std::mem::take(&mut self.preserve_refresh_view)
    }

    pub fn set_held_deleted(&mut self, path: Option<&Path>) {
        if self.held_deleted.as_deref() != path {
            self.held_deleted = path.map(Path::to_owned);
            self.held_snapshot = None;
        }
    }

    pub fn deleted_snapshot(
        &mut self,
        deleted: &crate::source_backing::DeletedSource,
        current: Option<&FolderSnapshot>,
    ) -> std::sync::Arc<FolderSnapshot> {
        self.set_held_deleted(Some(&deleted.path));
        let current = current
            .filter(|snapshot| snapshot.folder_path == deleted.before.folder_path)
            .unwrap_or(&deleted.before);
        // Folder worker generations identify immutable snapshots. Reuse the
        // merged list across paints instead of cloning every folder path each frame.
        if let Some((before, snapshot)) = &self.held_snapshot
            && std::sync::Arc::ptr_eq(before, &deleted.before)
            && snapshot.generation == current.generation
            && snapshot.folder_path == current.folder_path
        {
            return std::sync::Arc::clone(snapshot);
        }
        let snapshot = std::sync::Arc::new(deleted.navigation_snapshot(current));
        self.held_snapshot = Some((
            std::sync::Arc::clone(&deleted.before),
            std::sync::Arc::clone(&snapshot),
        ));
        snapshot
    }

    pub fn cancel_drag(&mut self) {
        self.page_target = None;
        self.scroll_target = None;
        self.scroll_time = None;
        self.drag.clear();
        self.recent_drag.clear();
        self.swipe.clear();
    }

    pub(crate) fn cancel_native_drag(&mut self, context: &Context) -> bool {
        self.page_target = None;
        self.scroll_target = None;
        self.scroll_time = None;
        self.swipe.clear();
        self.drag.cancel(context) | self.recent_drag.cancel(context)
    }

    pub fn clear_previews(&mut self) {
        self.preparation = None;
        self.recent_preparation = None;
        self.warming = None;
        self.cancel_drag();
        self.focused_card = None;
        self.card_paths.clear();
        self.tab_navigation = None;
        if !self.visible.is_empty() {
            self.generation = self.loader.request(Vec::new());
            self.visible.clear();
        }
        self.previews.clear();
        self.gallery_video_uvs.clear();
        self.preview_order.clear();
        self.gallery_viewport.clear();
        self.refreshing.clear();
    }

    pub fn pause_preparation(&mut self) {
        self.warming = None;
        self.cancel_drag();
        self.focus_requested = false;
        self.focused_card = None;
        self.card_paths.clear();
        self.tab_navigation = None;
        if !self.visible.is_empty() {
            self.generation = self.loader.request(Vec::new());
            // Reopening rebuilds the wanted set, retaining ready textures and
            // restarting missing/revalidation jobs without accepting old results.
            self.visible.clear();
        }
    }

    pub fn quiesce_previews(&mut self) {
        self.pause_preparation();
        self.preparation = None;
        self.recent_preparation = None;
        // Keep the visible pixels while a file mutates, but revalidate every
        // retained entry on reuse, including Gallery without a folder snapshot.
        self.refreshing = self.previews.keys().cloned().collect();
    }

    pub fn refresh_previews(&mut self, snapshot: &FolderSnapshot, open: bool) {
        self.preparation = None;
        self.recent_preparation = None;
        self.warming = None;
        // Absence from a completed listing retires that folder's removed cards.
        // Other folders' cached pixels still belong to the shared working set.
        let mut removed: std::collections::HashSet<_> = self
            .previews
            .keys()
            .filter(|path| {
                !snapshot.is_image_selection()
                    && path.parent() == Some(snapshot.folder_path.as_path())
                    && self.held_deleted.as_ref() != Some(*path)
            })
            .cloned()
            .collect();
        for item in &snapshot.items {
            if removed.is_empty() {
                break;
            }
            removed.remove(&item.path);
        }
        self.previews.retain(|path, _| !removed.contains(path));
        self.gallery_video_uvs
            .retain(|path, _| !removed.contains(path));
        if !open {
            self.pause_preparation();
            // Keep ready pixels until use permits revalidation, including textures
            // retained while the folder refresh was still pending.
            self.refreshing = self.previews.keys().cloned().collect();
            return;
        }
        // Revalidate on the worker without replacing displayed textures with placeholders.
        // Cancel old completions as they may predate a source-file change.
        self.loader.request(Vec::new());
        // Retained offscreen textures must not bypass source validation on reuse.
        self.refreshing = self.previews.keys().cloned().collect();
        self.generation = self.loader.request(
            self.visible
                .iter()
                .filter(|path| self.held_deleted.as_ref() != Some(*path))
                .filter_map(|path| {
                    snapshot
                        .items
                        .iter()
                        .find(|item| &item.path == path)
                        .map(|item| (path.clone(), item.kind))
                })
                .collect(),
        );
    }

    pub fn take_view(&mut self) -> View {
        let offset = self.scroll_target.map_or(self.scroll_offset, |target| {
            self.layout.center_offset(target)
        });
        let view = View {
            marquee: self.marquee.park(),
            // Another switch can park this view before its first layout pass.
            // The saved offset still belongs to the original layout then.
            grid: self.restored_grid.unwrap_or(self.layout.grid.is_some()),
            focus: self.focus.take(),
            selection: self.selection.take(),
            focused_card: self.focused_card.take(),
            gallery_index: self.gallery_index.take(),
            offset,
            indicator: std::mem::take(&mut self.indicator),
        };
        self.suspend_view();
        view
    }

    pub fn restore_view(&mut self, view: View) {
        self.suspend_view();
        self.focus = view.focus;
        self.selection = view.selection;
        self.gallery_index = view.gallery_index;
        self.focused_card = view.focused_card;
        self.marquee = view.marquee;
        self.indicator = view.indicator;
        self.indicator.resume();
        self.card_paths.clear();
        self.scroll_offset = view.offset;
        self.restored_grid = Some(view.grid);
    }

    pub fn focus_current(&mut self) {
        self.request_current_focus(false);
    }

    pub fn reveal_current(&mut self) {
        self.request_current_focus(true);
    }

    fn request_current_focus(&mut self, animate: bool) {
        self.selection = None;
        self.selection_only = false;
        if !animate {
            self.indicator = Default::default();
        }
        self.page_target = None;
        self.restored_grid = None;
        self.scroll_target = None;
        if !animate {
            self.scroll_time = None;
        }
        self.tab_navigation = None;
        self.preserve_refresh_view = false;
        self.focus_requested = true;
        self.animate_focus = animate;
    }

    pub fn prepare_neighbors(&mut self, snapshot: Option<&FolderSnapshot>, current: Option<&Path>) {
        if self.warming_recent {
            self.pause_warming();
        }
        let Some((snapshot, selected)) = snapshot.and_then(|snapshot| {
            snapshot
                .items
                .iter()
                .position(|item| Some(item.path.as_path()) == current)
                .map(|selected| (snapshot, selected))
        }) else {
            self.suspend_view();
            return;
        };
        self.cancel_drag();
        self.focus_requested = false;
        self.focus = None;
        self.scroll_offset = 0.0;
        let count = snapshot.items.len();
        // Closed-strip prefetch must not evict the last visible Gallery just
        // because its neighboring folder can fill every available texture slot.
        // The current media still gets the first request and at least one slot.
        let reserved = self
            .gallery_viewport
            .iter()
            .filter(|path| {
                **path != snapshot.items[selected].path
                    && self.previews.get(*path).is_some_and(Result::is_ok)
            })
            .count();
        let wanted_limit = VISIBLE_PREVIEW_LIMIT.saturating_sub(reserved).max(1);
        let wanted = (0..count.min(wanted_limit))
            .map(|rank| {
                let item = &snapshot.items[neighbor_index(selected, count, rank)];
                (item.path.clone(), item.kind)
            })
            .collect();
        self.set_visible_prioritized(wanted, 0);
        if self.preparation.as_ref().is_none_or(|preparation| {
            preparation.current != snapshot.items[selected].path
                || preparation.snapshot != snapshot.generation
        }) {
            if self.warming.take().is_some() {
                self.generation = self.loader.request(Vec::new());
            }
            self.preparation = Some(Preparation {
                current: snapshot.items[selected].path.clone(),
                snapshot: snapshot.generation,
                next: 0,
                stopped: false,
            });
        }
        if self.warming.is_some()
            || self
                .visible
                .iter()
                .any(|path| !self.previews.contains_key(path) || self.refreshing.contains(path))
        {
            return;
        }
        let preparation = self.preparation.as_mut().expect("preparation origin");
        while !preparation.stopped && preparation.next < count {
            let item = &snapshot.items[neighbor_index(selected, count, preparation.next)];
            // Plain BMP previews are memory-only. Scanning beyond the retained
            // working set would just evict useful pixels without warming disk.
            if self.visible.contains(&item.path)
                || item
                    .path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("bmp"))
            {
                preparation.next += 1;
                continue;
            }
            self.warming = Some(item.path.clone());
            self.warming_recent = false;
            self.generation = self.loader.request_warming(item.path.clone(), item.kind);
            break;
        }
    }

    pub fn pause_warming(&mut self) {
        if self.warming.take().is_some() {
            self.generation = self.loader.request(Vec::new());
        }
    }

    pub fn recent_requests_paused(&self) -> bool {
        self.visible.is_empty() && !self.gallery_viewport.is_empty()
    }

    pub fn prepare_recent(&mut self, paths: &[PathBuf], warmable: &[usize], revision: u64) {
        if !self.warming_recent {
            self.pause_warming();
        }
        if self
            .recent_preparation
            .as_ref()
            .is_none_or(|state| state.revision != revision)
        {
            self.pause_warming();
            self.recent_preparation = Some(RecentPreparation {
                revision,
                next: 0,
                stopped: false,
            });
        }
        if self.warming.is_some()
            || self.visible.is_empty()
            || self
                .visible
                .iter()
                .any(|path| !self.previews.contains_key(path) || self.refreshing.contains(path))
        {
            return;
        }
        let state = self
            .recent_preparation
            .as_mut()
            .expect("recent preparation");
        while !state.stopped && state.next < warmable.len() {
            let path = &paths[warmable[state.next]];
            let Some(kind) = MediaKind::from_path(path) else {
                state.next += 1;
                continue;
            };
            if self.visible.contains(path) {
                state.next += 1;
                continue;
            }
            self.warming = Some(path.clone());
            self.warming_recent = true;
            self.generation = self.loader.request_warming(path.clone(), kind);
            break;
        }
    }

    pub fn finish(&mut self, context: &Context) -> bool {
        if let Some(warmed) = self.loader.take_warmed()
            && warmed.generation == self.generation
            && self.warming.as_ref() == Some(&warmed.path)
        {
            self.warming = None;
            let progress = if self.warming_recent {
                self.recent_preparation
                    .as_mut()
                    .map(|state| (&mut state.next, &mut state.stopped))
            } else {
                self.preparation
                    .as_mut()
                    .map(|state| (&mut state.next, &mut state.stopped))
            };
            if let Some((next, stopped)) = progress {
                if matches!(warmed.result, Ok(false)) {
                    *stopped = true;
                } else {
                    *next += 1; // Bad individual sources must not stall the remaining history.
                }
            }
        }
        let mut changed = false;
        for preview in self.loader.take_completed() {
            if preview.generation != self.generation
                || self.held_deleted.as_ref() == Some(&preview.path)
            {
                continue;
            }
            if !self.visible.contains(&preview.path) {
                continue;
            }
            self.refreshing.retain(|path| path != &preview.path);
            self.gallery_video_uvs.remove(&preview.path);
            let result = preview.result.map(|media| {
                let image = media.image;
                if MediaKind::from_path(&preview.path) == Some(MediaKind::Video) {
                    self.gallery_video_uvs
                        .insert(preview.path.clone(), video_thumbnail_uv(&image));
                }
                let texture = crate::image_color::load_thumbnail(
                    context,
                    format!("thumbnail_view:{}", preview.path.display()),
                    crate::image_color::preview_color_image(&image),
                    MediaKind::from_path(&preview.path),
                );
                (texture, media.duration)
            });
            self.previews.insert(preview.path, result);
            changed = true;
        }
        if changed {
            self.trim_retained_previews();
            // A large viewport can span several worker batches. Refill only
            // after the previous batch drains, preserving in-flight decodes.
            if self.visible.len() > VISIBLE_PREVIEW_LIMIT && self.loader.is_idle() {
                let missing: Vec<_> = self
                    .visible
                    .iter()
                    .filter(|path| self.held_deleted.as_ref() != Some(*path))
                    .filter(|path| {
                        !self.previews.contains_key(*path) || self.refreshing.contains(*path)
                    })
                    .filter_map(|path| Some((path.clone(), MediaKind::from_path(path)?)))
                    .take(VISIBLE_PREVIEW_LIMIT)
                    .collect();
                if !missing.is_empty() {
                    self.generation = self.loader.request(missing);
                }
            }
        }
        changed
    }

    pub(super) fn image_tab_preview(
        &mut self,
        paths: &[PathBuf],
        settings: towavue_core::ReadingSettings,
    ) -> crate::tab_preview::RetainedPreview {
        self.set_visible(
            paths
                .iter()
                .map(|path| (path.clone(), MediaKind::Image))
                .collect(),
        );
        crate::tab_preview::RetainedPreview::Reading {
            pages: paths
                .iter()
                .map(|path| match self.previews.get(path) {
                    Some(Ok((texture, _))) => (Some(texture.clone()), texture.size_vec2()),
                    _ => (None, Vec2::splat(1.0)),
                })
                .collect(),
            settings,
        }
    }

    pub fn show_seek_preview(
        &mut self,
        response: &egui::Response,
        ratio: f32,
        paths: &[PathBuf],
        caption: &str,
        axis: ReadingAxis,
        held: Option<(&Path, &TextureHandle)>,
    ) {
        self.set_visible(
            paths
                .iter()
                .filter(|path| held.is_none_or(|(current, _)| current != *path))
                .map(|path| (path.clone(), MediaKind::Image))
                .collect(),
        );
        let texture = |path: &Path| {
            held.filter(|(current, _)| *current == path)
                .map(|(_, texture)| texture)
                .or_else(|| {
                    self.previews
                        .get(path)
                        .and_then(|preview| preview.as_ref().ok())
                        .map(|(texture, _)| texture)
                })
        };
        crate::seekbar::preview_tooltip(response, ratio).show(|ui| {
            let height =
                (response.rect.top() - response.ctx.viewport_rect().top() - 40.0).clamp(1.0, 108.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(160.0, height), egui::Sense::hover());
            let sizes: Vec<_> = paths
                .iter()
                .map(|path| texture(path).map_or(Vec2::splat(1.0), TextureHandle::size_vec2))
                .collect();
            let cells = crate::reading_page_rects(rect, &sizes, axis, false);
            for (path, cell) in paths.iter().zip(cells) {
                if let Some(texture) = texture(path) {
                    crate::media_preview::image(
                        ui,
                        texture.id(),
                        cell,
                        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        rect,
                    );
                } else if self.previews.get(path).is_some_and(Result::is_err) {
                    ui.painter().with_clip_rect(cell).text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        localization::text(ui.ctx(), Text::NoPreview),
                        FontId::proportional(crate::chrome::TEXT_SM),
                        crate::chrome::MUTED,
                    );
                }
            }
            crate::media_preview::thumbnail_divider(ui);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                crate::media_preview::caption(ui, |ui| {
                    ui.add(
                        egui::Label::new(caption)
                            .truncate()
                            .show_tooltip_when_elided(false),
                    );
                });
            });
        });
    }

    #[cfg(test)]
    pub fn show_legacy_horizontal(
        &mut self,
        context: &Context,
        media_rect: Rect,
        snapshot: Option<&FolderSnapshot>,
        current: Option<&Path>,
        enabled: bool,
        actions: &mut Vec<UiAction>,
    ) {
        self.show_layout_with_header(
            context, media_rect, snapshot, current, enabled, actions, 0.0, media_rect, false,
        );
    }

    #[expect(clippy::too_many_arguments)]
    pub fn show_with_header(
        &mut self,
        context: &Context,
        media_rect: Rect,
        snapshot: Option<&FolderSnapshot>,
        current: Option<&Path>,
        enabled: bool,
        actions: &mut Vec<UiAction>,
        header_height: f32,
        backdrop: Rect,
    ) {
        self.show_layout_with_header(
            context,
            media_rect,
            snapshot,
            current,
            enabled,
            actions,
            header_height,
            backdrop,
            #[cfg(test)]
            self.grid_mode,
            #[cfg(not(test))]
            true,
        );
    }

    #[expect(clippy::too_many_arguments)]
    fn show_layout_with_header(
        &mut self,
        context: &Context,
        media_rect: Rect,
        snapshot: Option<&FolderSnapshot>,
        current: Option<&Path>,
        enabled: bool,
        actions: &mut Vec<UiAction>,
        header_height: f32,
        backdrop: Rect,
        grid: bool,
    ) {
        let language = localization::language(context);
        let mut screen = media_rect.intersect(context.content_rect());
        let mut grid_screen = screen;
        if grid && let Some(column) = self.pin_column {
            grid_screen = column.grid;
            screen.min.x = column.bounds.right();
        }
        let padding = screen.shrink(8.0_f32.min(screen.size().min_elem().max(0.0) * 0.25));
        let inset = if grid {
            Rect::from_min_max(
                egui::pos2(padding.left(), screen.top()),
                egui::pos2(padding.right(), screen.bottom()),
            )
        } else {
            padding
        };
        let geometry = grid.then(|| grid::Grid::new(grid_screen, inset));
        let reflow_anchor = self
            .layout
            .grid
            .zip(geometry)
            .filter(|(old, new)| old != new)
            .map(|(old, _)| {
                if self.scroll_offset <= 0.0 {
                    return 0;
                }
                let nearest = self.layout.nearest(self.scroll_offset);
                self.selection
                    .as_deref()
                    .and_then(|path| self.layout.index(path))
                    .filter(|index| index / old.columns == nearest / old.columns)
                    .unwrap_or(nearest)
            });
        let reflow_anchor = if self.layout.grid.is_some() != grid {
            self.selection
                .as_deref()
                .and_then(|path| self.layout.index(path))
        } else {
            reflow_anchor
        };
        self.layout.grid = geometry;
        let columns = self.layout.grid.map_or(1, |grid| grid.columns);
        self.drag.begin(context, snapshot, current, screen, enabled);
        self.marquee
            .bind(self.menu_owner, self.browse_scope, snapshot);
        let pointer = context.input(|input| input.pointer.hover_pos());
        let pointer_moved = self.window_focused
            && pointer != self.pointer_position
            && context.input(|input| {
                input.focused
                    && !input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::WindowFocused(_)))
                    && !input.pointer.any_down()
                    && input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::PointerMoved(_)))
            });
        self.pointer_position = pointer;
        self.window_focused = context.input(|input| input.focused);
        // History reorders independently of the displayed file. Preserve the slot
        // across refreshes and parked views until the user explicitly reveals it.
        let gallery = self.browse_scope == crate::thumbnail_menu::Scope::Gallery;
        let recenter = !gallery && current != self.focus.as_deref();
        self.focus = current.map(Path::to_owned);
        if let Some(snapshot) = snapshot {
            self.layout
                .prepare(snapshot, &self.previews, &self.gallery_video_uvs);
        }
        let selected = current.and_then(|path| self.layout.index(path));
        let retained = self
            .selection
            .as_deref()
            .and_then(|path| self.layout.index(path));
        let selection = if recenter || self.focus_requested {
            selected
        } else if gallery {
            self.gallery_index
                .and_then(|index| Some(index.min(snapshot?.items.len().checked_sub(1)?)))
                .or(retained)
        } else {
            retained.or(selected)
        }
        .or_else(|| {
            snapshot
                .filter(|folder| !folder.items.is_empty())
                .map(|_| 0)
        });
        if gallery && selection != retained {
            self.surrender_card_focus(Some(context));
            self.focused_card = None;
        }
        self.gallery_index = selection.filter(|_| gallery);
        self.selection =
            selection.and_then(|index| snapshot.map(|folder| folder.items[index].path.clone()));
        if self.restored_grid.is_some_and(|saved| saved != grid) {
            self.scroll_offset = self.layout.center_offset(selection.unwrap_or(0));
            self.indicator = Default::default();
        }
        if recenter {
            self.indicator = Default::default();
        }
        let frame = context.cumulative_frame_nr();
        let editing = context.text_edit_focused();
        let can_focus = enabled
            && !editing
            && !egui::Popup::is_any_open(context)
            && context.input(|input| input.focused);
        let relocated_focus = if can_focus && !recenter && !self.focus_requested {
            context
                .memory(|memory| memory.focused())
                .and_then(|focused| {
                    let (_, path, index) =
                        self.card_paths.iter().find(|(id, _, _)| *id == focused)?;
                    let snapshot = snapshot?;
                    // A stable index needs no folder scan and must not undo manual scrolling.
                    if snapshot
                        .items
                        .get(*index)
                        .is_some_and(|item| &item.path == path)
                    {
                        return None;
                    }
                    snapshot
                        .items
                        .iter()
                        .position(|item| &item.path == path)
                        .or(selected)
                })
        } else {
            None
        };
        let tab_traversal = self
            .tab_navigation
            .filter(|(saved, _, _)| *saved == frame)
            .map_or_else(
                || context.input(|input| input.key_pressed(egui::Key::Tab)),
                |(_, _, snap)| snap,
            );
        let tab_target = if can_focus && !context.text_edit_focused() {
            if let Some((_, target, _)) =
                self.tab_navigation.filter(|(saved, _, _)| *saved == frame)
            {
                Some(target)
            } else if let Some(count) =
                snapshot
                    .map(|snapshot| snapshot.items.len())
                    .filter(|count| {
                        *count > 0
                            && context.input(|input| {
                                [
                                    egui::Key::Tab,
                                    egui::Key::ArrowLeft,
                                    egui::Key::ArrowRight,
                                    egui::Key::ArrowUp,
                                    egui::Key::ArrowDown,
                                    egui::Key::A,
                                    egui::Key::D,
                                    egui::Key::W,
                                    egui::Key::S,
                                ]
                                .iter()
                                .any(|key| input.key_pressed(*key))
                            })
                    })
            {
                let mut target = if recenter || self.focus_requested {
                    selected
                } else {
                    // Directional focus resolves after layout; read the actual focus
                    // against the last bounded card set, then resolve its path in the
                    // latest folder order. Stored indices become stale after refresh.
                    relocated_focus
                        .or(self.scroll_target)
                        .or_else(|| {
                            context
                                .memory(|memory| memory.focused())
                                .and_then(|focused| {
                                    let (_, path, _) =
                                        self.card_paths.iter().find(|(id, _, _)| *id == focused)?;
                                    snapshot?.items.iter().position(|item| item.path == *path)
                                })
                        })
                        .or(selection)
                }
                .unwrap_or(0)
                .min(count - 1);
                let mut changed = false;
                context.input_mut(|input| {
                    input.events.retain(|event| {
                        if let egui::Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            ..
                        } = event
                            && (matches!(
                                key,
                                egui::Key::Tab
                                    | egui::Key::ArrowLeft
                                    | egui::Key::ArrowRight
                                    | egui::Key::ArrowUp
                                    | egui::Key::ArrowDown
                                    | egui::Key::A
                                    | egui::Key::D
                                    | egui::Key::W
                                    | egui::Key::S
                            ))
                            && (grid
                                || !matches!(
                                    key,
                                    egui::Key::ArrowUp
                                        | egui::Key::ArrowDown
                                        | egui::Key::W
                                        | egui::Key::S
                                ))
                            && (*modifiers == egui::Modifiers::NONE
                                || (*key == egui::Key::Tab && *modifiers == egui::Modifiers::SHIFT))
                        {
                            target = match key {
                                egui::Key::Tab if modifiers.shift => (target + count - 1) % count,
                                egui::Key::Tab => (target + 1) % count,
                                egui::Key::A | egui::Key::ArrowLeft => target.saturating_sub(1),
                                egui::Key::W | egui::Key::ArrowUp if grid => {
                                    target.saturating_sub(columns)
                                }
                                egui::Key::S | egui::Key::ArrowDown if grid => {
                                    (target + columns).min(count - 1)
                                }
                                _ => (target + 1).min(count - 1),
                            };
                            changed = true;
                            false
                        } else {
                            true
                        }
                    })
                });
                changed.then_some(target)
            } else {
                None
            }
        } else {
            None
        };
        let tab_target = tab_target.or_else(|| {
            (can_focus && self.focus_requested && self.animate_focus)
                .then_some(selected)
                .flatten()
        });
        if let Some(target) = tab_target {
            // Resolve folder traversal before virtualization, including offscreen neighbors. Reuse this
            // target across discarded passes so one key cannot advance twice.
            self.tab_navigation = Some((frame, target, tab_traversal));
            context.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        }
        let mut pages = 0;
        if can_focus && !context.text_edit_focused() {
            context.input_mut(|input| {
                input.events.retain(|event| {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = event
                        && *modifiers == egui::Modifiers::NONE
                    {
                        match key {
                            egui::Key::PageUp => pages -= 1,
                            egui::Key::PageDown => pages += 1,
                            _ => return true,
                        }
                        return false;
                    }
                    true
                })
            });
        }
        if self.page_frame == Some(frame) {
            pages = 0;
        } else if pages != 0 {
            self.page_frame = Some(frame);
        }
        // A new Shell order can relocate focus without owning the viewport.
        // Only explicit navigation/reopening may recenter it.
        let snap = recenter || (self.focus_requested && !self.animate_focus);
        let restore = self.restored_grid.is_some() && snapshot.is_some();
        let reflow = reflow_anchor.filter(|_| !snap && !restore);
        if let Some(anchor) = reflow {
            // DPI startup and resizing can change columns after a sizing pass.
            // Keep the center row's document instead of clamping its old pixel
            // offset to an unrelated row in the new grid.
            self.scroll_offset = self.layout.center_offset(anchor);
            self.page_target = None;
            self.swipe.clear();
        }
        let was_scrolling = self.scroll_target.is_some() || self.page_target.is_some();
        // Keyboard navigation owns selection until it reaches its destination.
        // Fresh pointer movement can take over on a subsequent idle frame.
        let pointer_selection =
            pointer_moved && !was_scrolling && tab_target.is_none() && !snap && !restore;
        let pointer_target = pointer_selection
            .then(|| {
                self.card_paths.iter().find_map(|(id, _, index)| {
                    let response = context.read_response(*id)?;
                    context
                        .rect_contains_pointer(response.layer_id, response.rect)
                        .then_some((*id, *index))
                })
            })
            .flatten();
        let pointer_takeover =
            can_focus && pointer_target.is_some_and(|(_, index)| self.scroll_target != Some(index));
        if snap || restore || reflow.is_some() || tab_target.is_some() || pages != 0 {
            // egui smooths wheels in shared InputState as well as ScrollArea.
            // A reopened view must not inherit that tail, including extra passes.
            self.wheel_reset_frame = Some(frame);
        } else if self.wheel_reset_frame.is_some_and(|reset| frame > reset)
            && context.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
            })
        {
            self.wheel_reset_frame = None;
        }
        let wheel_enabled = self.wheel_reset_frame.is_none();
        if snap
            || pointer_takeover
            || context.input(|input| {
                input.pointer.any_pressed()
                    || input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
            })
        {
            self.scroll_target = None;
            self.page_target = None;
        }
        if let Some(target) = tab_target {
            self.page_target = None;
            self.scroll_target = Some(target);
        }
        let mut focus_target = self
            .scroll_target
            .or(relocated_focus)
            .or_else(|| snap.then_some(selected).flatten())
            .or_else(|| {
                pointer_takeover
                    .then_some(pointer_target.map(|(_, index)| index))
                    .flatten()
            });
        if pages != 0 && !snap {
            let page = if grid { inset.height() } else { inset.width() }.max(1.0);
            let maximum = self.layout.extent(page) - page;
            self.page_target = Some(
                (self.page_target.unwrap_or(self.scroll_offset) + pages as f32 * page)
                    .clamp(0.0, maximum),
            );
            self.scroll_target = None;
            focus_target = None;
        }
        // Restore keyboard ownership after a background click without recentering.
        if focus_target.is_none()
            && can_focus
            && !self.selection_only
            && context.memory(|memory| memory.focused().is_none())
        {
            focus_target = selection;
        }
        let time = context.input(|input| input.time);
        let mut elapsed = self
            .scroll_time
            .map_or(0.0, |previous| (time - previous).max(0.0));
        if (tab_target.is_some() || pages != 0) && !was_scrolling {
            // An input after a long idle starts an animation, not a large jump.
            elapsed = elapsed.min(1.0 / 60.0);
        }
        self.scroll_time = Some(time);
        if snap {
            self.scroll_offset = self
                .layout
                .center_offset(focus_target.or(selected).unwrap_or(0));
            self.scroll_target = None;
        } else if let Some(destination) = self
            .scroll_target
            .map(|target| self.layout.center_offset(target))
            .or(self.page_target)
        {
            self.scroll_offset +=
                (destination - self.scroll_offset) * (1.0 - (-elapsed / 0.055).exp()) as f32;
            let tolerance =
                (0.5 / context.pixels_per_point()).max(destination.abs() * f32::EPSILON);
            if (destination - self.scroll_offset).abs() <= tolerance {
                self.scroll_offset = destination;
                self.scroll_target = None;
                self.page_target = None;
            } else {
                context.request_repaint();
            }
        }
        let mut wanted = Vec::new();
        egui::Area::new("thumbnail_view".into())
            .order(egui::Order::Middle)
            .fade_in(false)
            .movable(false)
            .sense(egui::Sense::click())
            .fixed_pos(screen.min)
            .constrain(false)
            .show(context, |ui| {
                if ui.is_sizing_pass() {
                    context.request_discard("resolve thumbnail_view sizing before presentation");
                }
                let menu_response = self.background.as_ref().map(|menu| {
                    let id = ui.make_persistent_id((
                        "thumbnail_view-background",
                        menu.labels().is_none(),
                        menu.owner.tab,
                        menu.owner.instance,
                    ));
                    ui.interact(screen, id, egui::Sense::hover())
                });
                if !enabled || egui::Popup::is_any_open(context) {
                    let opacity = ui.opacity();
                    ui.disable();
                    ui.set_opacity(opacity);
                }
                // Keep the backdrop and cards on one parent layer; the header
                // and filters are sibling sublayers, always above this dimming.
                ui.painter()
                    .with_clip_rect(backdrop.intersect(context.content_rect()))
                    .rect_filled(backdrop, 0.0, crate::chrome::THUMBNAIL_VIEW_BACKDROP);
                ui.set_clip_rect(screen);
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                let Some(snapshot) = snapshot else {
                    ui.painter().text(
                        screen.center() - egui::vec2(0.0, header_height * 0.5),
                        Align2::CENTER_CENTER,
                        localization::text(ui.ctx(), Text::LoadingFolderOrderNotice),
                        FontId::proportional(crate::chrome::TEXT_LG),
                        crate::chrome::FOREGROUND,
                    );
                    return;
                };
                if snapshot.items.is_empty() {
                    self.card_paths.clear();
                    if let (Some(menu), Some(response)) = (&self.background, &menu_response) {
                        menu.show(ui, response, &[], actions);
                    }
                    ui.painter().text(
                        screen.center() - egui::vec2(0.0, header_height * 0.5),
                        Align2::CENTER_CENTER,
                        localization::text(context, Text::NoMatchingFiles),
                        FontId::proportional(crate::chrome::TEXT_LG),
                        crate::chrome::MUTED,
                    );
                    return;
                }
                ui.style_mut().always_scroll_the_only_direction = true;
                ui.spacing_mut().scroll.bar_width = 5.0;
                let rail = if grid {
                    Rect::from_min_max(
                        egui::pos2(padding.right() - crate::gallery_rail::WIDTH, padding.top()),
                        padding.max,
                    )
                } else {
                    Rect::from_min_max(
                        egui::pos2(
                            padding.left(),
                            padding.bottom() - crate::gallery_rail::WIDTH,
                        ),
                        padding.max,
                    )
                };
                // Keep wheel ownership across the full dimmed panel, including
                // the gutter outside the inset scroll area's hit regions.
                let gutter_scroll = if wheel_enabled
                    && ui.is_enabled()
                    && ui.rect_contains_pointer(screen)
                    && ui.input(|input| {
                        input
                            .pointer
                            .hover_pos()
                            .is_some_and(|p| !inset.contains(p))
                    }) {
                    let delta =
                        ui.input_mut(|input| std::mem::take(&mut input.smooth_scroll_delta));
                    delta.x + delta.y
                } else {
                    0.0
                };
                let background = ui.interact(
                    screen,
                    ui.id().with("thumbnail_view-swipe"),
                    egui::Sense::drag(),
                );
                let content_extent =
                    self.layout
                        .extent(if grid { inset.height() } else { inset.width() });
                if grid {
                    self.swipe.update_vertical(
                        &background,
                        ui.id()
                            .with(("thumbnail-grid", &snapshot.folder_path, current)),
                        &mut self.scroll_offset,
                        (content_extent - inset.height()).max(0.0),
                        recenter || self.focus_requested || tab_target.is_some(),
                    );
                } else {
                    self.swipe.update(
                        &background,
                        snapshot,
                        current,
                        &mut self.scroll_offset,
                        (content_extent - inset.width()).max(0.0),
                        recenter || self.focus_requested || tab_target.is_some(),
                    );
                }
                let mut scroll_ui = ui.new_child(egui::UiBuilder::new().max_rect(inset));
                let ui = &mut scroll_ui;
                let scroll_id = ui.make_persistent_id(egui::IdSalt::new("thumbnail_view-scroll"));
                if !snap
                    && !restore
                    && reflow.is_none()
                    && self.scroll_target.is_none()
                    && self.page_target.is_none()
                    && let Some(offset) = crate::gallery_rail::advance_offset(context, scroll_id)
                {
                    self.scroll_offset = offset;
                }
                if snap || restore || reflow.is_some() || pages != 0 {
                    // Retire egui's pending reveal target, wheel velocity and drag
                    // state before the first presentation of a reopened strip.
                    let mut state = egui::scroll_area::State::default();
                    if grid {
                        state.offset.y = self.scroll_offset;
                    } else {
                        state.offset.x = self.scroll_offset;
                    }
                    state.store(
                        context,
                        ui.make_persistent_id(egui::IdSalt::new("thumbnail_view-scroll")),
                    );
                }
                let scroll = if grid {
                    egui::ScrollArea::vertical()
                } else {
                    egui::ScrollArea::horizontal()
                }
                .content_margin(egui::Margin::ZERO)
                .id_salt("thumbnail_view-scroll")
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Never,
                    mouse_wheel: wheel_enabled,
                    ..Default::default()
                })
                // The fixed card geometry determines overflow before the first sizing pass.
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .scroll_offset(if grid {
                    egui::vec2(0.0, self.scroll_offset - gutter_scroll)
                } else {
                    egui::vec2(self.scroll_offset - gutter_scroll, 0.0)
                })
                .auto_shrink([false, false])
                .max_height(inset.height());
                let mut output = scroll.show_viewport_styled(ui, |ui, viewport| {
                    // The scrollbar keeps its inset track; cards and their hit regions
                    // extend through the side gutters to the media boundary.
                    let mut clip = ui.clip_rect();
                    clip.min.x = screen.left();
                    clip.max.x = screen.right();
                    ui.set_clip_rect(clip);
                    let origin = ui.min_rect().min;
                    ui.set_min_size(if grid {
                        egui::vec2(viewport.width(), content_extent)
                    } else {
                        egui::vec2(content_extent, viewport.height())
                    });
                    let range = self.layout.visible(viewport);
                    let mut indices: Vec<_> = range.clone().collect();
                    if let Some(target) = focus_target
                        .or(selection)
                        .filter(|index| *index < snapshot.items.len() && !range.contains(index))
                    {
                        // Materialize the keyboard target while it approaches the
                        // viewport, so rapid traversal + Enter keeps its meaning.
                        indices.push(target);
                    }
                    let row_height = ui.fonts_mut(|fonts| {
                        fonts.row_height(&FontId::proportional(crate::chrome::TEXT_SM))
                    });
                    // Reserve a stable caption band independent of aspect or filename.
                    // Compact windows elide sooner so the position above stays visible.
                    let caption_rows = if grid {
                        indicator::MAX_ROWS
                    } else {
                        ((ui.clip_rect().height()
                            - layout::DIAMETER
                            - 2.0 * indicator::GAP
                            - 2.0 * indicator::TEXT_GAP
                            - row_height
                            - 4.0)
                            / row_height)
                            .floor()
                            .clamp(1.0, indicator::MAX_ROWS as f32) as usize
                    };
                    let caption_bottom = if grid {
                        ui.clip_rect().bottom()
                    } else {
                        rail.top() - 4.0
                    };
                    let center_y = (origin.y + viewport.height() * 0.5 - header_height * 0.5).min(
                        caption_bottom
                            - layout::DIAMETER * 0.5
                            - indicator::GAP
                            - indicator::TEXT_GAP
                            - row_height * caption_rows as f32
                            - 2.0,
                    );
                    let offset_y = if grid {
                        0.0
                    } else {
                        center_y - (origin.y + viewport.height() * 0.5)
                    };
                    let card_rect = |index| {
                        let rect = self
                            .layout
                            .rect(index, origin, viewport.size())
                            .translate(egui::vec2(0.0, offset_y));
                        if !self.previews.contains_key(&snapshot.items[index].path)
                            && self.held_deleted.as_ref() != Some(&snapshot.items[index].path)
                        {
                            Rect::from_center_size(
                                rect.center(),
                                Vec2::splat(rect.size().length() / std::f32::consts::SQRT_2),
                            )
                        } else {
                            rect
                        }
                    };
                    let sweep = self.marquee.update(
                        ui,
                        screen,
                        if gallery || content_extent > viewport.size()[usize::from(grid)] {
                            rail
                        } else {
                            Rect::NOTHING
                        },
                        origin,
                        range.clone(),
                        &card_rect,
                        snapshot,
                        self.held_deleted.as_deref(),
                    );
                    // Set the shared target before creating any button so queued
                    // pointer or Tab navigation + Enter cannot activate the old target.
                    let pointer_target =
                        (pointer_selection && ui.is_enabled() && focus_target.is_none())
                            .then(|| {
                                range.clone().find(|index| {
                                    let id = ui.id().with((
                                        "thumbnail_view-item",
                                        &snapshot.items[*index].path,
                                    ));
                                    ui.rect_contains_pointer(context.read_response(id).map_or_else(
                                        || card_rect(*index),
                                        |response| response.rect,
                                    ))
                                })
                            })
                            .flatten()
                            .map(|index| {
                                ui.id()
                                    .with(("thumbnail_view-item", &snapshot.items[index].path))
                            });
                    let requested_target = focus_target
                        .filter(|index| can_focus && ui.is_enabled() && indices.contains(index))
                        .map(|index| {
                            ui.id()
                                .with(("thumbnail_view-item", &snapshot.items[index].path))
                        })
                        .or(pointer_target.filter(|_| can_focus));
                    if let Some(id) = requested_target {
                        context.memory_mut(|memory| memory.request_focus(id));
                    }
                    let mut selected_index = selection;
                    let mut cards = Vec::new();
                    let mut focused_card = None;
                    self.card_paths.clear();
                    for index in indices {
                        let item = &snapshot.items[index];
                        let deleted = self.held_deleted.as_ref() == Some(&item.path);
                        if !deleted {
                            wanted.push((item.path.clone(), item.kind));
                        }
                        let base = card_rect(index);
                        let id = ui.id().with(("thumbnail_view-item", &item.path));
                        let presented_rect = context
                            .read_response(id)
                            .map_or(base, |response| response.rect);
                        let rect = base;
                        let response = ui
                            .interact(
                                rect,
                                ui.id().with(("thumbnail_view-item", &item.path)),
                                if deleted {
                                    egui::Sense::click()
                                } else {
                                    egui::Sense::click_and_drag()
                                },
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        self.card_paths
                            .push((response.id, item.path.clone(), index));
                        let active = !self.reference && selected == Some(index);
                        if !deleted {
                            let mut drag_response = response.clone();
                            drag_response.rect = presented_rect;
                            self.drag.observe(&drag_response, &item.path);
                        }
                        if focus_target == Some(index)
                            && response.enabled()
                            && !egui::Popup::is_any_open(context)
                        {
                            self.focus_requested = false;
                        }
                        crate::tab_focus::observe(&response, ("thumbnail_view-item", &item.path));
                        if response.has_focus() {
                            self.selection_only = false;
                            focused_card = Some(response.id);
                            selected_index = Some(index);
                            self.selection = Some(item.path.clone());
                            self.gallery_index = gallery.then_some(index);
                            // Arrow navigation resolves after layout, so gained_focus alone
                            // cannot observe every transition on the following frame.
                            if self.focused_card != focused_card
                                && pointer_target != focused_card
                                && focus_target.is_none()
                                && !restore
                            {
                                self.scroll_target = Some(index);
                                context.request_repaint();
                            }
                        }
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                ui.is_enabled(),
                                thumbnail_view_label(&item.path, deleted, language),
                            )
                        });
                        context.accesskit_node_builder(response.id, |node| {
                            node.set_description(format!(
                                "{}{}",
                                item.path.display(),
                                if active {
                                    Text::ThumbnailViewCurrentSuffix.in_language(language)
                                } else {
                                    ""
                                }
                            ));
                        });
                        cards.push((index, response));
                    }
                    if focused_card.is_some() {
                        self.focused_card = focused_card;
                    }
                    for (index, response) in cards {
                        let item = &snapshot.items[index];
                        let deleted = self.held_deleted.as_ref() == Some(&item.path);
                        let rect = response.rect;
                        let preview = self.previews.get(&item.path);
                        let current = !self.reference && selected == Some(index);
                        let marked = self.marquee.contains(&item.path);
                        let border = if current || marked {
                            let density = ui.ctx().pixels_per_point();
                            let textured =
                                item.kind != MediaKind::Audio && matches!(preview, Some(Ok(_)));
                            let border = thumbnail_outline(rect, textured.then_some(rect), density);
                            if marked {
                                ui.painter().rect_filled(
                                    border.expand(1.),
                                    0.,
                                    crate::gallery_rail::thumb_color(),
                                );
                            }
                            Some(border)
                        } else {
                            None
                        };
                        match preview {
                            Some(Ok((texture, duration))) => {
                                let target = if item.kind == MediaKind::Audio {
                                    ui.painter().rect_filled(rect, 0.0, crate::chrome::BORDER);
                                    Rect::from_center_size(
                                        rect.center(),
                                        egui::vec2(rect.width(), rect.height() * (2.0 / 3.0)),
                                    )
                                } else {
                                    crate::transparency::thumbnail(ui.painter(), rect);
                                    rect
                                };
                                ui.painter().image(
                                    texture.id(),
                                    target,
                                    self.gallery_video_uvs
                                        .get(&item.path)
                                        .copied()
                                        .unwrap_or_else(|| {
                                            Rect::from_min_max(
                                                egui::Pos2::ZERO,
                                                egui::pos2(1.0, 1.0),
                                            )
                                        }),
                                    thumbnail_tint(item.kind),
                                );
                                if let Some(duration) = duration {
                                    draw_duration(ui, rect, *duration, false);
                                }
                            }
                            _ if deleted => {
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    localization::text(ui.ctx(), Text::Deleted),
                                    FontId::proportional(crate::chrome::TEXT_MD),
                                    crate::chrome::MUTED,
                                );
                            }
                            Some(Err(_)) => {
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    localization::text(ui.ctx(), Text::NoPreview),
                                    FontId::proportional(crate::chrome::TEXT_MD),
                                    crate::chrome::MUTED,
                                );
                            }
                            None => {
                                ui.painter().rect_filled(rect, 0.0, crate::chrome::BORDER);
                            }
                        }
                        if current && let Some(border) = border {
                            ui.painter().rect_stroke(
                                border,
                                0.0,
                                egui::Stroke::new(1.0, crate::chrome::FOREGROUND),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if !deleted && sweep.is_none() {
                            crate::thumbnail_menu::show(
                                ui,
                                &response,
                                &item.path,
                                self.browse_scope,
                                self.menu_owner,
                                actions,
                            );
                        }
                        if swipe::clicked(&response) {
                            actions.push(if !deleted && click_modifiers(&response).ctrl {
                                UiAction::OpenThumbnailViewWindow(item.path.clone())
                            } else {
                                UiAction::OpenThumbnailViewMedia(item.path.clone(), false)
                            });
                        }
                        if !deleted && response.middle_clicked() {
                            actions.push(UiAction::OpenThumbnailViewMedia(item.path.clone(), true));
                        }
                    }
                    if let Some(rect) = sweep {
                        towavue_runtime_windows::paint_selection_outline(ui.painter(), rect);
                    }
                    if let Some(index) = selected_index {
                        let item = &snapshot.items[index];
                        let textured = item.kind != MediaKind::Audio
                            && matches!(self.previews.get(&item.path), Some(Ok(_)));
                        let bounds = self.indicator.paint(ui, card_rect(index), origin, textured);
                        let width = if grid {
                            indicator::caption_width(bounds.left(), rail.left())
                        } else {
                            indicator::TEXT_WIDTH
                        };
                        let (position, name) = if let Some(timeline) = &self.timeline {
                            (
                                crate::gallery::format_day(timeline.dates[index], language),
                                crate::display_name_with_parent(&item.path),
                            )
                        } else {
                            (
                                format!("{} / {}", index + 1, snapshot.items.len()),
                                display_name(&item.path),
                            )
                        };
                        for (caption, below) in [(position, false), (name, true)] {
                            let rows = if below { caption_rows } else { 1 };
                            let text = indicator::caption(ui, caption, width, rows);
                            if below
                                && text.elided
                                && let Some(response) = context.read_response(
                                    ui.id().with(("thumbnail_view-item", &item.path)),
                                )
                            {
                                response.help_text(text.text().to_owned());
                            }
                            let y = if below {
                                bounds.bottom() + indicator::TEXT_GAP
                            } else {
                                bounds.top() - indicator::TEXT_GAP - text.size().y
                            };
                            ui.painter().galley(
                                egui::pos2(bounds.left(), y),
                                text,
                                crate::chrome::FOREGROUND,
                            );
                        }
                    }
                });
                let axis = usize::from(grid);

                let selection = self
                    .selection
                    .as_deref()
                    .and_then(|path| self.layout.index(path));
                let months = self.timeline.as_ref().map(|timeline| {
                    timeline
                        .months
                        .iter()
                        .map(|&(date, index)| crate::gallery_rail::Month {
                            date,
                            offset: self.layout.center_offset(index),
                        })
                        .collect::<Vec<_>>()
                });
                let scrollable = crate::gallery_rail::show_positions(
                    ui,
                    &mut output,
                    rail,
                    snapshot.items.len(),
                    selected.filter(|_| !self.reference),
                    selection,
                    snap || restore || reflow.is_some() || tab_traversal,
                    axis,
                    months.as_deref(),
                );
                self.scroll_offset = if grid {
                    output.state.offset.y
                } else {
                    output.state.offset.x
                };
                self.restored_grid = None;
                self.swipe.exclusions.clear();
                self.swipe
                    .exclusions
                    .extend(self.card_paths.iter().filter_map(|(id, _, _)| {
                        context
                            .read_response(*id)
                            .map(|response| response.interact_rect)
                    }));
                if scrollable {
                    self.swipe.exclusions.push(rail);
                }
                if let Some(bar) = context.read_response(output.id.with(0usize)) {
                    self.swipe.exclusions.push(bar.interact_rect);
                }
                if !self.marquee.sweeping(context)
                    && let (Some(menu), Some(response)) = (&self.background, &menu_response)
                {
                    menu.show(ui, response, &self.swipe.exclusions, actions);
                }
            });
        if (editing
            || (selected.is_none()
                && (self.reference
                    || self.browse_scope != crate::thumbnail_menu::Scope::ThumbnailView)))
            && snapshot.is_some()
        {
            // Consume the opening reveal only after laying out the first listing.
            // Text focus stays in the header even if that listing arrives later.
            self.focus_requested = false;
        }
        // The ready set is bounded; prioritize the anchor and then its neighbors.
        let anchor = self.layout.nearest(self.scroll_offset);
        if let Some(snapshot) = snapshot {
            let indices: HashMap<_, _> = self
                .card_paths
                .iter()
                .map(|(_, path, index)| (path, *index))
                .collect();
            wanted.sort_by_key(|(path, _)| {
                indices
                    .get(path)
                    .copied()
                    .unwrap_or(snapshot.items.len())
                    .abs_diff(anchor)
            });
        }
        if enabled {
            self.set_visible(wanted);
        } else {
            self.pause_preparation();
        }
        if let Some(action) = self.drag.finish(context) {
            if let UiAction::DragThumbnailViewFile(path, _) = &action
                && !self.marquee.contains(path)
            {
                self.clear_selection();
            }
            actions.push(action);
        }
    }

    #[cfg(test)]
    pub fn show_recent(
        &mut self,
        ui: &mut egui::Ui,
        paths: &[PathBuf],
        revision: u64,
        enabled: bool,
        actions: &mut Vec<UiAction>,
    ) -> RecentGrid {
        self.show_recent_with_policy(
            ui,
            paths,
            (revision, crate::thumbnail_menu::Scope::Gallery),
            enabled,
            actions,
            PreparationPolicy::All,
        )
    }

    pub fn show_recent_with_policy(
        &mut self,
        ui: &mut egui::Ui,
        paths: &[PathBuf],
        (revision, scope): (u64, crate::thumbnail_menu::Scope),
        enabled: bool,
        actions: &mut Vec<UiAction>,
        policy: PreparationPolicy,
    ) -> RecentGrid {
        let mut hovered_path = None;
        let mut thumbnails = Vec::new();
        self.recent_drag
            .begin_recent(ui.ctx(), revision, ui.clip_rect(), enabled);
        let mut wanted = Vec::new();
        let origin = ui.cursor().top();
        let width = ui.available_width();
        const GAP: f32 = GALLERY_GAP;
        let columns = grid::columns(width, GALLERY_CELL_SIZE, GALLERY_GAP);
        let cell_width = GALLERY_CELL_SIZE.min(width.max(1.0));
        let cell_height = cell_width;
        let row_height = cell_height + GAP;
        let row_count = paths.len().div_ceil(columns);
        let mut focus = self
            .recent_focus
            .as_ref()
            .and_then(|path| paths.iter().position(|candidate| candidate == path));
        let navigation = if enabled
            && self
                .focused_card
                .is_some_and(|id| ui.memory(|memory| memory.has_focus(id)))
        {
            crate::list_navigation::Navigation::for_list(ui)
        } else {
            Default::default()
        };
        if navigation.moved()
            && let Some(index) = focus
        {
            let delta = navigation.rows(ui.clip_rect().height(), row_height) * columns as isize;
            focus = Some(
                index
                    .saturating_add_signed(delta)
                    .min(paths.len().saturating_sub(1)),
            );
        }
        let rows = recent_rows(
            ui.clip_rect(),
            origin,
            row_height,
            row_count,
            focus.map(|i| i / columns),
        );
        let mut focused_card = None;
        let mut recent_focus = None;
        let opacity = ui.opacity();
        ui.add_enabled_ui(enabled, |ui| {
            // Covered cards keep their appearance; only their input is disabled.
            ui.set_opacity(opacity);
            let (grid, _) = ui.allocate_exact_size(
                egui::vec2(width, row_count as f32 * row_height),
                egui::Sense::hover(),
            );
            // Only visible rows and the focused row's neighbors need widgets. Keeping
            // those neighbors lets egui's normal arrow/Tab navigation cross viewports.
            for row in rows.into_iter().flatten() {
                let start = row * columns;
                for (column, path) in paths[start..(start + columns).min(paths.len())]
                    .iter()
                    .enumerate()
                {
                    let rect = Rect::from_min_size(
                        grid.min
                            + egui::vec2(
                                column as f32 * (cell_width + GAP),
                                row as f32 * row_height,
                            ),
                        egui::vec2(cell_width, cell_height),
                    );
                    let mut card_ui =
                        ui.new_child(egui::UiBuilder::new().id_salt(path).max_rect(rect));
                    let ui = &mut card_ui;
                    let id = ui.id().with("card");
                    // The fixed image frame owns input while only its sampled pixels zoom.
                    let hovered = enabled
                        && ui
                            .ctx()
                            .read_response(id)
                            .is_some_and(|response| response.hovered() || response.has_focus());
                    let hover = hover_zoom::value(ui.ctx(), id.with("gallery-hover"), hovered);
                    let uv = self
                        .gallery_video_uvs
                        .get(path)
                        .copied()
                        .unwrap_or_else(|| {
                            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
                        });
                    let kind = MediaKind::from_path(path).unwrap_or(MediaKind::Image);
                    let image_rect = match self.previews.get(path) {
                        Some(Ok((texture, _))) => gallery_thumbnail(
                            rect,
                            if kind == MediaKind::Audio {
                                egui::vec2(2.0, 1.0)
                            } else {
                                texture.size_vec2() * uv.size()
                            },
                            1.0,
                        ),
                        None => gallery_thumbnail(rect, Vec2::splat(1.0), 1.0),
                        Some(Err(_)) => rect,
                    };
                    let response = ui.interact(image_rect, id, egui::Sense::click_and_drag());
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            enabled,
                            display_name(path),
                        )
                    });
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_description(path.display().to_string())
                    });
                    if navigation.moved() && focus == Some(start + column) {
                        response.request_focus();
                    }
                    if response.has_focus() {
                        focused_card = Some(response.id);
                        recent_focus = Some(path.clone());
                        if self.focused_card != focused_card {
                            response.scroll_to_me(None);
                        }
                    }
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    if enabled
                        && response.hovered()
                        && !egui::Popup::is_any_open(ui.ctx())
                        && ui.input(|input| input.raw.hovered_files.is_empty())
                    {
                        hovered_path = Some(path.clone());
                    }
                    if let Some(kind) = MediaKind::from_path(path)
                        && !wanted.iter().any(|(existing, _)| existing == path)
                    {
                        wanted.push((path.clone(), kind));
                    }
                    thumbnails.push(response.interact_rect);
                    self.recent_drag.observe(&response, path);
                    match self.previews.get(path) {
                        Some(Ok((texture, duration))) => {
                            let target = if kind == MediaKind::Audio {
                                ui.painter().rect_filled(
                                    image_rect,
                                    egui::CornerRadius::ZERO,
                                    crate::chrome::BORDER,
                                );
                                Rect::from_center_size(
                                    image_rect.center(),
                                    egui::vec2(
                                        image_rect.width(),
                                        image_rect.height() * (2.0 / 3.0),
                                    ),
                                )
                            } else {
                                image_rect
                            };
                            let scaled = Rect::from_center_size(
                                target.center(),
                                target.size() * (1.0 + 0.15 * hover),
                            );
                            let clipped = scaled.intersect(image_rect);
                            let sampled = egui::emath::RectTransform::from_to(scaled, uv)
                                .transform_rect(clipped);
                            crate::media_preview::image_rounded(
                                ui,
                                texture.id(),
                                clipped,
                                sampled,
                                image_rect,
                                egui::CornerRadius::ZERO,
                                thumbnail_tint(kind),
                            );
                            if let Some(duration) = duration {
                                draw_duration(ui, image_rect, *duration, false);
                            }
                        }
                        Some(Err(_)) => {
                            ui.painter().text(
                                image_rect.center(),
                                Align2::CENTER_CENTER,
                                localization::text(ui.ctx(), Text::NoPreview),
                                FontId::proportional(crate::chrome::TEXT_MD),
                                crate::chrome::MUTED,
                            );
                        }
                        None => {
                            ui.painter()
                                .rect_filled(image_rect, 0.0, crate::chrome::BORDER);
                        }
                    }
                    crate::thumbnail_menu::show(
                        ui,
                        &response,
                        path,
                        scope,
                        self.menu_owner,
                        actions,
                    );
                    if response.middle_clicked() {
                        actions.push(UiAction::OpenGalleryBackground(path.clone()));
                    } else if swipe::clicked(&response) {
                        let modifiers = click_modifiers(&response);
                        actions.push(if modifiers.ctrl || modifiers.alt {
                            UiAction::Recent(crate::menu::RecentAction::Open(
                                path.clone(),
                                towavue_runtime_windows::RecentKind::File,
                                if modifiers.ctrl {
                                    crate::menu::OpenTarget::Window
                                } else {
                                    crate::menu::OpenTarget::Replace
                                },
                            ))
                        } else {
                            UiAction::OpenMedia(path.clone(), true)
                        });
                    }
                    if enabled {
                        response.help_path(path);
                    }
                }
            }
        });
        actions.extend(self.recent_drag.finish(ui.ctx()));
        self.focused_card = focused_card;
        self.recent_focus = recent_focus;
        self.gallery_viewport = wanted.iter().map(|(path, _)| path.clone()).collect();
        let foreground = wanted.len();
        // Keep recently prepared offscreen pixels before spending spare slots on
        // newest-first prefetch. Filling every spare slot with new requests used
        // to evict all older ready cards as soon as they left the viewport.
        for path in &self.preview_order {
            if policy != PreparationPolicy::All || wanted.len() >= VISIBLE_PREVIEW_LIMIT {
                break;
            }
            if self.previews.get(path).is_some_and(Result::is_ok)
                && !self.refreshing.contains(path)
                && !paths.is_empty()
                && !wanted.iter().any(|(existing, _)| existing == path)
                && let Some(kind) = MediaKind::from_path(path)
            {
                wanted.push((path.clone(), kind));
            }
        }
        // Only spend spare request slots when media work permits speculation.
        for path in paths {
            if policy != PreparationPolicy::All || wanted.len() >= VISIBLE_PREVIEW_LIMIT {
                break;
            }
            if let Some(kind) = MediaKind::from_path(path)
                && !wanted.iter().any(|(existing, _)| existing == path)
            {
                wanted.push((path.clone(), kind));
            }
        }
        if policy == PreparationPolicy::Paused {
            self.pause_warming();
            if !self.visible.is_empty() {
                self.generation = self.loader.request(Vec::new());
                self.visible.clear();
            }
        } else {
            self.set_visible_prioritized(wanted, foreground);
        }
        RecentGrid {
            thumbnails,
            columns,
            row_height,
            hovered: hovered_path,
            visible: if ui.clip_rect().is_positive() {
                let start = ((ui.clip_rect().top() - origin + GAP) / row_height)
                    .floor()
                    .max(0.0) as usize;
                let end = ((ui.clip_rect().bottom() - origin) / row_height)
                    .ceil()
                    .max(0.0) as usize;
                (start.min(row_count) * columns).min(paths.len())
                    ..(end.min(row_count) * columns).min(paths.len())
            } else {
                0..0
            },
        }
    }

    pub(super) fn filmstrip_texture(
        &self,
        path: &Path,
    ) -> Option<(&TextureHandle, Rect, Option<Duration>)> {
        let (texture, duration) = self.previews.get(path)?.as_ref().ok()?;
        Some((
            texture,
            self.gallery_video_uvs
                .get(path)
                .copied()
                .unwrap_or(Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.))),
            *duration,
        ))
    }

    // The strip and a tab/seek hover can need different files in the same
    // pass. Submit one generation so neither surface cancels the other's work.
    pub(super) fn begin_filmstrip(&mut self) {
        self.combined = Some(Vec::new());
    }

    pub(super) fn finish_filmstrip(&mut self, visible: Vec<(PathBuf, MediaKind)>) {
        let mut wanted = self.combined.take().unwrap_or_default();
        for item in visible {
            if !wanted.contains(&item) {
                wanted.push(item);
            }
        }
        self.set_visible(wanted);
    }

    fn set_visible(&mut self, wanted: Vec<(PathBuf, MediaKind)>) {
        if let Some(batch) = &mut self.combined {
            batch.extend(wanted);
            return;
        }
        let foreground = wanted.len();
        self.set_visible_prioritized(wanted, foreground);
    }

    fn set_visible_prioritized(
        &mut self,
        mut wanted: Vec<(PathBuf, MediaKind)>,
        foreground: usize,
    ) {
        let visible: Vec<_> = wanted.iter().map(|(path, _)| path.clone()).collect();
        if visible != self.visible || foreground != self.foreground {
            self.warming = None;
            // Request slots bound worker concurrency, not the lifetime of ready
            // textures. Returning to a recently visited row must not upload it again.
            self.preview_order.retain(|path| {
                !visible.contains(path) && self.previews.get(path).is_some_and(Result::is_ok)
            });
            self.preview_order
                .sort_by_key(|path| !self.gallery_viewport.contains(path));
            self.preview_order.splice(0..0, visible.iter().cloned());
            let mut index = 0;
            let mut missing_foreground = 0;
            wanted.retain(|(path, _)| {
                let missing = !self.previews.contains_key(path) || self.refreshing.contains(path);
                missing_foreground += usize::from(missing && index < foreground);
                index += 1;
                missing
            });
            self.generation = self.loader.request_prioritized(wanted, missing_foreground);
            self.visible = visible;
            self.foreground = foreground;
            self.trim_retained_previews();
        }
    }

    fn trim_retained_previews(&mut self) {
        if self.previews.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        if self
            .retention_sampled
            .is_none_or(|sample| now.duration_since(sample) >= Duration::from_secs(2))
        {
            if let Some(available) = towavue_runtime_windows::available_physical_memory() {
                self.retention_budget =
                    (available / 64).clamp(16 * 1024 * 1024, 128 * 1024 * 1024) as usize;
            }
            self.retention_sampled = Some(now);
        }
        let mut bytes = 0_usize;
        let mut count = 0_usize;
        let foreground: std::collections::HashSet<_> =
            self.visible.iter().take(self.foreground).collect();
        self.preview_order.retain(|path| {
            let size = self
                .previews
                .get(path)
                .and_then(|preview| preview.as_ref().ok())
                // Account for both egui's pixels and the renderer's texture.
                .map_or(0, |(texture, _)| {
                    texture
                        .size()
                        .into_iter()
                        .product::<usize>()
                        .saturating_mul(8)
                });
            let protected = foreground.contains(path);
            let keep =
                protected || (count < 4096 && bytes.saturating_add(size) <= self.retention_budget);
            if keep {
                bytes = bytes.saturating_add(size);
                count += 1;
            }
            keep
        });
        let retained: std::collections::HashSet<_> = self.preview_order.iter().collect();
        self.previews.retain(|path, _| retained.contains(path));
        self.gallery_video_uvs
            .retain(|path, _| retained.contains(path));
        self.refreshing.retain(|path| retained.contains(path));
    }
}

fn thumbnail_view_label(path: &Path, deleted: bool, language: localization::Language) -> String {
    if deleted {
        format!(
            "{}{}",
            Text::DeletedPrefix.in_language(language),
            display_name(path)
        )
    } else {
        display_name(path)
    }
}

fn duration_background(rect: Rect, size: Vec2, strip: bool) -> Rect {
    let origin = rect.right_bottom() - Vec2::splat(4.0) - size;
    let mut limit = rect.center();
    if strip {
        limit.x = rect.left() + 4.;
    }
    Rect::from_min_size(origin.max(limit), size)
}

pub(super) fn draw_duration(ui: &egui::Ui, rect: Rect, duration: Duration, strip: bool) {
    let galley = ui.painter().layout_no_wrap(
        format_time(media_time(duration)),
        FontId::proportional(crate::chrome::TEXT_SM),
        crate::chrome::FOREGROUND,
    );
    let padding = Vec2::new(4.0, 2.0);
    let size = galley.size() + 2.0 * padding;
    let background = duration_background(rect, size, strip);
    // Very thin thumbnails may place the badge beyond the image, within its cell.
    let painter = ui.painter();
    painter.rect_filled(
        background,
        crate::chrome::RADIUS_XS,
        crate::chrome::TRACK.gamma_multiply(0.6),
    );
    painter.galley(background.min + padding, galley, crate::chrome::FOREGROUND);
}

pub(crate) fn thumbnail_tint(kind: MediaKind) -> Color32 {
    if kind == MediaKind::Audio {
        crate::chrome::MUTED
    } else {
        Color32::WHITE
    }
}

fn recent_rows(
    clip: Rect,
    origin: f32,
    height: f32,
    count: usize,
    focused: Option<usize>,
) -> [Range<usize>; 2] {
    let start = (((clip.top() - origin) / height).floor().max(0.0) as usize)
        .saturating_sub(1)
        .min(count);
    let end = ((((clip.bottom() - origin) / height).ceil().max(0.0) as usize) + 1).min(count);
    let mut ranges = [start..end, 0..0];
    if let Some(row) = focused {
        let focus = row.saturating_sub(1)..(row + 2).min(count);
        if focus.start <= end && focus.end >= start {
            ranges[0] = start.min(focus.start)..end.max(focus.end);
        } else if focus.start < start {
            ranges = [focus, start..end];
        } else {
            ranges[1] = focus;
        }
    }
    ranges
}

// Exact current, previous, next ordering, with O(1) access even in large folders.
fn neighbor_index(selected: usize, count: usize, rank: usize) -> usize {
    let paired = selected.min(count - selected - 1);
    if rank <= paired * 2 {
        if rank.is_multiple_of(2) {
            selected + rank / 2
        } else {
            selected - rank.div_ceil(2)
        }
    } else if selected > count - selected - 1 {
        selected - (rank - paired)
    } else {
        selected + (rank - paired)
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use towavue_core::{FolderMediaItem, FolderSnapshotSource, MediaKind, ShellIdentity};

    use super::*;

    fn assert_retention_budget(strip: &ThumbnailView) {
        assert!(strip.visible.len() <= VISIBLE_PREVIEW_LIMIT);
        let bytes: usize = strip
            .previews
            .values()
            .filter_map(|preview| preview.as_ref().ok())
            .map(|(texture, _)| texture.size().into_iter().product::<usize>() * 8)
            .sum();
        assert!(bytes <= strip.retention_budget);
        assert!(strip.previews.len() <= 4096);
    }

    #[test]
    fn return_scroll_keeps_textures_beyond_request_limit_and_evicts_by_bytes() {
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::return_scroll_keeps_textures_beyond_request_limit_and_evicts_by_bytes",
        ) else {
            return;
        };
        let context = crate::fonts::test_context();
        let mut strip =
            ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                .expect("strip");
        strip.retention_sampled = Some(std::time::Instant::now());
        let paths: Vec<_> = (0..192)
            .map(|index| root.join(format!("{index}.png")))
            .collect();
        let mut original = None;
        for batch in paths.chunks(VISIBLE_PREVIEW_LIMIT) {
            strip.set_visible(
                batch
                    .iter()
                    .map(|path| (path.clone(), MediaKind::Image))
                    .collect(),
            );
            for path in batch {
                let texture = context.load_texture(
                    path.display().to_string(),
                    egui::ColorImage::filled([16, 16], Color32::WHITE),
                    egui::TextureOptions::LINEAR,
                );
                if original.is_none() {
                    original = Some(texture.id());
                }
                strip.previews.insert(path.clone(), Ok((texture, None)));
            }
            strip.trim_retained_previews();
        }
        assert_eq!(strip.previews.len(), paths.len());
        strip.set_visible(Vec::new());
        assert_eq!(
            strip.previews.len(),
            paths.len(),
            "an empty viewport does not discard ready pixels"
        );
        strip.set_visible(
            paths[..4]
                .iter()
                .map(|path| (path.clone(), MediaKind::Image))
                .collect(),
        );
        assert_eq!(
            strip.previews[&paths[0]].as_ref().expect("retained").0.id(),
            original.expect("first")
        );
        strip.retention_budget = 8 * 16 * 16 * 8;
        strip.trim_retained_previews();
        assert_eq!(strip.previews.len(), 8);
        assert!(
            paths[..4]
                .iter()
                .all(|path| strip.previews.contains_key(path))
        );
        assert!(!strip.previews.contains_key(&paths[4]));
        assert_retention_budget(&strip);
    }

    #[test]
    fn gallery_progressively_warms_history_pauses_preserves_pixels_and_stops_at_capacity() {
        use crate::audio_export::tests::frame;
        use std::os::windows::process::CommandExt;
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::gallery_progressively_warms_history_pauses_preserves_pixels_and_stops_at_capacity",
        ) else {
            return;
        };
        let source = root.join("source.png");
        let output = std::process::Command::new(
            PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg"))
                .join("bin/ffmpeg.exe"),
        )
        .creation_flags(0x08000000)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=32x24:rate=1",
            "-frames:v",
            "1",
            "-threads",
            "1",
        ])
        .arg(&source)
        .output()
        .expect("owned PNG");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = std::fs::read(&source).expect("source bytes");
        let paths: Vec<_> = (0..96)
            .map(|index| {
                let path = root.join(format!("history-{:03}.png", 999 - index));
                std::fs::write(
                    &path,
                    if index == 70 {
                        b"invalid PNG".as_slice()
                    } else {
                        bytes.as_slice()
                    },
                )
                .expect("history source");
                path
            })
            .collect();
        let cache_path = root.join("cache");
        let cache = PreviewCache::new(cache_path.clone()).expect("owned cache");
        let (sent, events) = std::sync::mpsc::channel();
        let mut app = crate::Application::new_with_preview_cache(
            None,
            move |event| {
                let _ = sent.send(event);
            },
            cache,
        )
        .expect("app");
        app.recent_files = None;
        app.gallery_paths = paths.clone();
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(crate::chrome::style);
        app.ui_context = Some(context.clone());
        let size = egui::vec2(660.0, 400.0);
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let advance = |app: &mut crate::Application<_>| {
            let event = events
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("preview completion");
            if matches!(event, crate::AppEvent::ThumbnailViewReady) {
                app.handle_app_event(event);
            }
        };
        while app
            .thumbnail_view
            .visible
            .iter()
            .any(|path| !app.thumbnail_view.previews.contains_key(path))
        {
            advance(&mut app);
        }
        assert_eq!(app.thumbnail_view.previews.len(), VISIBLE_PREVIEW_LIMIT);
        assert_eq!(
            app.thumbnail_view.warming.as_ref(),
            Some(&paths[64]),
            "newest unprepared history first"
        );
        let retained: Vec<_> = app
            .thumbnail_view
            .previews
            .iter()
            .map(|(path, preview)| (path.clone(), preview.as_ref().expect("ready").0.id()))
            .collect();
        let next = app
            .thumbnail_view
            .recent_preparation
            .as_ref()
            .expect("cursor")
            .next;
        app.image_loading = true;
        frame(&mut app, size, vec![]);
        assert!(app.thumbnail_view.warming.is_none() && app.thumbnail_view.visible.is_empty());
        while let Ok(event) = events.try_recv() {
            if matches!(event, crate::AppEvent::ThumbnailViewReady) {
                app.handle_app_event(event);
            }
        }
        assert_eq!(
            app.thumbnail_view
                .recent_preparation
                .as_ref()
                .expect("paused cursor")
                .next,
            next
        );
        app.image_loading = false;
        frame(&mut app, size, vec![]);
        assert_eq!(
            app.thumbnail_view.warming.as_ref(),
            Some(&paths[64]),
            "resume unfinished item"
        );
        let _ = context.tex_manager().write().take_delta();
        while app
            .thumbnail_view
            .recent_preparation
            .as_ref()
            .expect("cursor")
            .next
            < paths.len()
        {
            let before = app
                .thumbnail_view
                .recent_preparation
                .as_ref()
                .expect("cursor")
                .next;
            if let Some(path) = &app.thumbnail_view.warming {
                assert_eq!(path, &paths[before]);
            }
            advance(&mut app);
            assert!(
                !app.thumbnail_view
                    .recent_preparation
                    .as_ref()
                    .expect("cursor")
                    .stopped
            );
        }
        let delta = context.tex_manager().write().take_delta();
        assert!(
            delta.set.is_empty() && delta.free.is_empty(),
            "cache-only completion never uploads or frees UI pixels"
        );
        for (path, id) in retained {
            assert_eq!(
                app.thumbnail_view.previews[&path]
                    .as_ref()
                    .expect("retained")
                    .0
                    .id(),
                id
            );
        }
        let fresh = PreviewCache::new(cache_path.clone()).expect("fresh memory");
        let expected = fresh
            .cached_image(&paths[0])
            .expect("cache read")
            .expect("newest disk pixels")
            .image;
        for (index, path) in paths.iter().enumerate() {
            let cached = fresh.cached_image(path).expect("cache read");
            if index == 70 {
                assert!(cached.is_none(), "bad individual source is skipped");
            } else {
                assert!(
                    cached.expect("all older history persists").image == expected,
                    "all pixels survive disk-only warming"
                );
            }
            assert_eq!(
                std::fs::read(path).expect("original"),
                if index == 70 {
                    b"invalid PNG".as_slice()
                } else {
                    bytes.as_slice()
                }
            );
        }
        let oldest = root.join("history-000.png");
        std::fs::write(&oldest, &bytes).expect("new history source");
        app.gallery_paths.push(oldest.clone());
        app.gallery_listing.invalidate();
        let filler = cache_path.join("owned-capacity-fixture");
        std::fs::File::create(&filler)
            .expect("owned budget fixture")
            .set_len(64 * 1024 * 1024)
            .expect("fill budget");
        frame(&mut app, size, vec![]);
        while !app
            .thumbnail_view
            .recent_preparation
            .as_ref()
            .expect("budget cursor")
            .stopped
        {
            advance(&mut app);
        }
        assert_eq!(
            std::fs::metadata(&filler).expect("no eviction").len(),
            64 * 1024 * 1024
        );
        assert!(fresh.cached_image(&paths[0]).expect("cache read").is_some());
        assert!(fresh.cached_image(&oldest).expect("cache read").is_none());
        let generation = app.thumbnail_view.generation;
        for _ in 0..3 {
            app.prepare_gallery(&context);
        }
        assert_eq!(
            app.thumbnail_view.generation, generation,
            "budget stop does not poll or retry every frame"
        );
        std::fs::remove_file(filler).expect("release owned capacity fixture");
        app.gallery_search = "history-000".into();
        frame(&mut app, size, vec![]);
        while !app
            .thumbnail_view
            .previews
            .get(&oldest)
            .is_some_and(Result::is_ok)
        {
            advance(&mut app);
        }
        // Pixels now precede optional persistence; neither the notification nor
        // take_completed is a disk-publication barrier.
        while fresh.cached_image(&oldest).expect("cache read").is_none()
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            fresh.cached_image(&oldest).expect("cache read").is_some(),
            "filtered visible demand still persists after a stopped pass"
        );
        app.gallery_paths.clear();
        app.gallery_listing.invalidate();
        frame(&mut app, size, vec![]);
        assert!(app.thumbnail_view.visible.is_empty() && app.thumbnail_view.warming.is_none());
        let tail = root.join("after-bitmaps.png");
        std::fs::write(&tail, &bytes).expect("eligible tail");
        app.gallery_search.clear();
        app.gallery_paths = (0..10_000)
            .map(|index| root.join(format!("memory-only-{index}.BMP")))
            .collect();
        app.gallery_paths.push(tail.clone());
        app.gallery_listing.invalidate();
        frame(&mut app, size, vec![]);
        while app
            .thumbnail_view
            .recent_preparation
            .as_ref()
            .expect("eligible cursor")
            .next
            != 1
            || app.thumbnail_view.warming.is_some()
        {
            advance(&mut app);
        }
        assert!(
            fresh.cached_image(&tail).expect("cache read").is_some(),
            "one eligible disk request beyond a long BMP-only prefix"
        );
        assert!(
            !app.thumbnail_view.previews.contains_key(&tail),
            "offscreen result stays disk-only"
        );
        drop(app);
    }

    #[test]
    fn gallery_held_pointer_delivers_and_paints_new_thumbnails() {
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::gallery_held_pointer_delivers_and_paints_new_thumbnails",
        ) else {
            return;
        };
        let mut bmp = vec![0_u8; 70];
        bmp[..2].copy_from_slice(b"BM");
        for (offset, value) in [(2, 70_u32), (10, 54), (14, 40), (18, 2), (22, 2), (34, 16)] {
            bmp[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bmp[26] = 1;
        bmp[28] = 24;
        bmp[54..].fill(180);
        let paths: Vec<_> = (0..80)
            .map(|i| {
                let path = root.join(format!("held-{i:03}.bmp"));
                std::fs::write(&path, &bmp).expect("owned BMP");
                path
            })
            .collect();
        let (notify, events) = std::sync::mpsc::channel();
        let mut app = crate::Application::new_with_preview_cache(
            None,
            move |event| {
                let _ = notify.send(event);
            },
            PreviewCache::new(root.join("cache")).expect("owned cache"),
        )
        .expect("app");
        app.recent_files = None;
        app.gallery_paths = paths;
        let context = crate::fonts::test_context();
        app.ui_context = Some(context.clone());
        let draw = |app: &mut crate::Application<_>, events| {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(660.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.draw_gallery(ui, true, &mut vec![]),
            )
        };
        let point = egui::pos2(650.0, 350.0);
        draw(
            &mut app,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(!app.thumbnail_view.visible.is_empty());
        assert_eq!(
            app.thumbnail_view.visible.len(),
            app.thumbnail_view.foreground
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while app
            .thumbnail_view
            .visible
            .iter()
            .any(|path| !app.thumbnail_view.previews.contains_key(path))
        {
            let event = events
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("held-pointer completion");
            app.handle_app_event(event);
        }
        assert!(context.input(|input| input.pointer.primary_down()));
        let texture = app.thumbnail_view.previews[&app.thumbnail_view.visible[0]]
            .as_ref()
            .expect("valid pixels")
            .0
            .id();
        let output = draw(&mut app, vec![]);
        assert!(context.tessellate(output.shapes, output.pixels_per_point).iter().any(|primitive| matches!(
            &primitive.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture
        )), "newly delivered pixels paint before pointer release");
    }

    #[test]
    fn gallery_policy_keeps_visible_cards_available_during_retained_playback() {
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::gallery_policy_keeps_visible_cards_available_during_retained_playback",
        ) else {
            return;
        };
        let mut app = crate::Application::new(None, |_| {}).expect("app");
        app.recent_files = None;
        let context = crate::fonts::test_context();
        let gallery = app.tabs.gallery().expect("Gallery");
        let path = root.join("owned-audio.wav");
        let audio = app.tabs.open_new(path.clone(), MediaKind::Audio);
        app.path = Some(path);
        app.media_kind = Some(MediaKind::Audio);
        app.state = towavue_core::PlaybackState::Playing;
        let saved = app.take_playback_tab_state();
        app.retained_playback.insert(audio, saved);
        app.tabs.activate(gallery);
        app.path = None;
        app.media_kind = None;
        assert!(app.gallery_active());
        assert!(app.gallery_preparation_policy(&context) == PreparationPolicy::Paused);
        app.gallery_paths = (0..100)
            .map(|index| root.join(format!("card-{index}.png")))
            .collect();
        assert!(app.gallery_preparation_policy(&context) == PreparationPolicy::Visible);
        let draw = |app: &mut crate::Application<_>| {
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(660.0, 400.0),
                    )),
                    ..Default::default()
                },
                |ui| app.draw_gallery(ui, true, &mut vec![]),
            );
        };
        draw(&mut app);
        assert!(
            app.thumbnail_view.foreground > 0
                && app.thumbnail_view.foreground < VISIBLE_PREVIEW_LIMIT
        );
        assert_eq!(
            app.thumbnail_view.visible.len(),
            app.thumbnail_view.foreground,
            "playing background owner allows only visible requests"
        );
        app.prepare_gallery(&context);
        assert!(app.thumbnail_view.warming.is_none());

        app.retained_playback
            .get_mut(&audio)
            .expect("retained")
            .state = towavue_core::PlaybackState::Paused;
        assert!(app.gallery_preparation_policy(&context) == PreparationPolicy::All);
        draw(&mut app);
        assert_eq!(
            app.thumbnail_view.visible.len(),
            VISIBLE_PREVIEW_LIMIT,
            "pause permits bounded prefetch"
        );

        app.retained_playback
            .get_mut(&audio)
            .expect("retained")
            .state = towavue_core::PlaybackState::Loading;
        assert!(app.gallery_preparation_policy(&context) == PreparationPolicy::Visible);
        app.retained_playback
            .get_mut(&audio)
            .expect("metadata-only")
            .prepared_only = true;
        assert!(app.gallery_preparation_policy(&context) == PreparationPolicy::All);
        app.image_loading = true;
        assert!(app.gallery_preparation_policy(&context) == PreparationPolicy::Paused);
        draw(&mut app);
        assert!(
            app.thumbnail_view.visible.is_empty(),
            "original-image demand retires preview requests"
        );

        app.image_loading = false;
        app.palette_open = true;
        assert!(app.gallery_preparation_policy(&context) == PreparationPolicy::Paused);
    }

    #[test]
    fn neighbor_ranks_match_distance_order_without_duplicates() {
        for count in 1_usize..100 {
            for selected in 0..count {
                let expected: Vec<_> = (0..count)
                    .flat_map(|distance| {
                        [
                            selected.checked_sub(distance),
                            (distance != 0 && selected + distance < count)
                                .then_some(selected + distance),
                        ]
                    })
                    .flatten()
                    .collect();
                let actual: Vec<_> = (0..count)
                    .map(|rank| neighbor_index(selected, count, rank))
                    .collect();
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn idle_preparation_warms_beyond_retained_textures_and_resumes_after_pause() {
        warm_folder_trial(
            "thumbnail_view::tests::idle_preparation_warms_beyond_retained_textures_and_resumes_after_pause",
            false,
        );
    }

    #[test]
    #[ignore = "generates 96 large PNGs and checks full-folder thumbnail preparation"]
    fn large_folder_preparation_retains_pixels_without_ui_uploads() {
        warm_folder_trial(
            "thumbnail_view::tests::large_folder_preparation_retains_pixels_without_ui_uploads",
            true,
        );
    }

    fn warm_folder_trial(name: &str, large: bool) {
        use std::os::windows::process::CommandExt;
        let Some(root) = crate::tests::isolated_test_root(name) else {
            return;
        };
        let source_size = if large { (4096, 2304) } else { (32, 24) };
        let source_filter = format!("testsrc2=size={}x{}:rate=30", source_size.0, source_size.1);
        let output = std::process::Command::new(
            PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg"))
                .join("bin/ffmpeg.exe"),
        )
        .creation_flags(0x08000000)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            &source_filter,
            "-frames:v",
            "96",
            "-threads",
            "1",
        ])
        .arg(root.join("image-%03d.png"))
        .output()
        .expect("generate owned PNGs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths: Vec<_> = (1..=96)
            .map(|index| root.join(format!("image-{index:03}.png")))
            .collect();
        let before: Vec<_> = paths
            .iter()
            .map(|path| std::fs::read(path).expect("source bytes"))
            .collect();
        let cache_path = root.join("cache");
        let cache = PreviewCache::new(cache_path.clone()).expect("owned cache");
        let (notify, ready) = std::sync::mpsc::channel();
        let mut app = crate::Application::new_with_preview_cache(
            None,
            move |event| {
                let _ = notify.send(event);
            },
            cache,
        )
        .expect("app");
        app.tabs.open_new(paths[48].clone(), MediaKind::Image);
        app.path = Some(paths[48].clone());
        app.media_kind = Some(MediaKind::Image);
        app.state = towavue_core::PlaybackState::Paused;
        app.folder_snapshot = Some(FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![]),
            folder_path: root.clone(),
            items: paths
                .iter()
                .enumerate()
                .map(|(index, path)| FolderMediaItem {
                    identity: ShellIdentity::new(vec![index as u8]),
                    path: path.clone(),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::now(),
        });
        let context = crate::fonts::test_context();
        app.ui_context = Some(context.clone());
        let preparation_started = std::time::Instant::now();
        let mut longest_handler = Duration::ZERO;
        app.prepare_thumbnail_view(&context);
        let deadline =
            std::time::Instant::now() + Duration::from_secs(if large { 120 } else { 15 });
        let mut advance = |app: &mut crate::Application<_>| {
            let event = ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("preparation completion");
            let started = std::time::Instant::now();
            app.handle_app_event(event);
            longest_handler = longest_handler.max(started.elapsed());
        };
        while app.thumbnail_view.previews.len() < VISIBLE_PREVIEW_LIMIT {
            advance(&mut app);
        }
        let nearest_elapsed = preparation_started.elapsed();
        let retained: Vec<_> = app
            .thumbnail_view
            .previews
            .iter()
            .map(|(path, preview)| (path.clone(), preview.as_ref().expect("prepared PNG").0.id()))
            .collect();
        assert!(app.thumbnail_view.warming.is_some());
        let next = app
            .thumbnail_view
            .preparation
            .as_ref()
            .expect("progress")
            .next;
        for pointer in [false, true] {
            app.palette_open = !pointer;
            let _ = context.run_ui(
                egui::RawInput {
                    events: if pointer {
                        vec![egui::Event::PointerButton {
                            pos: egui::pos2(20.0, 20.0),
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        }]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                |_| {},
            );
            app.prepare_thumbnail_view(&context);
            assert!(app.thumbnail_view.warming.is_none());
            app.thumbnail_view.finish(&context);
            assert_eq!(
                app.thumbnail_view
                    .preparation
                    .as_ref()
                    .expect("paused progress")
                    .next,
                next
            );
            app.palette_open = false;
            let _ = context.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::PointerButton {
                        pos: egui::pos2(20.0, 20.0),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |_| {},
            );
            app.prepare_thumbnail_view(&context);
        }
        let _ = context.tex_manager().write().take_delta();
        while app
            .thumbnail_view
            .preparation
            .as_ref()
            .expect("progress")
            .next
            < paths.len()
            || app.thumbnail_view.warming.is_some()
        {
            advance(&mut app);
        }
        let preparation_elapsed = preparation_started.elapsed();
        assert_eq!(app.thumbnail_view.previews.len(), VISIBLE_PREVIEW_LIMIT);
        let delta = context.tex_manager().write().take_delta();
        assert!(
            delta.set.is_empty() && delta.free.is_empty(),
            "warming neither uploads nor frees UI textures"
        );
        for (path, id) in retained {
            assert_eq!(
                app.thumbnail_view.previews[&path]
                    .as_ref()
                    .expect("retained PNG")
                    .0
                    .id(),
                id
            );
        }
        let generation = app.thumbnail_view.generation;
        app.prepare_thumbnail_view(&context);
        assert_eq!(
            app.thumbnail_view.generation, generation,
            "idle completion must not start another pass"
        );
        // A fresh cache cannot borrow memory: every source must now have a reusable
        // disk thumbnail, not just the last 64 memory entries or UI textures.
        let fresh = PreviewCache::new(cache_path).expect("fresh cache");
        for (path, original) in paths.iter().zip(before) {
            let preview = fresh
                .cached_image(path)
                .expect("cached lookup")
                .expect("durable preview");
            assert_eq!(preview.source_size, source_size);
            assert!(preview.image.width <= 240 && preview.image.height <= 160);
            assert_eq!(std::fs::read(path).expect("unchanged source"), original);
        }
        // The actual foreground entry must cancel preparation before any redraw,
        // not merely rely on a future frame noticing image_loading.
        app.request_image_paths(vec![paths[48].clone()], 0);
        assert!(app.thumbnail_view.warming.is_none() && app.thumbnail_view.visible.is_empty());
        assert_eq!(app.thumbnail_view.previews.len(), VISIBLE_PREVIEW_LIMIT);
        let foreground_started = std::time::Instant::now();
        let original = loop {
            if let Some(result) = app.image_loader.take_completed() {
                break result;
            }
            ready
                .recv_timeout(Duration::from_secs(15))
                .expect("foreground completion");
        };
        assert_eq!(original.generation, app.image_generation);
        assert_eq!(original.images.len(), 1);
        assert_eq!(original.images[0].0, paths[48]);
        let original = original.images[0].1.as_ref().expect("full original");
        assert_eq!(
            (original.frames[0].width, original.frames[0].height),
            source_size
        );
        if large {
            eprintln!(
                "PREVIEW_WARM files=96 source={}x{} nearest_64_ms={:.3} all_96_ms={:.3} max_completion_handler_ms={:.3} foreground_decode_ms={:.3}; warm source files, empty thumbnail cache, pause/resume included; 64 retained UI textures, zero tail uploads/frees; no physical input, GPU presentation, Release-speed or peak-memory claim",
                source_size.0,
                source_size.1,
                nearest_elapsed.as_secs_f64() * 1000.0,
                preparation_elapsed.as_secs_f64() * 1000.0,
                longest_handler.as_secs_f64() * 1000.0,
                foreground_started.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    #[test]
    fn recent_grid_arrow_navigation_reveals_each_row_without_opening_files() {
        let root =
            std::env::temp_dir().join(format!("towavue-recent-keyboard-{}", std::process::id()));
        let paths: Vec<_> = (0..40).map(|i| root.join(format!("{i:02}.png"))).collect();
        for density in [1.0, 1.5, 2.0] {
            for (width, columns) in [(240.0, 1), (420.0, 2)] {
                let mut strip = ThumbnailView::new(
                    PreviewCache::new(root.join("cache")).expect("cache"),
                    || {},
                )
                .expect("worker");
                let context = crate::fonts::test_context();
                context.set_pixels_per_point(density);
                context.enable_accesskit();
                let mut time = 0.0;
                let mut frame = |strip: &mut ThumbnailView, events| {
                    time += 0.1;
                    let mut actions = Vec::new();
                    let mut bounds = Rect::NOTHING;
                    let mut offset = 0.0;
                    let output = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 300.0),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let scroll = egui::ScrollArea::vertical().show_styled(ui, |ui| {
                                strip.show_recent(ui, &paths, 1, true, &mut actions)
                            });
                            bounds = scroll.inner_rect;
                            offset = scroll.state.offset.y;
                        },
                    );
                    assert!(actions.is_empty(), "navigation must not open a file");
                    assert_eq!(strip.visible.len(), 40);
                    (
                        output.platform_output.accesskit_update.expect("tree"),
                        bounds,
                        offset,
                    )
                };
                for _ in 0..3 {
                    frame(&mut strip, vec![]);
                }
                let (tree, _, _) = frame(&mut strip, vec![]);
                let first = tree
                    .nodes
                    .iter()
                    .find(|(_, n)| {
                        n.label() == Some("00.png") && n.role() == egui::accesskit::Role::Button
                    })
                    .expect("first card")
                    .0;
                frame(
                    &mut strip,
                    vec![egui::Event::AccessKitActionRequest(
                        egui::accesskit::ActionRequest {
                            action: egui::accesskit::Action::Focus,
                            target_tree: egui::accesskit::TreeId::ROOT,
                            target_node: first,
                            data: None,
                        },
                    )],
                );
                for (key, rows) in [
                    (egui::Key::ArrowDown, (1..40 / columns).collect::<Vec<_>>()),
                    (egui::Key::ArrowUp, (0..40 / columns - 1).rev().collect()),
                ] {
                    for row in rows {
                        for pressed in [true, false] {
                            frame(
                                &mut strip,
                                vec![egui::Event::Key {
                                    key,
                                    physical_key: None,
                                    pressed,
                                    repeat: false,
                                    modifiers: egui::Modifiers::NONE,
                                }],
                            );
                        }
                        for _ in 0..5 {
                            frame(&mut strip, vec![]);
                        }
                        let (tree, viewport, _) = frame(&mut strip, vec![]);
                        let node = &tree
                            .nodes
                            .iter()
                            .find(|(id, _)| *id == tree.focus)
                            .expect("focused card")
                            .1;
                        assert_eq!(
                            node.label(),
                            Some(format!("{:02}.png", row * columns).as_str()),
                            "width {width}, density {density}, {key:?}"
                        );
                        let bounds = node.bounds().expect("card bounds");
                        let tolerance = f64::from(1.0 / density);
                        assert!(
                            bounds.y0 >= f64::from(viewport.top()) - tolerance
                                && bounds.y1 <= f64::from(viewport.bottom()) + tolerance,
                            "width {width}, density {density}, row {row}: {bounds:?} vs {viewport:?}"
                        );
                    }
                }
                for (key, at_start) in [(egui::Key::PageDown, false), (egui::Key::PageUp, true)] {
                    frame(
                        &mut strip,
                        vec![egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    );
                    for _ in 0..5 {
                        frame(&mut strip, vec![]);
                    }
                    let (tree, viewport, _) = frame(&mut strip, vec![]);
                    let node = &tree
                        .nodes
                        .iter()
                        .find(|(id, _)| *id == tree.focus)
                        .expect("page focus")
                        .1;
                    assert_eq!(node.label() == Some("00.png"), at_start);
                    let bounds = node.bounds().expect("page bounds");
                    assert!(
                        bounds.y0 >= f64::from(viewport.top()) - 1.0
                            && bounds.y1 <= f64::from(viewport.bottom()) + 1.0
                    );
                }
                frame(
                    &mut strip,
                    vec![
                        egui::Event::PointerMoved(egui::pos2(20.0, 20.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -60.0),
                            phase: egui::TouchPhase::Move,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                for _ in 0..8 {
                    frame(&mut strip, vec![]);
                }
                assert!(
                    frame(&mut strip, vec![]).2 > 40.0,
                    "manual scrolling survives unchanged focus"
                );
            }
        }
    }

    #[test]
    fn recent_grid_prepares_all_recent_previews_and_blocks_background_actions() {
        let root = std::env::temp_dir().join(format!("towavue-recent-grid-{}", std::process::id()));
        let mut thumbnail_view =
            ThumbnailView::new(PreviewCache::new(root.clone()).expect("cache"), || {})
                .expect("preview worker");
        let paths: Vec<_> = (0..40)
            .map(|index| root.join(format!("{index:02}-image.png")))
            .collect();
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        let frame = |thumbnail_view: &mut ThumbnailView, enabled, events| {
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(660.0, 260.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    crate::welcome::show(
                        ui,
                        &mut crate::browser_controls::Counts::default(),
                        ("", &mut None),
                        &paths,
                        enabled,
                        None,
                        |ui, _, _, exclusions| {
                            *exclusions = thumbnail_view
                                .show_recent(ui, &paths, 1, enabled, &mut actions)
                                .thumbnails;
                            Vec::new()
                        },
                    );
                },
            );
            (output, actions)
        };
        for _ in 0..3 {
            frame(&mut thumbnail_view, true, vec![]);
        }
        assert_eq!(thumbnail_view.visible, paths);
        let texture = context.load_texture(
            "recent-fixture",
            egui::ColorImage::filled([2, 1], Color32::RED),
            egui::TextureOptions::LINEAR,
        );
        let texture_id = texture.id();
        thumbnail_view
            .previews
            .insert(paths[0].clone(), Ok((texture, None)));
        let (output, actions) = frame(&mut thumbnail_view, true, vec![]);
        assert!(actions.is_empty());
        assert!(output.shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id)
        ));
        let image_bounds = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .expect("image mesh");
        assert!(
            !output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "00-image.png")),
            "Gallery has no filename caption"
        );
        let tree = output
            .platform_output
            .accesskit_update
            .expect("accessible grid");
        let (node_id, node) = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::Button && node.label() == Some("00-image.png")
            })
            .expect("recent button");
        assert_eq!(
            node.description(),
            Some(paths[0].to_string_lossy().as_ref())
        );
        let bounds = node.bounds().expect("card bounds");
        assert!((f64::from(image_bounds.center().x) - (bounds.x0 + bounds.x1) * 0.5).abs() < 1.0);
        assert!((f64::from(image_bounds.center().y) - (bounds.y0 + bounds.y1) * 0.5).abs() < 1.0);
        assert!((image_bounds.size().length() - GALLERY_DIAMETER).abs() < 1.0);
        assert!((image_bounds.width() / image_bounds.height() - 2.0).abs() < 0.001);
        let position = egui::pos2((bounds.x0 + 20.0) as f32, (bounds.y0 + 20.0) as f32);
        for (step, enabled) in [true, false, true].into_iter().enumerate() {
            if step == 2 {
                // egui hit testing uses the previous frame's disabled widget list.
                let (output, actions) = frame(&mut thumbnail_view, true, vec![]);
                assert!(actions.is_empty());
                assert_eq!(
                    output.platform_output.cursor_icon,
                    egui::CursorIcon::Default
                );
            }
            let (output, actions) = frame(
                &mut thumbnail_view,
                enabled,
                vec![egui::Event::PointerMoved(position)],
            );
            assert!(actions.is_empty());
            let mesh = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => Some(mesh),
                    _ => None,
                })
                .expect("covered Gallery retains ready thumbnails");
            assert!(
                mesh.vertices
                    .iter()
                    .all(|vertex| vertex.color == Color32::WHITE),
                "overlay input guards must not dim the Gallery"
            );
            assert_eq!(
                output.platform_output.cursor_icon,
                if enabled {
                    egui::CursorIcon::PointingHand
                } else {
                    egui::CursorIcon::Default
                },
                "recent card step={step}, enabled={enabled}, position={position:?}"
            );
        }
        for modifiers in [
            egui::Modifiers::NONE,
            egui::Modifiers::CTRL,
            egui::Modifiers::ALT,
            egui::Modifiers::CTRL | egui::Modifiers::ALT,
        ] {
            for batched in [false, true] {
                frame(
                    &mut thumbnail_view,
                    true,
                    vec![egui::Event::PointerMoved(position)],
                );
                let click = |pressed| egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                };
                let actions = if batched {
                    frame(&mut thumbnail_view, true, vec![click(true), click(false)]).1
                } else {
                    frame(&mut thumbnail_view, true, vec![click(true)]);
                    frame(&mut thumbnail_view, true, vec![click(false)]).1
                };
                let expected = if modifiers.ctrl || modifiers.alt {
                    UiAction::Recent(crate::menu::RecentAction::Open(
                        paths[0].clone(),
                        towavue_runtime_windows::RecentKind::File,
                        if modifiers.ctrl {
                            crate::menu::OpenTarget::Window
                        } else {
                            crate::menu::OpenTarget::Replace
                        },
                    ))
                } else {
                    UiAction::OpenMedia(paths[0].clone(), true)
                };
                assert!(
                    actions == [expected],
                    "modifiers={modifiers:?}, batched={batched}"
                );
            }
        }
        let event = egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: *node_id,
            data: None,
        });
        let (_, actions) = frame(&mut thumbnail_view, true, vec![event.clone()]);
        assert!(actions == [UiAction::OpenMedia(paths[0].clone(), true)]);
        let (_, actions) = frame(&mut thumbnail_view, false, vec![event]);
        assert!(actions.is_empty());
        assert_eq!(thumbnail_view.visible, paths);
        assert!(thumbnail_view.previews.contains_key(&paths[0]));
        drop(thumbnail_view);
        std::fs::remove_dir(root).expect("remove empty owned cache");
    }

    #[test]
    fn gallery_overlays_keep_ready_thumbnail_geometry_color_and_requests() {
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::gallery_overlays_keep_ready_thumbnail_geometry_color_and_requests",
        ) else {
            return;
        };
        for density in [1.0, 1.25, 2.0] {
            let mut app = crate::Application::new(None, |_| {}).expect("app");
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.set_pixels_per_point(density);
            context.global_style_mut(crate::chrome::style);
            app.ui_context = Some(context.clone());
            let path = root.join("gallery-overlay.png");
            app.gallery_paths.push(path.clone());
            let size = egui::vec2(640.0, 480.0);
            for _ in 0..3 {
                crate::audio_export::tests::frame(&mut app, size, vec![]);
            }
            let texture = context.load_texture(
                "gallery-overlay-fixture",
                egui::ColorImage::filled([2, 1], Color32::RED),
                egui::TextureOptions::LINEAR,
            );
            let texture_id = texture.id();
            app.thumbnail_view
                .previews
                .insert(path.clone(), Ok((texture, None)));
            let generation = app.thumbnail_view.generation;
            let mut bounds = None;
            for overlay in (0..4).filter(|&overlay| overlay != 2) {
                app.palette_open = overlay == 1;
                for _ in 0..3 {
                    if overlay == 3 {
                        // No real menu widget keeps this synthetic popup open between frames.
                        egui::Popup::open_id(&context, egui::Id::new("gallery-overlay-menu"));
                    }
                    let output = crate::audio_export::tests::frame(&mut app, size, vec![]);
                    let mesh = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => Some(mesh),
                            _ => None,
                        })
                        .expect("covered Gallery still paints the prepared texture");
                    assert!(
                        mesh.vertices
                            .iter()
                            .all(|vertex| vertex.color == Color32::WHITE)
                    );
                    assert_eq!(
                        *bounds.get_or_insert(mesh.calc_bounds()),
                        mesh.calc_bounds()
                    );
                    assert_eq!(
                        app.thumbnail_view.generation,
                        generation.wrapping_add(u64::from(overlay != 0)),
                        "pause once without repeatedly resubmitting work"
                    );
                    if overlay == 0 {
                        assert_eq!(app.thumbnail_view.visible, std::slice::from_ref(&path));
                    } else {
                        assert!(
                            app.thumbnail_view.visible.is_empty(),
                            "overlays pause requests without freeing pixels"
                        );
                    }
                    let tree = output.platform_output.accesskit_update.expect("tree");
                    let card = tree
                        .nodes
                        .iter()
                        .find(|(_, node)| {
                            node.role() == egui::accesskit::Role::Button
                                && node.label() == Some("gallery-overlay.png")
                        })
                        .expect("card remains in accessibility tree");
                    assert_eq!(card.1.is_disabled(), overlay == 2, "overlay {overlay}");
                    assert!(app.tabs.tabs().is_empty() && app.path.is_none());
                }
                app.palette_open = false;

                egui::Popup::close_all(&context);
            }
        }
    }

    #[test]
    fn recent_grid_preparation_is_bounded_unique_and_visible_first() {
        let root =
            std::env::temp_dir().join(format!("towavue-recent-limit-{}", std::process::id()));
        let mut strip = ThumbnailView::new(PreviewCache::new(root.clone()).expect("cache"), || {})
            .expect("worker");
        let mut paths: Vec<_> = (0..100)
            .map(|index| root.join(format!("{index:03}.png")))
            .collect();
        paths.insert(0, root.join("unsupported.txt"));
        paths.push(paths[0].clone());
        // Keep duplicates away from the final viewport so its first supported
        // card is distinguishable from newest-first speculative preparation.
        paths.splice(20..20, paths[1..3].to_vec());
        let context = crate::fonts::test_context();
        let mut offset = 0.0;
        for _ in 0..3 {
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(660.0, 260.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let scroll = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(offset)
                        .show_styled(ui, |ui| strip.show_recent(ui, &paths, 1, true, &mut vec![]));
                    offset = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
                },
            );
        }
        assert_eq!(strip.visible.len(), VISIBLE_PREVIEW_LIMIT);
        let unique: std::collections::HashSet<_> = strip.visible.iter().collect();
        assert_eq!(unique.len(), strip.visible.len());
        assert!(
            !strip.visible.contains(&paths[0]),
            "unsupported entries are skipped"
        );
        assert!(
            paths[90..].contains(&strip.visible[0]),
            "visible bottom rows precede offscreen preparation: {:?}",
            strip.visible[0]
        );
        assert!(
            strip.visible.contains(&paths[3]),
            "prepare earlier offscreen entries too"
        );
        drop(strip);
        std::fs::remove_dir(root).expect("remove empty owned cache");
    }

    #[test]
    fn large_recent_grid_virtualizes_top_middle_and_last_rows() {
        let root =
            std::env::temp_dir().join(format!("towavue-recent-archive-{}", std::process::id()));
        let paths: Vec<_> = (0..10_000)
            .map(|index| root.join(format!("{index:05}.png")))
            .collect();
        let mut strip = ThumbnailView::new(PreviewCache::new(root.clone()).expect("cache"), || {})
            .expect("worker");
        for density in [1.0, 1.5, 2.0] {
            for width in [240.0, 660.0] {
                let context = crate::fonts::test_context();
                context.enable_accesskit();
                let mut max_offset = 0.0;
                for fraction in [0.0, 0.5, 1.0] {
                    let mut first = None;
                    let mut last = None;
                    for _ in 0..3 {
                        let mut grid = None;
                        let output = context.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(width, 400.0),
                                )),
                                // Supply native DPI from the first frame. Changing egui
                                // zoom before any frame rescales its default 10k viewport
                                // and deliberately replaces this frame's screen rectangle.
                                viewports: [(
                                    egui::ViewportId::ROOT,
                                    egui::ViewportInfo {
                                        native_pixels_per_point: Some(density),
                                        ..Default::default()
                                    },
                                )]
                                .into_iter()
                                .collect(),
                                ..Default::default()
                            },
                            |ui| {
                                let scroll = egui::ScrollArea::vertical()
                                    .vertical_scroll_offset(max_offset * fraction)
                                    .show_styled(ui, |ui| {
                                        grid = Some(strip.show_recent(
                                            ui,
                                            &paths,
                                            1,
                                            true,
                                            &mut vec![],
                                        ));
                                    });
                                max_offset =
                                    (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
                            },
                        );
                        let grid = grid.expect("grid");
                        assert_eq!(grid.offset(0), 0.0);
                        assert!(
                            grid.offset(9999) > max_offset - 400.0,
                            "last row matches the scroll extent at {width}/{density}: {} vs {max_offset}",
                            grid.offset(9999)
                        );
                        let tree = output.platform_output.accesskit_update.expect("tree");
                        let mut cards: Vec<_> = tree
                            .nodes
                            .iter()
                            .filter_map(|(_, node)| {
                                (node.role() == egui::accesskit::Role::Button)
                                    .then(|| node.label())
                                    .flatten()
                            })
                            .collect();
                        cards.sort_unstable();
                        assert!(
                            (1..=32).contains(&cards.len()),
                            "widget bound at {width}/{density}/{fraction}: {}",
                            cards.len()
                        );
                        first = cards.first().map(|name| name.to_string());
                        last = cards.last().map(|name| name.to_string());
                        assert_eq!(strip.visible.len(), VISIBLE_PREVIEW_LIMIT);
                    }
                    if fraction == 0.0 {
                        assert_eq!(first.as_deref(), Some("00000.png"));
                    } else if fraction == 1.0 {
                        assert_eq!(last.as_deref(), Some("09999.png"));
                        assert!(
                            strip.visible[0]
                                .file_name()
                                .expect("name")
                                .to_string_lossy()
                                .starts_with("099")
                        );
                    } else {
                        let first = first.expect("middle row");
                        let index: usize = first.trim_end_matches(".png").parse().expect("index");
                        assert!(
                            (4900..5100).contains(&index),
                            "middle at {width}/{density}: {first}"
                        );
                    }
                }
            }
        }
        drop(strip);
        std::fs::remove_dir(root).expect("remove empty owned cache");
    }

    fn bitmap_paths(root: &Path, count: usize) -> Vec<PathBuf> {
        let paths: Vec<_> = (0..count)
            .map(|index| root.join(format!("{index:02}.bmp")))
            .collect();
        let mut bitmap = vec![0_u8; 62];
        bitmap[..2].copy_from_slice(b"BM");
        bitmap[2..6].copy_from_slice(&62_u32.to_le_bytes());
        bitmap[10..14].copy_from_slice(&54_u32.to_le_bytes());
        bitmap[14..18].copy_from_slice(&40_u32.to_le_bytes());
        bitmap[18..22].copy_from_slice(&2_u32.to_le_bytes());
        bitmap[22..26].copy_from_slice(&1_u32.to_le_bytes());
        bitmap[26..28].copy_from_slice(&1_u16.to_le_bytes());
        bitmap[28..30].copy_from_slice(&24_u16.to_le_bytes());
        bitmap[34..38].copy_from_slice(&8_u32.to_le_bytes());
        for (index, path) in paths.iter().enumerate() {
            bitmap[54..].copy_from_slice(&[12, 34, index as u8, 12, 34, index as u8, 0, 0]);
            std::fs::write(path, &bitmap).expect("owned bitmap");
        }
        paths
    }

    #[test]
    fn large_visible_sets_drain_multiple_batches_and_cancel_obsolete_rows() {
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::large_visible_sets_drain_multiple_batches_and_cancel_obsolete_rows",
        ) else {
            return;
        };
        let paths = bitmap_paths(&root, VISIBLE_PREVIEW_LIMIT * 2 + 5);
        let context = crate::fonts::test_context();
        let mut strip =
            ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                .expect("strip");
        let request = |paths: &[PathBuf]| {
            paths
                .iter()
                .map(|path| (path.clone(), MediaKind::Image))
                .collect()
        };
        strip.set_visible(request(&paths));
        strip.set_visible(request(&paths[1..]));
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while strip.previews.len() < paths.len() - 1 {
            assert!(
                std::time::Instant::now() < deadline,
                "only {} previews",
                strip.previews.len()
            );
            if !strip.finish(&context) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        assert!(!strip.previews.contains_key(&paths[0]));
        assert!(paths[1..].iter().all(|path| strip.previews[path].is_ok()));
        assert!(strip.loader.is_idle());
    }

    #[test]
    fn gallery_pixels_survive_media_tabs_prefetch_and_revalidate_on_return() {
        use crate::audio_export::tests::frame;
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::gallery_pixels_survive_media_tabs_prefetch_and_revalidate_on_return",
        ) else {
            return;
        };
        let (sent, events) = std::sync::mpsc::channel();
        let mut app = crate::Application::new(None, move |event| {
            let _ = sent.send(event);
        })
        .expect("app");
        app.recent_files = None;
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(crate::chrome::style);
        app.ui_context = Some(context.clone());
        let gallery_root = root.join("gallery");
        let media_root = root.join("media");
        std::fs::create_dir_all(&gallery_root).expect("gallery directory");
        std::fs::create_dir_all(&media_root).expect("media directory");
        let paths = bitmap_paths(&gallery_root, 100);
        let media = bitmap_paths(&media_root, 100);
        app.gallery_paths = paths.clone();
        let gallery = app.tabs.gallery().expect("Gallery tab");
        let size = egui::vec2(660.0, 400.0);
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let wait = |app: &mut crate::Application<_>| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while app.thumbnail_view.visible.iter().any(|path| {
                !app.thumbnail_view.previews.contains_key(path)
                    || app.thumbnail_view.refreshing.contains(path)
            }) {
                let event = events
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .expect("preview completion");
                if matches!(event, crate::AppEvent::ThumbnailViewReady) {
                    app.handle_app_event(event);
                }
            }
            assert_retention_budget(&app.thumbnail_view);
        };
        wait(&mut app);
        let retained: Vec<_> = app
            .thumbnail_view
            .gallery_viewport
            .iter()
            .map(|path| {
                (
                    path.clone(),
                    app.thumbnail_view.previews[path]
                        .as_ref()
                        .expect("Gallery pixels")
                        .0
                        .id(),
                )
            })
            .collect();
        assert!(!retained.is_empty());
        let image = crate::tab_transfer::tests::install(
            &mut app,
            media[0].clone(),
            crate::tab_transfer::tests::decoded(false),
        );
        app.pending_folder = None;
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![]),
            folder_path: media_root,
            items: media
                .iter()
                .enumerate()
                .map(|(index, path)| FolderMediaItem {
                    identity: ShellIdentity::new(vec![index as u8]),
                    path: path.clone(),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::NaturalNameFallback,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        app.apply_folder_snapshot(snapshot);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !app.image_loader.is_idle() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        app.prepare_thumbnail_view(&context);
        assert_eq!(
            app.thumbnail_view.visible.first(),
            Some(&media[0]),
            "current media leads requests"
        );
        wait(&mut app);
        for (path, id) in &retained {
            assert_eq!(
                app.thumbnail_view.previews[path]
                    .as_ref()
                    .expect("protected Gallery")
                    .0
                    .id(),
                *id
            );
        }
        app.state = towavue_core::PlaybackState::Playing;
        app.prepare_thumbnail_view(&context);
        assert!(app.thumbnail_view.visible.is_empty() && app.thumbnail_view.warming.is_none());
        app.state = towavue_core::PlaybackState::Paused;
        app.activate_tab(gallery);
        let output = frame(&mut app, size, vec![]);
        for (path, id) in &retained {
            assert_eq!(
                app.thumbnail_view.previews[path]
                    .as_ref()
                    .expect("immediate return")
                    .0
                    .id(),
                *id
            );
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Mesh(mesh) if mesh.texture_id == *id)));
        }
        wait(&mut app);
        let source = retained[0].0.clone();
        let previous = app.thumbnail_view.previews[&source]
            .as_ref()
            .expect("validated")
            .0
            .id();
        app.activate_tab(image);
        let mut bytes = std::fs::read(&source).expect("owned bitmap");
        bytes[56] = 255;
        bytes[59] = 255;
        let modified = std::fs::metadata(&source)
            .expect("metadata")
            .modified()
            .expect("mtime");
        std::fs::write(&source, bytes).expect("external change");
        std::fs::File::options()
            .write(true)
            .open(&source)
            .expect("file")
            .set_times(std::fs::FileTimes::new().set_modified(modified + Duration::from_secs(2)))
            .expect("new stamp");
        app.activate_tab(gallery);
        let output = frame(&mut app, size, vec![]);
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if mesh.texture_id == previous)),
            "old pixels stay visible during revalidation"
        );
        wait(&mut app);
        let replacement = app.thumbnail_view.previews[&source]
            .as_ref()
            .expect("new source")
            .0
            .id();
        let output = frame(&mut app, size, vec![]);
        let pixels = &output
            .textures_delta
            .set
            .iter()
            .find(|(id, _)| *id == replacement)
            .expect("new pixels uploaded")
            .1
            .image;
        let egui::ImageData::Color(pixels) = pixels;
        assert!(
            pixels
                .pixels
                .iter()
                .all(|pixel| *pixel == Color32::from_rgb(255, 34, 12))
        );
        app.thumbnail_view.clear_previews();
        assert!(
            app.thumbnail_view.previews.is_empty()
                && app.thumbnail_view.gallery_viewport.is_empty(),
            "graphics recovery and source publication can still invalidate all previews"
        );
    }

    #[test]
    fn gallery_scrolling_retains_recent_pixels_before_prefetch_and_survives_suspension() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "towavue-gallery-retention-{}-{unique}",
            std::process::id()
        ));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        let paths = bitmap_paths(&root, 100);
        let (sent, ready) = std::sync::mpsc::channel();
        let mut strip = ThumbnailView::new(cache, move || {
            let _ = sent.send(());
        })
        .expect("worker");
        let context = crate::fonts::test_context();
        let frame = |strip: &mut ThumbnailView, offset| {
            let mut bottom = 0.0;
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(660.0, 260.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let scroll = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(offset)
                        .show_styled(ui, |ui| strip.show_recent(ui, &paths, 1, true, &mut vec![]));
                    bottom = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
                },
            );
            (output, bottom)
        };
        let finish = |strip: &mut ThumbnailView| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while strip
                .visible
                .iter()
                .any(|path| !strip.previews.contains_key(path))
            {
                ready
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .expect("previews");
                strip.finish(&context);
            }
            assert!(strip.previews.values().all(Result::is_ok));
            assert_retention_budget(strip);
        };
        for _ in 0..3 {
            frame(&mut strip, 0.0);
        }
        finish(&mut strip);
        assert_eq!(strip.previews.len(), VISIBLE_PREVIEW_LIMIT);
        let original = strip.previews[&paths[0]].as_ref().expect("first").0.id();
        let bottom = frame(&mut strip, 0.0).1;
        for _ in 0..3 {
            frame(&mut strip, bottom);
        }
        finish(&mut strip);
        assert!(
            strip.previews.contains_key(paths.last().expect("last")),
            "visible tail loads before prefetch"
        );
        assert_eq!(
            strip.previews[&paths[0]]
                .as_ref()
                .expect("retained first")
                .0
                .id(),
            original
        );
        let generation = strip.generation;
        for _ in 0..20 {
            frame(&mut strip, bottom);
        }
        assert_eq!(
            strip.generation, generation,
            "idle frames do not restart requests"
        );
        strip.pause_preparation();
        let output = frame(&mut strip, 0.0).0;
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if mesh.texture_id == original)),
            "return reuses original GPU pixels immediately"
        );
        assert_eq!(
            strip.previews[&paths[0]]
                .as_ref()
                .expect("first after pause")
                .0
                .id(),
            original
        );
        assert_retention_budget(&strip);
        strip.quiesce_previews();
        assert!(strip.refreshing.contains(&paths[0]));
        let generation = strip.generation;
        let output = frame(&mut strip, 0.0).0;
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if mesh.texture_id == original)),
            "publication retains pixels until revalidation completes"
        );
        assert_ne!(
            strip.generation, generation,
            "Gallery revalidates without a folder snapshot"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while strip.refreshing.contains(&paths[0]) {
            ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("revalidated preview notification");
            strip.finish(&context);
        }
        assert_ne!(
            strip.previews[&paths[0]]
                .as_ref()
                .expect("revalidated first")
                .0
                .id(),
            original
        );
        drop(strip);
        std::fs::remove_dir_all(root).expect("remove owned fixtures");
    }

    #[test]
    fn recent_grid_has_offscreen_textures_ready_before_scrolling() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "towavue-recent-preparation-{}-{unique}",
            std::process::id()
        ));
        let cache = PreviewCache::new(root.join("cache")).expect("owned cache");
        let paths = bitmap_paths(&root, 40);
        let (notify, ready) = std::sync::mpsc::channel();
        let mut strip = ThumbnailView::new(cache, move || {
            let _ = notify.send(());
        })
        .expect("worker");
        let context = crate::fonts::test_context();
        let frame = |strip: &mut ThumbnailView, offset| {
            let mut max_scroll = 0.0;
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(660.0, 260.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let scroll = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(offset)
                        .show_styled(ui, |ui| strip.show_recent(ui, &paths, 1, true, &mut vec![]));
                    max_scroll = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
                },
            );
            (output, max_scroll)
        };
        for _ in 0..3 {
            frame(&mut strip, 0.0);
        }
        assert_eq!(strip.visible.len(), paths.len(), "prepare offscreen rows");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while strip.previews.len() != paths.len() {
            ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("all recent previews complete without scrolling");
            strip.finish(&context);
        }
        for path in &paths {
            assert!(strip.previews[path].is_ok(), "{}", path.display());
        }
        let texture = &strip.previews[paths.last().expect("last path")]
            .as_ref()
            .expect("offscreen texture")
            .0;
        let texture_id = texture.id();
        let contains_texture = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id)
            })
        };
        let (before, max_scroll) = frame(&mut strip, 0.0);
        assert!(!contains_texture(&before));
        assert!(contains_texture(&frame(&mut strip, max_scroll).0));
        assert_eq!(
            strip.previews.len(),
            paths.len(),
            "retain prepared textures"
        );
        // The final texture can be drawn while the serial worker is publishing
        // its remaining cache records. Wait for its next job before cleanup.
        let barrier = strip
            .loader
            .request_warming(paths[0].clone(), MediaKind::Image);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let warmed = loop {
            if let Some(warmed) = strip.loader.take_warmed() {
                break warmed;
            }
            ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("publication barrier");
        };
        assert_eq!(warmed.generation, barrier);
        assert!(warmed.result.is_ok());
        drop(strip);
        std::fs::remove_dir_all(root).expect("remove owned fixtures and cache");
    }

    #[test]
    fn preview_completions_redraw_only_displayed_consumers() {
        use std::sync::Arc;
        use winit::application::ApplicationHandler;
        use winit::event::WindowEvent;
        use winit::event_loop::{ActiveEventLoop, EventLoop};
        use winit::platform::pump_events::EventLoopExtPumpEvents;
        use winit::platform::windows::EventLoopBuilderExtWindows;
        use winit::window::{Window, WindowId};

        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::preview_completions_redraw_only_displayed_consumers",
        ) else {
            return;
        };
        #[derive(Default)]
        struct Redraws {
            window: Option<Arc<Window>>,
            count: usize,
        }
        impl ApplicationHandler for Redraws {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                if self.window.is_none() {
                    self.window = Some(Arc::new(
                        event_loop
                            .create_window(
                                Window::default_attributes()
                                    .with_active(false)
                                    .with_inner_size(winit::dpi::PhysicalSize::new(64, 64))
                                    .with_position(winit::dpi::PhysicalPosition::new(
                                        -32000, -32000,
                                    )),
                            )
                            .expect("offscreen redraw control"),
                    ));
                }
            }

            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
                self.count += usize::from(matches!(event, WindowEvent::RedrawRequested));
            }
        }
        let mut event_loop = EventLoop::builder()
            .with_any_thread(true)
            .build()
            .expect("isolated event loop");
        let mut redraws = Redraws::default();
        event_loop.pump_app_events(Some(Duration::ZERO), &mut redraws);
        let window = redraws.window.as_ref().expect("window").clone();
        let mut pump = |redraws: &mut Redraws| {
            for _ in 0..3 {
                event_loop.pump_app_events(Some(Duration::from_millis(20)), redraws);
            }
            std::mem::take(&mut redraws.count)
        };
        pump(&mut redraws);
        window.request_redraw();
        assert!(pump(&mut redraws) > 0, "native redraw delivery control");

        let (notify, ready) = std::sync::mpsc::channel();
        let mut app = crate::Application::new(None, move |event| {
            let _ = notify.send(event);
        })
        .expect("app");
        let path = bitmap_paths(&root, 1).remove(0);
        let context = crate::fonts::test_context();
        app.ui_context = Some(context.clone());
        app.window = Some(window);
        app.state = towavue_core::PlaybackState::Paused;
        app.media_kind = Some(MediaKind::Image);
        for missing in [false, true] {
            let requested = if missing {
                root.join("missing.bmp")
            } else {
                path.clone()
            };
            app.folder_snapshot = Some(FolderSnapshot {
                folder_identity: ShellIdentity::new(vec![]),
                folder_path: root.clone(),
                items: vec![FolderMediaItem {
                    identity: ShellIdentity::new(vec![0]),
                    path: requested.clone(),
                    kind: MediaKind::Image,
                }],
                sort_columns: vec![],
                source: FolderSnapshotSource::LiveExplorerView,
                generation: 1,
                captured_at: SystemTime::now(),
            });
            for consumer in 0..4 {
                app.path = (consumer != 3).then(|| requested.clone());
                app.thumbnail_view_open = consumer == 1;
                app.image_seek_preview_active = consumer == 2;
                app.thumbnail_view.clear();
                for _ in ready.try_iter() {}
                app.thumbnail_view
                    .set_visible(vec![(requested.clone(), MediaKind::Image)]);
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while !app.thumbnail_view.previews.contains_key(&requested) {
                    let event = ready
                        .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                        .expect("real preview completion");
                    app.handle_app_event(event);
                }
                assert_eq!(app.thumbnail_view.previews[&requested].is_err(), missing);
                let count = pump(&mut redraws);
                if consumer == 0 {
                    assert_eq!(count, 0, "closed preparation needs no native redraw");
                } else {
                    assert!(count > 0, "displayed consumer {consumer} updates");
                }
                app.handle_app_event(crate::AppEvent::ThumbnailViewReady);
                assert_eq!(
                    pump(&mut redraws),
                    0,
                    "drained notification needs no redraw"
                );
            }
        }
        app.thumbnail_view.clear();
        app.handle_app_event(crate::AppEvent::ThumbnailViewReady);
        assert_eq!(
            pump(&mut redraws),
            0,
            "cancelled notification needs no redraw"
        );

        // Original-image workers use the same wakeup when their final lease retires.
        // An empty completion queue must still start eligible closed preparation.
        let snapshot = app.folder_snapshot.as_mut().expect("folder");
        snapshot.items[0].path = path.clone();
        app.path = Some(path.clone());
        app.thumbnail_view_open = false;
        app.image_seek_preview_active = false;
        app.palette_open = true;
        app.handle_app_event(crate::AppEvent::ThumbnailViewReady);
        assert!(app.thumbnail_view.visible.is_empty(), "overlay defers work");
        app.palette_open = false;
        app.handle_app_event(crate::AppEvent::ThumbnailViewReady);
        assert_eq!(app.thumbnail_view.visible, vec![path.clone()]);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !app.thumbnail_view.previews.contains_key(&path) {
            let event = ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("idle wakeup starts preparation without a draw");
            app.handle_app_event(event);
        }
        assert!(app.thumbnail_view.previews[&path].is_ok());
        assert_eq!(pump(&mut redraws), 0, "idle preparation does not render");
    }

    #[test]
    fn closed_thumbnail_view_prepares_neighbors_and_reuses_them_on_first_open() {
        let Some(root) = crate::tests::isolated_test_root(
            "thumbnail_view::tests::closed_thumbnail_view_prepares_neighbors_and_reuses_them_on_first_open",
        ) else {
            return;
        };
        let (notify, ready) = std::sync::mpsc::channel();
        let mut app = crate::Application::new(None, move |event| {
            let _ = notify.send(event);
        })
        .expect("app");
        let paths = bitmap_paths(&root, 80);
        let current = paths[40].clone();
        app.tabs.open_new(current.clone(), MediaKind::Image);
        app.path = Some(current.clone());
        app.media_kind = Some(MediaKind::Image);
        app.state = towavue_core::PlaybackState::Paused;
        app.folder_snapshot = Some(FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![]),
            folder_path: root.clone(),
            items: paths
                .iter()
                .enumerate()
                .map(|(index, path)| FolderMediaItem {
                    identity: ShellIdentity::new(vec![index as u8]),
                    path: path.clone(),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::now(),
        });
        let context = crate::fonts::test_context();
        app.ui_context = Some(context.clone());
        let draw = |app: &mut crate::Application<_>| {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 576.0),
                    )),
                    ..Default::default()
                },
                |ui| app.draw_ui(ui, &mut vec![]),
            )
        };
        draw(&mut app);
        assert!(!app.thumbnail_view_open);
        assert_eq!(app.thumbnail_view.visible.len(), VISIBLE_PREVIEW_LIMIT);
        assert_eq!(
            &app.thumbnail_view.visible[..5],
            &[
                paths[40].clone(),
                paths[39].clone(),
                paths[41].clone(),
                paths[38].clone(),
                paths[42].clone()
            ]
        );
        let generation = app.thumbnail_view.generation;
        draw(&mut app);
        assert_eq!(
            app.thumbnail_view.generation, generation,
            "idle draws do not restart preparation"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while app.thumbnail_view.previews.len() != VISIBLE_PREVIEW_LIMIT {
            ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("previews finish without opening the strip");
            app.thumbnail_view.finish(&context);
        }
        let texture_id = app.thumbnail_view.previews[&current]
            .as_ref()
            .expect("prepared current")
            .0
            .id();
        // Publish the initial allocations before measuring redundant uploads.
        draw(&mut app);
        let prepared: Vec<_> = app
            .thumbnail_view
            .previews
            .iter()
            .map(|(path, preview)| {
                (
                    path.clone(),
                    preview.as_ref().expect("prepared bitmap").0.id(),
                )
            })
            .collect();
        for count in [1, 3, 9] {
            app.thumbnail_view.set_visible(
                paths[40..40 + count]
                    .iter()
                    .map(|path| (path.clone(), MediaKind::Image))
                    .collect(),
            );
            assert_eq!(
                app.thumbnail_view.previews.len(),
                prepared.len(),
                "a smaller strip or seek preview retains bounded prepared neighbors"
            );
            let resumed = draw(&mut app);
            for (path, id) in &prepared {
                assert_eq!(
                    app.thumbnail_view.previews[path]
                        .as_ref()
                        .expect("retained preview")
                        .0
                        .id(),
                    *id
                );
                assert!(
                    !resumed
                        .textures_delta
                        .set
                        .iter()
                        .any(|(uploaded, _)| uploaded == id),
                    "returning to idle preparation does not reupload neighbors"
                );
            }
        }
        for blocked in (0..5).filter(|&blocked| blocked != 1) {
            app.palette_open = blocked == 0;
            app.pending_guard = (blocked == 2).then_some(crate::GuardedAction::Exit);
            if blocked == 3 {
                egui::Popup::open_id(&context, "preparation-test-menu".into());
            }
            if blocked == 4 {
                let _ = context.run_ui(
                    egui::RawInput {
                        hovered_files: vec![egui::HoveredFile::default()],
                        ..Default::default()
                    },
                    |_| {},
                );
            }
            app.prepare_thumbnail_view(&context);
            assert!(
                app.thumbnail_view.visible.is_empty(),
                "overlay pauses new work"
            );
            assert_eq!(
                app.thumbnail_view.previews.len(),
                prepared.len(),
                "overlay retains prepared textures"
            );
            let paused = app.thumbnail_view.generation;
            app.prepare_thumbnail_view(&context);
            assert_eq!(
                app.thumbnail_view.generation, paused,
                "idle overlay does not cancel repeatedly"
            );
            app.palette_open = false;

            app.pending_guard = None;
            egui::Popup::close_all(&context);
            let resumed = draw(&mut app);
            assert_eq!(app.thumbnail_view.visible.len(), VISIBLE_PREVIEW_LIMIT);
            for (path, id) in &prepared {
                assert_eq!(
                    app.thumbnail_view.previews[path]
                        .as_ref()
                        .expect("retained preview")
                        .0
                        .id(),
                    *id
                );
                assert!(
                    !resumed
                        .textures_delta
                        .set
                        .iter()
                        .any(|(uploaded, _)| uploaded == id),
                    "resuming does not upload retained pixels"
                );
            }
        }
        app.thumbnail_view.set_visible(
            paths[..VISIBLE_PREVIEW_LIMIT]
                .iter()
                .map(|path| (path.clone(), MediaKind::Image))
                .collect(),
        );
        assert_eq!(
            app.thumbnail_view.preview_order[..VISIBLE_PREVIEW_LIMIT],
            paths[..VISIBLE_PREVIEW_LIMIT]
        );
        assert!(
            app.thumbnail_view.previews.contains_key(&current),
            "new visible requests retain ready neighbors within the byte budget"
        );
        for return_to_neighbors in [false, true] {
            if return_to_neighbors {
                draw(&mut app);
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while app
                .thumbnail_view
                .visible
                .iter()
                .any(|path| !app.thumbnail_view.previews.contains_key(path))
            {
                ready
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .expect("new working set finishes");
                app.thumbnail_view.finish(&context);
                assert_retention_budget(&app.thumbnail_view);
            }
            assert_eq!(
                app.thumbnail_view.previews[&current]
                    .as_ref()
                    .expect("retained current")
                    .0
                    .id(),
                texture_id
            );
        }
        let retained_count = app.thumbnail_view.previews.len();
        app.pending_folder = Some((1, crate::FolderIntent::Refresh(current.clone())));
        app.prepare_thumbnail_view(&context);
        assert!(
            app.thumbnail_view.visible.is_empty(),
            "refresh pauses background work"
        );
        assert_eq!(app.thumbnail_view.previews.len(), retained_count);
        let paused_generation = app.thumbnail_view.generation;
        app.prepare_thumbnail_view(&context);
        assert_eq!(
            app.thumbnail_view.generation, paused_generation,
            "no cancellation churn"
        );
        app.pending_folder = None;
        app.apply_folder_snapshot(app.folder_snapshot.clone().expect("same listing"));
        assert_eq!(
            app.thumbnail_view.previews.len(),
            retained_count,
            "a refresh completing while closed must retain ready previews"
        );
        assert_eq!(
            app.thumbnail_view.refreshing.len(),
            retained_count,
            "retained previews still require source validation"
        );
        app.thumbnail_view_open = true;
        let output = draw(&mut app);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id)));
        assert!(!app.thumbnail_view.refreshing.is_empty());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while app
            .thumbnail_view
            .visible
            .iter()
            .any(|path| app.thumbnail_view.refreshing.contains(path))
        {
            ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("deferred source validation resumes on opening");
            app.thumbnail_view.finish(&context);
        }
        let mut retained: Vec<_> = app
            .thumbnail_view
            .visible
            .iter()
            .map(|path| {
                (
                    path.clone(),
                    app.thumbnail_view.previews[path]
                        .as_ref()
                        .expect("prepared")
                        .0
                        .id(),
                )
            })
            .collect();
        let removed = retained
            .iter()
            .find(|(path, _)| path != &current)
            .expect("neighbor")
            .0
            .clone();
        let mut bitmap = std::fs::read(&current).expect("owned bitmap");
        bitmap[56] = 255;
        bitmap[59] = 255;
        let modified = std::fs::metadata(&current)
            .expect("metadata")
            .modified()
            .expect("mtime");
        std::fs::write(&current, bitmap).expect("change owned pixels");
        std::fs::File::options()
            .write(true)
            .open(&current)
            .expect("owned file")
            .set_times(std::fs::FileTimes::new().set_modified(modified + Duration::from_secs(2)))
            .expect("distinct source stamp");
        std::fs::remove_file(&removed).expect("remove owned neighbor");
        let snapshot = app.folder_snapshot.clone().expect("snapshot");
        app.apply_folder_snapshot(snapshot);
        for (path, id) in &retained {
            assert_eq!(
                app.thumbnail_view.previews[path]
                    .as_ref()
                    .expect("held preview")
                    .0
                    .id(),
                *id
            );
        }
        // Pausing and then changing the viewport must resume source revalidation.
        app.thumbnail_view.pause_preparation();
        assert!(app.thumbnail_view.visible.is_empty());
        assert!(!app.thumbnail_view.refreshing.is_empty());
        let (offscreen, _) = retained.pop().expect("last visible neighbor");
        app.thumbnail_view.set_visible(
            retained
                .iter()
                .map(|(path, _)| (path.clone(), MediaKind::Image))
                .collect(),
        );
        assert!(app.thumbnail_view.previews.contains_key(&offscreen));
        assert!(
            app.thumbnail_view.refreshing.contains(&offscreen),
            "offscreen revalidation is deferred until use"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while retained.iter().any(|(path, id)| {
            app.thumbnail_view.previews[path]
                .as_ref()
                .is_ok_and(|preview| preview.0.id() == *id)
        }) {
            ready
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("refreshed previews finish");
            app.thumbnail_view.finish(&context);
            assert_retention_budget(&app.thumbnail_view);
            assert!(
                retained
                    .iter()
                    .all(|(path, _)| app.thumbnail_view.previews.contains_key(path)),
                "no empty slots while refreshing"
            );
        }
        assert!(
            app.thumbnail_view.previews[&removed].is_err(),
            "missing source replaces stale preview"
        );
        assert!(
            retained
                .iter()
                .all(|(path, _)| !app.thumbnail_view.refreshing.contains(path))
        );
        assert!(app.thumbnail_view.refreshing.contains(&offscreen));
        let replacement = app.thumbnail_view.previews[&current]
            .as_ref()
            .expect("changed source")
            .0
            .id();
        let refreshed = draw(&mut app);
        let upload = &refreshed
            .textures_delta
            .set
            .iter()
            .find(|(id, _)| *id == replacement)
            .expect("replacement upload")
            .1;
        let egui::ImageData::Color(pixels) = &upload.image;
        assert!(
            pixels
                .pixels
                .iter()
                .all(|pixel| *pixel == Color32::from_rgb(255, 34, 12)),
            "fresh source pixels replace the held texture"
        );
        assert!(refreshed.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if mesh.texture_id == replacement)));
        let mut reordered = app.folder_snapshot.clone().expect("snapshot");
        reordered.items.reverse();
        app.thumbnail_view_open = false;
        app.thumbnail_view.pause_preparation();
        app.apply_folder_snapshot(reordered);
        assert!(
            app.thumbnail_view.visible.is_empty() && !app.thumbnail_view.refreshing.is_empty(),
            "changed order resets requests and requires revalidation"
        );
        assert!(
            context.tex_manager().read().meta(replacement).is_some(),
            "reordering retains paused textures until validation"
        );
        app.thumbnail_view_open = false;
        for blocked in (0..7).filter(|&blocked| blocked != 3) {
            app.image_loading = blocked == 0;
            app.image_edit_pending = blocked == 1;
            app.palette_open = blocked == 2;
            app.state = if blocked == 4 {
                towavue_core::PlaybackState::Playing
            } else {
                towavue_core::PlaybackState::Paused
            };
            app.pending_folder = (blocked == 5).then_some((1, crate::FolderIntent::Open));
            if blocked == 6 {
                app.image_sequence
                    .steps
                    .push_back(crate::image_navigation::ImageStep::press(true));
            }
            app.prepare_thumbnail_view(&context);
            assert!(
                app.thumbnail_view.visible.is_empty(),
                "blocked case {blocked}"
            );
            assert!(
                app.thumbnail_view.previews.contains_key(&current),
                "foreground work pauses speculation without freeing ready pixels"
            );
            app.image_sequence.steps.clear();
        }
        app.pending_folder = None;
        app.prepare_thumbnail_view(&context);
        assert_eq!(app.thumbnail_view.visible.len(), VISIBLE_PREVIEW_LIMIT);
        app.request_image_paths(vec![paths[0].clone()], 0);
        assert!(
            app.thumbnail_view.visible.is_empty(),
            "foreground request cancels immediately"
        );
    }

    #[test]
    fn keyboard_navigation_reveals_cards_beyond_the_initial_viewport() {
        let root = std::env::temp_dir().join(format!(
            "towavue-thumbnail_view-keyboard-scroll-{}",
            std::process::id()
        ));
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![]),
            folder_path: root.clone(),
            items: (0..100)
                .map(|index| FolderMediaItem {
                    identity: ShellIdentity::new(vec![]),
                    path: root.join(format!("{index}.png")),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        for density in [1.0, 1.5, 2.0] {
            let mut strip =
                ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                    .expect("worker");
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            context.enable_accesskit();
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 240.0));
            let mut time = 0.0;
            let mut frame = |strip: &mut ThumbnailView, events: Vec<egui::Event>| {
                let discard = events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::A | egui::Key::D,
                            ..
                        }
                    )
                });
                time += 0.1;
                let mut actions = Vec::new();
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |_| {
                        strip.show_legacy_horizontal(
                            &context,
                            screen,
                            Some(&snapshot),
                            Some(&snapshot.items[0].path),
                            true,
                            &mut actions,
                        );
                        if discard && context.current_pass_index() == 0 {
                            context.request_discard("thumbnail_view alias pass regression");
                        }
                    },
                );
                assert!(
                    actions.is_empty(),
                    "focus navigation must not open or close media"
                );
                assert!(strip.visible.len() <= 5, "retain bounded virtualization");
                assert_eq!(
                    strip.card_paths.len(),
                    strip.visible.len(),
                    "focus lookup tracks only the materialized cards"
                );
                output.platform_output.accesskit_update.expect("tree")
            };
            strip.focus_current();
            for _ in 0..3 {
                frame(&mut strip, vec![]);
            }
            for (key, shift, indices) in [
                (egui::Key::ArrowRight, false, (1..100).collect::<Vec<_>>()),
                (egui::Key::ArrowLeft, false, (0..99).rev().collect()),
                (egui::Key::D, false, (1..100).collect()),
                (egui::Key::A, false, (0..99).rev().collect()),
                (egui::Key::Tab, false, (1..100).chain([0]).collect()),
                (egui::Key::Tab, true, (0..100).rev().collect()),
            ] {
                for index in indices {
                    for pressed in [true, false] {
                        frame(
                            &mut strip,
                            vec![egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed,
                                repeat: false,
                                modifiers: egui::Modifiers {
                                    shift,
                                    ..Default::default()
                                },
                            }],
                        );
                    }
                    for _ in 0..5 {
                        frame(&mut strip, vec![]);
                    }
                    let tree = frame(&mut strip, vec![]);
                    let node = &tree
                        .nodes
                        .iter()
                        .find(|(id, _)| *id == tree.focus)
                        .expect("focused card")
                        .1;
                    assert_eq!(
                        node.label(),
                        Some(format!("{index}.png").as_str()),
                        "density {density}, {key:?}"
                    );
                    let bounds = node.bounds().expect("card bounds");
                    assert!(
                        bounds.x0 >= 8.0 && bounds.x1 <= 312.0,
                        "density {density}, {index}: {bounds:?}"
                    );
                }
            }
            for modifiers in [
                egui::Modifiers::CTRL,
                egui::Modifiers::SHIFT,
                egui::Modifiers::ALT,
            ] {
                let focus = context.memory(|memory| memory.focused());
                for pressed in [true, false] {
                    frame(
                        &mut strip,
                        vec![egui::Event::Key {
                            key: egui::Key::D,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers,
                        }],
                    );
                }
                assert_eq!(
                    context.memory(|memory| memory.focused()),
                    focus,
                    "modified keys must not act as plain thumbnail_view aliases"
                );
            }
            frame(
                &mut strip,
                vec![
                    egui::Event::PointerMoved(egui::pos2(160.0, 30.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(-60.0, 0.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            for _ in 0..8 {
                frame(&mut strip, vec![]);
            }
            assert!(
                strip.scroll_offset > 40.0,
                "unchanged focus must not undo manual scrolling"
            );
        }
    }

    #[test]
    fn keyboard_focus_request_reveals_current_once_and_waits_for_items() {
        let root = std::env::temp_dir().join(format!(
            "towavue-thumbnail_view-focus-{}",
            std::process::id()
        ));
        let mut strip =
            ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                .expect("worker");
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![]),
            folder_path: root.clone(),
            items: (0..50_000)
                .map(|index| FolderMediaItem {
                    identity: ShellIdentity::new(vec![]),
                    path: root.join(format!("{index}.png")),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        let context = Context::default();
        context.enable_accesskit();
        let frame = |strip: &mut ThumbnailView, snapshot, current, events| {
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 576.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    strip.show_legacy_horizontal(
                        &context,
                        context.content_rect(),
                        snapshot,
                        current,
                        true,
                        &mut actions,
                    )
                },
            );
            assert!(actions.is_empty(), "focus requests do not open media");
            output.platform_output.accesskit_update.expect("tree")
        };
        strip.focus_current();
        frame(&mut strip, None, None, vec![]);
        assert!(strip.focus_requested, "wait for the folder snapshot");
        for _ in 0..3 {
            frame(
                &mut strip,
                Some(&snapshot),
                Some(&snapshot.items[0].path),
                vec![],
            );
        }
        let tree = frame(
            &mut strip,
            Some(&snapshot),
            Some(&snapshot.items[0].path),
            vec![],
        );
        assert_eq!(
            tree.nodes
                .iter()
                .find(|(id, _)| *id == tree.focus)
                .expect("focused first item")
                .1
                .label(),
            Some("0.png")
        );
        strip.focus_current();
        let tree = frame(
            &mut strip,
            Some(&snapshot),
            Some(&snapshot.items[49_999].path),
            vec![],
        );
        assert_eq!(
            tree.nodes
                .iter()
                .find(|(id, _)| *id == tree.focus)
                .expect("focused last item")
                .1
                .label(),
            Some("49999.png")
        );
        assert!(!strip.focus_requested);
        assert!(strip.visible.len() <= 9);
        let other = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::Button && node.label() == Some("49998.png")
            })
            .expect("previous item")
            .0;
        frame(
            &mut strip,
            Some(&snapshot),
            Some(&snapshot.items[49_999].path),
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: other,
                    data: None,
                },
            )],
        );
        assert_eq!(
            frame(
                &mut strip,
                Some(&snapshot),
                Some(&snapshot.items[49_999].path),
                vec![]
            )
            .focus,
            other,
            "ordinary redraw does not steal focus"
        );
        strip.scroll_offset = 0.0;
        strip.scroll_target = None;
        strip.reveal_current();
        frame(
            &mut strip,
            Some(&snapshot),
            Some(&snapshot.items[49_999].path),
            vec![],
        );
        let destination = strip.layout.center_offset(49_999);
        assert!(
            strip.scroll_offset > 0.0 && strip.scroll_offset < destination,
            "explicit reveal interpolates instead of jumping"
        );
        assert_eq!(strip.scroll_target, Some(49_999));
        strip.focus_current();
        strip.clear();
        assert!(
            !strip.focus_requested,
            "closing clears a pending focus request"
        );
    }

    #[test]
    fn thumbnail_view_focused_filename_wraps_and_keeps_accessible_names() {
        let root = std::env::temp_dir().join(format!(
            "towavue-thumbnail_view-title-{}",
            std::process::id()
        ));
        let names = [
            "short.png",
            "A long image filename that should wrap across two lines without moving the thumbnail.png",
        ];
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![]),
            folder_path: root.clone(),
            items: names
                .iter()
                .enumerate()
                .map(|(index, name)| FolderMediaItem {
                    identity: ShellIdentity::new(vec![index as u8]),
                    path: root.join(name),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            context.enable_accesskit();
            context.global_style_mut(crate::chrome::style);
            let mut strip =
                ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                    .expect("worker");
            for size in [egui::vec2(320.0, 240.0), egui::vec2(960.0, 576.0)] {
                let mut thumbnail_y = None;
                for (index, name) in names.iter().enumerate() {
                    strip.focus_current();
                    let mut output = egui::FullOutput::default();
                    for _ in 0..3 {
                        output = context.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                                ..Default::default()
                            },
                            |_| {
                                let mut actions = Vec::new();
                                strip.show_legacy_horizontal(
                                    &context,
                                    context.content_rect(),
                                    Some(&snapshot),
                                    Some(&snapshot.items[index].path),
                                    true,
                                    &mut actions,
                                );
                                assert!(actions.is_empty());
                            },
                        );
                    }
                    let tree = output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("tree");
                    let bounds = tree
                        .nodes
                        .iter()
                        .find(|(_, node)| node.label() == Some(*name))
                        .expect("thumbnail")
                        .1
                        .bounds()
                        .expect("bounds");
                    let titles: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if names.contains(&text.galley.text()) => {
                                Some((shape.clip_rect, text))
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(titles.len(), 1, "only the focused card has a filename");
                    let (clip, title) = titles[0];
                    assert_eq!(title.galley.text(), *name);
                    assert!(title.galley.rows.len() <= 2);
                    assert_eq!(title.galley.elided, index != 0);
                    if index != 0 {
                        assert_eq!(
                            title
                                .galley
                                .rows
                                .last()
                                .and_then(|row| row.glyphs.last())
                                .expect("visible caption")
                                .chr,
                            '…'
                        );
                    }
                    assert!(
                        title
                            .galley
                            .job
                            .sections
                            .iter()
                            .all(|section| section.format.font_id.size == crate::chrome::TEXT_SM)
                    );
                    assert!(
                        (title.pos.x - bounds.x0 as f32 + indicator::GAP).abs() <= 1.0 / density
                    );
                    assert_eq!(title.galley.job.halign, egui::Align::Min);
                    assert_eq!(title.galley.job.wrap.max_width, indicator::TEXT_WIDTH);
                    assert!(
                        title
                            .galley
                            .job
                            .sections
                            .iter()
                            .all(|s| s.format.color == crate::chrome::FOREGROUND)
                    );
                    assert!(
                        (title.pos.y
                            - (bounds.y0 + bounds.y1) as f32 * 0.5
                            - layout::size(egui::Vec2::splat(1.0)).y * 0.5
                            - indicator::GAP
                            - indicator::TEXT_GAP)
                            .abs()
                            <= 1.0 / density
                    );
                    assert!(clip.contains_rect(title.visual_bounding_rect()));
                    if let Some(y) = thumbnail_y {
                        assert_eq!(
                            (bounds.y0 + bounds.y1) * 0.5,
                            y,
                            "filenames and focus zoom do not move thumbnail centers"
                        );
                    }
                    thumbnail_y = Some((bounds.y0 + bounds.y1) * 0.5);
                }
            }
        }
    }

    #[test]
    fn accessible_items_follow_paths_and_current_item_dismisses_without_navigation() {
        let root = std::env::temp_dir().join(format!(
            "towavue-thumbnail_view-accessibility-{}",
            std::process::id()
        ));
        let mut strip =
            ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
                .expect("worker");
        let mut snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![]),
            folder_path: root.clone(),
            items: (0..3)
                .map(|index| FolderMediaItem {
                    identity: ShellIdentity::new(vec![index]),
                    path: root.join(format!("{index}.png")),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: vec![],
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        let context = Context::default();
        context.enable_accesskit();
        let first = snapshot.items[0].path.clone();
        let target = snapshot.items[1].path.clone();
        let enabled = std::cell::Cell::new(true);
        let cursor = std::cell::Cell::new(egui::CursorIcon::Default);
        let mut frame = |snapshot: &FolderSnapshot, current: &Path, events| {
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 576.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    strip.show_legacy_horizontal(
                        &context,
                        context.content_rect(),
                        Some(snapshot),
                        Some(current),
                        enabled.get(),
                        &mut actions,
                    )
                },
            );
            cursor.set(output.platform_output.cursor_icon);
            (
                output.platform_output.accesskit_update.expect("tree"),
                actions,
            )
        };
        frame(&snapshot, &first, vec![]);
        let (tree, _) = frame(&snapshot, &first, vec![]);
        let (id, node) = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::Button && node.label() == Some("1.png")
            })
            .expect("named thumbnail_view button");
        assert_eq!(node.description(), Some(target.to_string_lossy().as_ref()));
        let id = *id;
        let bounds = node.bounds().expect("item bounds");
        let position = egui::pos2(
            ((bounds.x0 + bounds.x1) / 2.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        );
        frame(&snapshot, &first, vec![egui::Event::PointerMoved(position)]);
        assert_eq!(cursor.get(), egui::CursorIcon::PointingHand);
        frame(
            &snapshot,
            &first,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: id,
                    data: None,
                },
            )],
        );
        assert_eq!(frame(&snapshot, &first, vec![]).0.focus, id);
        enabled.set(false);
        assert_ne!(frame(&snapshot, &first, vec![]).0.focus, id);
        assert_eq!(cursor.get(), egui::CursorIcon::Default);
        for button in [egui::PointerButton::Primary, egui::PointerButton::Middle] {
            for pressed in [true, false] {
                let (_, actions) = frame(
                    &snapshot,
                    &first,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                assert!(
                    actions.is_empty(),
                    "disabled pointer action cannot select or open a tab"
                );
            }
        }
        for key in [egui::Key::Enter, egui::Key::Space] {
            let (_, actions) = frame(
                &snapshot,
                &first,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(actions.is_empty());
        }
        enabled.set(true);
        frame(&snapshot, &first, vec![]);
        let click = || {
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: id,
                data: None,
            })
        };
        snapshot.items.swap(0, 1);
        let mut focus = click();
        if let egui::Event::AccessKitActionRequest(request) = &mut focus {
            request.action = egui::accesskit::Action::Focus;
        }
        frame(&snapshot, &first, vec![focus]);
        assert_eq!(frame(&snapshot, &first, vec![]).0.focus, id);
        assert!(
            frame(&snapshot, &first, vec![click()]).1
                == [UiAction::OpenThumbnailViewMedia(target.clone(), false)]
        );
        frame(&snapshot, &target, vec![]);
        assert!(
            frame(&snapshot, &target, vec![click()]).1
                == [UiAction::OpenThumbnailViewMedia(target.clone(), false)]
        );
        snapshot.items.remove(0);
        frame(&snapshot, &first, vec![]);
        assert!(frame(&snapshot, &first, vec![click()]).1.is_empty());
    }

    #[test]
    fn pending_preview_cards_are_quiet_but_failures_and_ready_pixels_remain() {
        preview_placeholders_in_language(localization::Language::English);
    }

    #[test]
    fn japanese_preview_placeholders_preserve_pending_and_ready_pixels() {
        preview_placeholders_in_language(localization::Language::Japanese);
    }

    fn preview_placeholders_in_language(language: localization::Language) {
        let root = std::env::temp_dir().join(format!(
            "towavue-preview-placeholder-{}",
            std::process::id()
        ));
        let path = root.join("fixture.png");
        let paths = [path.clone()];
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(Vec::new()),
            folder_path: root.clone(),
            items: vec![FolderMediaItem {
                identity: ShellIdentity::new(Vec::new()),
                path: path.clone(),
                kind: MediaKind::Image,
            }],
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::NaturalNameFallback,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        let mut strip = ThumbnailView::new(PreviewCache::new(root.clone()).expect("cache"), || {})
            .expect("worker");
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            if language == localization::Language::Japanese {
                // RawInput supplies the native density; keep the UI zoom at unity.
                crate::localization::test_ui::configure_japanese(&context, 1.0);
            }
            context.global_style_mut(|style| {
                crate::chrome::style(style);
                style.interaction.tooltip_delay = 0.0;
                style.interaction.show_tooltips_only_when_still = false;
            });
            let texture = context.load_texture(
                "ready",
                egui::ColorImage::filled([2, 1], Color32::RED),
                egui::TextureOptions::LINEAR,
            );
            for mode in 0..3 {
                for state in 0..3 {
                    strip.previews.clear();
                    match state {
                        1 => {
                            strip
                                .previews
                                .insert(path.clone(), Err("fixture failure".into()));
                        }
                        2 => {
                            strip
                                .previews
                                .insert(path.clone(), Ok((texture.clone(), None)));
                        }
                        _ => {}
                    }
                    let track =
                        Rect::from_min_size(egui::pos2(20.0, 260.0), egui::vec2(440.0, 20.0));
                    for pass in 0..4 {
                        let output = context.run_ui(
                            egui::RawInput {
                                time: Some(context.cumulative_frame_nr() as f64 * 0.2),
                                screen_rect: Some(Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(480.0, 300.0),
                                )),
                                viewports: [(
                                    egui::ViewportId::ROOT,
                                    egui::ViewportInfo {
                                        native_pixels_per_point: Some(density),
                                        ..Default::default()
                                    },
                                )]
                                .into_iter()
                                .collect(),
                                events: vec![egui::Event::PointerMoved(track.center())],
                                ..Default::default()
                            },
                            |ui| match mode {
                                0 => strip.show_legacy_horizontal(
                                    &context,
                                    context.content_rect(),
                                    Some(&snapshot),
                                    Some(&path),
                                    true,
                                    &mut vec![],
                                ),
                                1 => {
                                    let response = ui.allocate_rect(track, egui::Sense::hover());
                                    strip.show_seek_preview(
                                        &response,
                                        0.5,
                                        &paths,
                                        "1 / 1  fixture.png",
                                        ReadingAxis::Horizontal,
                                        None,
                                    );
                                }
                                _ => {
                                    strip.show_recent(ui, &paths, 1, true, &mut vec![]);
                                }
                            },
                        );
                        if pass < 3 {
                            continue;
                        }
                        let text: Vec<_> = output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) => Some(text.galley.text()),
                                _ => None,
                            })
                            .collect();
                        assert!(
                            !text
                                .iter()
                                .any(|text| matches!(*text, "…" | "Loading preview…")),
                            "mode {mode}, state {state}"
                        );
                        assert_eq!(
                            text.contains(&Text::NoPreview.in_language(language)),
                            state == 1,
                            "mode {mode}"
                        );
                        assert_eq!(
                            text.iter().any(|text| text.contains("fixture.png")),
                            mode <= 1,
                            "ThumbnailView retains one selection; seek retains its caption: mode {mode}"
                        );
                        assert_eq!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture.id())), state == 2);
                        if state == 0 && mode != 1 {
                            let square = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Rect(shape)
                                        if shape.fill == crate::chrome::BORDER
                                            && (shape.rect.width() - shape.rect.height()).abs()
                                                < 0.01 =>
                                    {
                                        Some(shape.rect)
                                    }
                                    _ => None,
                                })
                                .expect("pending thumbnail square");
                            let diagonal = if mode == 0 {
                                layout::DIAMETER
                            } else {
                                GALLERY_DIAMETER
                            };
                            assert!((square.size().length() - diagonal).abs() < 0.1);
                            if mode == 0 {
                                let hit = context
                                    .read_response(strip.card_paths[0].0)
                                    .expect("thumbnail hit target");
                                assert_eq!(
                                    hit.rect, square,
                                    "placeholder pixels share the thumbnail hit target"
                                );
                            }
                        }
                        assert_eq!(output.pixels_per_point, density);
                    }
                }
            }
        }
        drop(strip);
        std::fs::remove_dir(root).expect("remove owned empty cache");
    }

    #[test]
    fn seek_preview_reuses_visible_results_and_preserves_page_layout() {
        let root =
            std::env::temp_dir().join(format!("towavue-seek-preview-{}", std::process::id()));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        let mut strip = ThumbnailView::new(cache, || {}).expect("worker");
        let context = Context::default();
        context.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
        let first = root.join("first.png");
        let second = root.join("second.png");
        let textures =
            [(Color32::RED, [80, 160]), (Color32::BLUE, [240, 120])].map(|(color, size)| {
                context.load_texture(
                    format!("{color:?}"),
                    egui::ColorImage::filled(size, color),
                    Default::default(),
                )
            });
        for (path, texture) in [(&first, &textures[0]), (&second, &textures[1])] {
            strip
                .previews
                .insert(path.clone(), Ok((texture.clone(), None)));
        }
        let track = Rect::from_min_max(egui::pos2(8.0, 260.0), egui::pos2(472.0, 272.0));
        let mut time = 0.0;
        let mut draw = |strip: &mut ThumbnailView, paths: &[PathBuf], axis, held: bool| {
            let mut output = egui::FullOutput::default();
            for _ in 0..5 {
                time += 1.0;
                output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480.0, 300.0),
                        )),
                        time: Some(time),
                        events: vec![egui::Event::PointerMoved(track.center())],
                        ..Default::default()
                    },
                    |ui| {
                        let response = ui.allocate_rect(track, egui::Sense::hover());
                        strip.show_seek_preview(
                            &response,
                            0.5,
                            paths,
                            "2–3 / 4  first.png",
                            axis,
                            held.then_some((first.as_path(), &textures[0])),
                        );
                    },
                );
            }
            output
        };
        for axis in [ReadingAxis::Horizontal, ReadingAxis::Vertical] {
            for reversed in [false, true] {
                let paths = if reversed {
                    [second.clone(), first.clone()]
                } else {
                    [first.clone(), second.clone()]
                };
                let output = draw(&mut strip, &paths, axis, false);
                assert_eq!(strip.visible, paths);
                let bounds = textures.each_ref().map(|texture| {
                    output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh) if mesh.texture_id == texture.id() => {
                                Some(mesh.calc_bounds())
                            }
                            _ => None,
                        })
                        .expect("page preview")
                });
                let [first, second] = if reversed {
                    [bounds[1], bounds[0]]
                } else {
                    bounds
                };
                let seam = match axis {
                    ReadingAxis::Horizontal => first.right() - second.left(),
                    ReadingAxis::Vertical => first.bottom() - second.top(),
                };
                assert!(seam.abs() < 0.001, "preview pages must touch");
                assert!((bounds[0].aspect_ratio() - 0.5).abs() < 0.001);
                assert!((bounds[1].aspect_ratio() - 2.0).abs() < 0.001);
                assert!(bounds.iter().all(|rect| rect.bottom() < track.top()
                    && rect.width() <= 160.0
                    && rect.height() <= 108.0));
                let coordinate = |rect: Rect| match axis {
                    ReadingAxis::Horizontal => rect.center().x,
                    ReadingAxis::Vertical => rect.center().y,
                };
                assert_eq!(coordinate(bounds[0]) > coordinate(bounds[1]), reversed);
                let generation = strip.generation;
                draw(&mut strip, &paths, axis, false);
                assert_eq!(
                    strip.generation, generation,
                    "unchanged hover must not request again"
                );
            }
        }
        strip.previews.remove(&first);
        let output = draw(
            &mut strip,
            &[first.clone(), second.clone()],
            ReadingAxis::Horizontal,
            true,
        );
        assert_eq!(
            strip.visible,
            vec![second.clone()],
            "held source is not requested from disk"
        );
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == textures[0].id())), "deleted page uses its held texture");
        assert!(!first.exists());
        strip
            .previews
            .insert(first.clone(), Ok((textures[0].clone(), None)));
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(Vec::new()),
            folder_path: root.clone(),
            items: [first.clone(), second.clone()]
                .into_iter()
                .map(|path| FolderMediaItem {
                    identity: ShellIdentity::new(Vec::new()),
                    path,
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::NaturalNameFallback,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        for pass in 0..3 {
            let output = context.run_ui(Default::default(), |_| {
                strip.show_legacy_horizontal(
                    &context,
                    context.content_rect(),
                    Some(&snapshot),
                    Some(&first),
                    true,
                    &mut Vec::new(),
                );
            });
            if pass < 2 {
                continue;
            }
            for (texture, ratio) in [(&textures[0], 0.5), (&textures[1], 2.0)] {
                let rect = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Mesh(mesh) if mesh.texture_id == texture.id() => {
                            Some(mesh.calc_bounds())
                        }
                        _ => None,
                    })
                    .expect("thumbnail_view card");
                assert!(
                    (rect.aspect_ratio() - ratio).abs() < 0.001,
                    "unpadded card must not stretch"
                );
            }
        }
        strip
            .previews
            .insert(first.clone(), Err("broken page".into()));
        let output = draw(
            &mut strip,
            &[first.clone(), second],
            ReadingAxis::Horizontal,
            false,
        );
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "No preview")));
        let generation = strip.generation;
        let paths = strip.visible.clone();
        draw(&mut strip, &paths, ReadingAxis::Horizontal, false);
        assert_eq!(strip.generation, generation, "failed page must not loop");
        strip.clear();
        assert!(strip.visible.is_empty() && strip.previews.is_empty());
        drop(strip);
        std::fs::remove_dir_all(root).expect("remove owned preview cache");
    }

    #[test]
    fn large_folder_virtualizes_recenters_and_preserves_click_intents() {
        let root = std::env::temp_dir().join(format!(
            "towavue-thumbnail_view-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .expect("system time")
                .as_nanos()
        ));
        let cache = PreviewCache::new(root.join("cache")).expect("test cache");
        let mut thumbnail_view = ThumbnailView::new(cache, || {}).expect("preview worker");
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(Vec::new()),
            folder_path: root.clone(),
            items: (0..50_000)
                .map(|index| FolderMediaItem {
                    identity: ShellIdentity::new(Vec::new()),
                    path: root.join(format!("{index}.png")),
                    kind: MediaKind::Image,
                })
                .collect(),
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::NaturalNameFallback,
            generation: 1,
            captured_at: SystemTime::now(),
        };
        let context = Context::default();
        let mut time = 0.0;
        let mut frame = |thumbnail_view: &mut ThumbnailView, selected: usize, events| {
            let mut actions = Vec::new();
            let _ = context.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 576.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    thumbnail_view.show_legacy_horizontal(
                        &context,
                        context.content_rect(),
                        Some(&snapshot),
                        Some(&snapshot.items[selected].path),
                        true,
                        &mut actions,
                    )
                },
            );
            time += 0.1;
            actions
        };
        for selected in [25_000, 30_000] {
            for _ in 0..3 {
                frame(&mut thumbnail_view, selected, Vec::new());
            }
            assert!(thumbnail_view.visible.len() <= 9);
            assert!(
                thumbnail_view
                    .visible
                    .contains(&snapshot.items[selected].path)
            );
        }
        for (button, modifiers, x, index) in [
            (
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
                480.0,
                30_000,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
                608.0,
                30_001,
            ),
            (
                egui::PointerButton::Middle,
                egui::Modifiers::CTRL,
                480.0,
                30_000,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::CTRL,
                608.0,
                30_001,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::ALT,
                608.0,
                30_001,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::CTRL | egui::Modifiers::ALT,
                608.0,
                30_001,
            ),
        ] {
            let pos = egui::pos2(x, 293.0);
            frame(
                &mut thumbnail_view,
                30_000,
                vec![egui::Event::PointerMoved(pos)],
            );
            let mut actions = Vec::new();
            for pressed in [true, false] {
                actions.extend(frame(
                    &mut thumbnail_view,
                    30_000,
                    vec![egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    }],
                ));
            }
            let path = snapshot.items[index].path.clone();
            let expected = if button == egui::PointerButton::Middle {
                UiAction::OpenThumbnailViewMedia(path, true)
            } else if modifiers.ctrl {
                UiAction::OpenThumbnailViewWindow(path)
            } else {
                UiAction::OpenThumbnailViewMedia(path, false)
            };
            assert!(actions == [expected]);
        }
        let before_scroll = thumbnail_view.visible.clone();
        let above = egui::pos2(480.0, 80.0);
        frame(
            &mut thumbnail_view,
            30_000,
            vec![egui::Event::PointerMoved(above)],
        );
        frame(
            &mut thumbnail_view,
            30_000,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -STEP * 3.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        for _ in 0..20 {
            frame(&mut thumbnail_view, 30_000, Vec::new());
        }
        assert_ne!(thumbnail_view.visible, before_scroll);
        assert_eq!(
            thumbnail_view.focus.as_ref(),
            Some(&snapshot.items[30_000].path)
        );
        let retained_visible = thumbnail_view.visible.clone();
        let retained_offset = thumbnail_view.scroll_offset;
        let retained_view = thumbnail_view.take_view();
        frame(&mut thumbnail_view, 5000, Vec::new());
        assert_ne!(thumbnail_view.scroll_offset, retained_offset);
        thumbnail_view.restore_view(retained_view);
        frame(&mut thumbnail_view, 30_000, Vec::new());
        assert_eq!(thumbnail_view.scroll_offset, retained_offset);
        assert_eq!(thumbnail_view.visible, retained_visible);
        thumbnail_view.clear_previews();
        frame(&mut thumbnail_view, 30_000, Vec::new());
        assert_eq!(thumbnail_view.scroll_offset, retained_offset);
        assert_eq!(thumbnail_view.visible, retained_visible);
        thumbnail_view
            .previews
            .insert(snapshot.items[30_000].path.clone(), Err("fixture".into()));
        frame(&mut thumbnail_view, 40_000, Vec::new());
        assert!(thumbnail_view.previews.is_empty());
        thumbnail_view.clear();
        assert!(thumbnail_view.visible.is_empty());
        assert!(thumbnail_view.focus.is_none());
        let generation = thumbnail_view.generation;
        thumbnail_view.clear();
        assert_eq!(thumbnail_view.generation, generation);
        drop(thumbnail_view);
        std::fs::remove_dir_all(root).expect("remove test cache");
    }
}

#[cfg(test)]
#[test]
fn snapshot_comparison_reuse_preserves_sequence_and_preview_refresh_decisions() {
    use crate::{Application, image_navigation::ImageSequence};
    use towavue_core::{FolderMediaItem, FolderSnapshotSource, ShellIdentity};
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::snapshot_comparison_reuse_preserves_sequence_and_preview_refresh_decisions",
    ) else {
        return;
    };
    let mut app = Application::new(None, |_| {}).expect("app");
    let base = FolderSnapshot {
        folder_identity: ShellIdentity::new(vec![0]),
        folder_path: root.clone(),
        items: (0..24_512_u32)
            .map(|index| FolderMediaItem {
                identity: ShellIdentity::new(index.to_le_bytes().to_vec()),
                path: root.join(format!("generated-{index:08}.png")),
                kind: if index == 2 {
                    MediaKind::Video
                } else {
                    MediaKind::Image
                },
            })
            .collect(),
        sort_columns: Vec::new(),
        source: FolderSnapshotSource::LiveExplorerView,
        generation: 1,
        captured_at: std::time::SystemTime::UNIX_EPOCH,
    };
    for open in [false, true] {
        for change in 0..10 {
            let previous = (change != 9).then(|| base.clone());
            let mut next = base.clone();
            next.generation = 2;
            next.source = FolderSnapshotSource::PersistedShellView;
            match change {
                0 | 9 => (),
                1 => next.items.swap(0, 1),
                2 => next.items[1].path = root.join("renamed-image.png"),
                3 => next.items[2].path = root.join("renamed-video.mp4"),
                4 => next.items[24_511].identity = ShellIdentity::new(vec![42]),
                5 => next.items.swap(1, 2),
                6 => next.items[1].kind = MediaKind::Audio,
                7 => {
                    next.items.pop();
                }
                8 => next.folder_path = root.join("another-folder"),
                _ => unreachable!(),
            }
            // Historical decisions, independently evaluated before calling the app.
            let cancel_sequence = previous.as_ref().is_some_and(|previous| {
                previous.folder_path != next.folder_path
                    || !previous
                        .items_of_kind(MediaKind::Image)
                        .map(|item| &item.path)
                        .eq(next.items_of_kind(MediaKind::Image).map(|item| &item.path))
            });
            let retain_view = previous.as_ref().is_some_and(|previous| {
                previous.folder_path == next.folder_path && (previous.items == next.items || open)
            });
            let current = base.items[0].path.clone();
            app.path = Some(current.clone());
            app.media_kind = Some(MediaKind::Image);
            app.image_loading = true; // No missing-file decode/prefetch jobs in this metadata control.
            app.folder_snapshot = previous;
            app.image_sequence = ImageSequence {
                awaiting: Some(7),
                steps: [true, false]
                    .into_iter()
                    .map(crate::image_navigation::ImageStep::press)
                    .collect(),
            };
            app.thumbnail_view_open = open;
            app.thumbnail_view.focus = Some(current.clone());
            app.thumbnail_view.scroll_offset = 123.0;
            app.thumbnail_view
                .previews
                .insert(current.clone(), Err("fixture".into()));
            app.apply_folder_snapshot(next);
            assert_eq!(
                app.image_sequence.awaiting.is_none(),
                cancel_sequence,
                "change {change}, open {open}"
            );
            assert_eq!(app.image_sequence.steps.is_empty(), cancel_sequence);
            assert!(app.thumbnail_view.previews.contains_key(&current));
            assert!(app.thumbnail_view.refreshing.contains(&current));
            assert_eq!(app.thumbnail_view.focus.is_some(), retain_view);
            assert_eq!(
                app.thumbnail_view.scroll_offset,
                if retain_view { 123.0 } else { 0.0 }
            );
            let installed = app.folder_snapshot.as_ref().expect("fresh snapshot");
            assert_eq!(installed.generation, 2);
            assert_eq!(installed.source, FolderSnapshotSource::PersistedShellView);
        }
    }
}
