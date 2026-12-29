//! A separate vertical viewport shared by the two browser sources and Gallery.
mod stack;

use egui::{Context, Rect, Vec2, pos2, vec2};
use std::collections::VecDeque;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use towavue_core::{MediaKind, PlaybackState};
use towavue_runtime_windows::{PIN_IMAGES, PinLoader, PinStack};

use crate::{
    AppEvent, Application, UiAction, chrome,
    hover_help::HoverHelp,
    thumbnail_menu::{self, Action, Intent, Scope},
    thumbnail_view::{
        self as view, GALLERY_CELL_SIZE as CELL, GALLERY_DIAMETER as SIZE, GALLERY_GAP as GAP,
        swipe,
    },
};
const PITCH: f32 = CELL + GAP;
const SETTLE: f64 = 0.18;

#[derive(Clone, Copy)]
pub(super) struct Column {
    pub bounds: Rect,
    pub grid: Rect,
    x: f32,
    padding: f32,
    tab: bool,
}

impl Column {
    pub fn new(full: Rect, tab: bool) -> Option<Self> {
        let cell = if tab { CELL } else { SIZE };
        let mut grid = full;
        grid.min.x += cell + GAP;
        if grid.width() < cell + 2. * view::gallery_minimum_inset(full.width()) {
            return None;
        }
        let (left, padding) = if tab {
            (
                view::gallery_side_inset(full.width()),
                GAP + (CELL - SIZE) / 2.,
            )
        } else {
            view::pin_alignment(grid)
        };
        let x = full.left() + left + cell / 2.;
        let mut bounds = full;
        bounds.max.x = x + (cell + GAP) / 2.;
        Some(Self {
            bounds,
            grid,
            x,
            padding,
            tab,
        })
    }
    fn square(self, i: usize, offset: f32) -> Rect {
        Rect::from_center_size(
            pos2(
                self.x,
                self.bounds.top() + self.padding + SIZE / 2. + i as f32 * PITCH - offset,
            ),
            Vec2::splat(SIZE),
        )
    }
    fn maximum(self, count: usize) -> f32 {
        (2. * self.padding + SIZE + count.saturating_sub(1) as f32 * PITCH - self.bounds.height())
            .max(0.)
    }
    fn visible(self, offset: f32, count: usize) -> Range<usize> {
        let first = ((offset - self.padding - SIZE - 32.) / PITCH).floor() as isize + 1;
        let end = ((offset + self.bounds.height() - self.padding) / PITCH).ceil() as usize;
        (first.max(0) as usize).min(count)..end.min(count)
    }
}

struct Image {
    key: String,
    texture: egui::TextureHandle,
    uv: Rect,
    kind: MediaKind,
}
struct Stack {
    path: PathBuf,
    images: Vec<Image>,
    rects: Vec<Rect>,
}

#[derive(Default)]
pub(super) struct Sidebar {
    offset: f32,
    swipe: swipe::State,
    wheel_active: bool,
    loader: Option<PinLoader>,
    stacks: VecDeque<Stack>,
    layouts: stack::Layouts,
    visible: Option<(Arc<Vec<PathBuf>>, Range<usize>)>,
    settle_until: f64,
}

impl Sidebar {
    fn install(&mut self, ctx: &Context, row: PinStack) {
        let mut old = self
            .stacks
            .iter()
            .position(|s| s.path == row.path)
            .and_then(|i| self.stacks.remove(i));
        if row.images.is_empty() {
            return;
        }
        if let Some(stack) = &old
            && stack
                .images
                .iter()
                .map(|i| &i.key)
                .eq(row.images.iter().map(|i| &i.key))
        {
            self.stacks.push_back(old.expect("matching stack"));
            return;
        }
        let images: Vec<_> = row
            .images
            .into_iter()
            .map(|image| {
                if let Some(stack) = &mut old
                    && let Some(i) = stack.images.iter().position(|p| p.key == image.key)
                {
                    return stack.images.swap_remove(i);
                }
                let uv = if image.kind == MediaKind::Video {
                    view::video_thumbnail_uv(&image.image)
                } else {
                    Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(1.))
                };
                let texture = crate::image_color::load_thumbnail(
                    ctx,
                    "pin".into(),
                    crate::image_color::preview_color_image(&image.image),
                    Some(image.kind),
                );
                Image {
                    key: image.key.clone(),
                    texture,
                    uv,
                    kind: image.kind,
                }
            })
            .collect();
        let ratios: Vec<_> = images
            .iter()
            .map(|i| {
                let size = i.texture.size_vec2() * i.uv.size();
                f64::from(size.x) / f64::from(size.y)
            })
            .collect();
        let rects = self
            .layouts
            .rectangles(&ratios, egui::Id::new(&row.path).value() as u32);
        self.stacks.push_back(Stack {
            path: row.path,
            images,
            rects,
        });
        if self.stacks.len() > 24 {
            self.stacks.pop_front();
        }
    }
    fn paint(&self, ui: &egui::Ui, path: &Path, square: Rect, selected: bool) {
        if let Some(stack) = self.stacks.iter().find(|s| s.path == path) {
            for (i, rect) in stack.images.iter().zip(&stack.rects).rev() {
                let target =
                    Rect::from_min_size(square.min + rect.min.to_vec2() * SIZE, rect.size() * SIZE);
                ui.painter()
                    .image(i.texture.id(), target, i.uv, view::thumbnail_tint(i.kind));
            }
        } else {
            ui.painter().rect_filled(square, 0., chrome::BORDER);
        }
        if selected {
            ui.painter().rect_stroke(
                view::thumbnail_outline(square, None, ui.pixels_per_point()),
                0.,
                egui::Stroke::new(1., chrome::FOREGROUND),
                egui::StrokeKind::Outside,
            );
        }
        let galley = crate::hover_help::filename_galley(
            ui,
            crate::folder_navigation::folder_name(path),
            chrome::FOREGROUND,
            CELL,
            2,
            chrome::TEXT_SM,
            0.,
        );
        ui.painter().galley(
            square.center_bottom() + vec2(-galley.size().x / 2., 8.),
            galley,
            chrome::FOREGROUND,
        );
    }
    fn pause(&mut self) {
        if let Some(loader) = &mut self.loader {
            loader.request(&[], Default::default(), None);
        }
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn draw_pins(
        &mut self,
        ui: &mut egui::Ui,
        column: Column,
        enabled: bool,
        actions: &mut Vec<UiAction>,
    ) {
        let ctx = ui.ctx().clone();
        ui.set_clip_rect(column.bounds.intersect(ui.clip_rect()));
        let pins = self.pinned_folders();
        let selected = if column.tab {
            self.gallery_folder.path.as_deref()
        } else if self.gallery_view_active() {
            None
        } else {
            self.browsing_folder()
        };
        let selected = selected.map(Path::to_owned);
        let labels = enabled.then(|| self.original_labels());
        let background = enabled.then(|| self.background_menu()).flatten();
        let owner = self.thumbnail_view.menu_owner;
        let scope = Scope::Pin { tab: column.tab };
        let state = &mut self.pin_sidebar;
        let id = ui.make_persistent_id("pinned-folders");
        let response = ui.interact(column.bounds, id, egui::Sense::drag());
        let maximum = column.maximum(pins.len());
        let before = state.offset;
        let blocked = !enabled || egui::Popup::is_any_open(&ctx);
        state
            .swipe
            .update_vertical(&response, id, &mut state.offset, maximum, blocked);
        // egui smooths wheel events across frames. A click brakes that tail and
        // moving between columns must not transfer momentum to the pin list.
        if !blocked && ui.rect_contains_pointer(column.bounds) {
            ui.input_mut(|input| {
                if input.pointer.any_pressed() {
                    state.wheel_active = false;
                } else if input
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::MouseWheel { .. }))
                {
                    state.wheel_active = true;
                }
                let delta = std::mem::take(&mut input.smooth_scroll_delta.y);
                if state.wheel_active {
                    state.offset -= delta;
                }
            });
        } else {
            state.wheel_active = false;
        }
        state.offset = state.offset.clamp(0., maximum);
        if state.offset != before || ui.input(|i| i.smooth_scroll_delta.y != 0.) {
            state.settle_until = ui.input(|i| i.time) + SETTLE;
        }
        let visible = column.visible(state.offset, pins.len());
        let mut excluded = Vec::with_capacity(visible.len());
        for index in visible.clone() {
            let path = &pins[index];
            let square = column.square(index, state.offset);
            let hit =
                Rect::from_center_size(square.center() + vec2(0., 16.), vec2(CELL, SIZE + 32.));
            let card = ui
                .interact(hit, id.with(path), egui::Sense::click())
                .help_path(path);
            card.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    !blocked,
                    crate::folder_navigation::folder_name(path),
                )
            });
            state.paint(ui, path, square, selected.as_ref() == Some(path));
            excluded.push(hit);
            if let Some(labels) = labels.as_ref()
                && let Some(intent) = thumbnail_menu::show_context(
                    ui,
                    &card,
                    path,
                    scope,
                    owner,
                    Some((labels, true)),
                )
            {
                actions.push(UiAction::ThumbnailMenu(intent));
            }
            if !blocked && (swipe::clicked(&card) || card.middle_clicked()) {
                let action = if card.middle_clicked() {
                    Action::Tab
                } else {
                    Action::Open
                };
                actions.push(UiAction::ThumbnailMenu(Intent {
                    owner,
                    scope,
                    path: path.clone(),
                    action,
                }));
            }
        }
        if let Some(menu) = background {
            menu.show(ui, &response, &excluded, actions);
        }
        state.visible = Some((pins, visible));
    }

    /// Schedule after the central grid has submitted its visible work.
    pub(super) fn finish_pins(&mut self, ctx: &Context) {
        let Some((pins, range)) = self.pin_sidebar.visible.take() else {
            self.pin_sidebar.pause();
            return;
        };
        let delay = self.pin_sidebar.settle_until - ctx.input(|i| i.time);
        if delay > 0. {
            ctx.request_repaint_after(Duration::from_secs_f64(delay));
        }
        if delay > 0.
            || self.gallery_preparation_policy(ctx) != view::PreparationPolicy::All
            || (self.media_kind.is_some()
                && matches!(self.state, PlaybackState::Loading | PlaybackState::Playing))
            || self.thumbnail_view.visible_loading()
            || (self.gallery_active() && self.gallery_folder.loading_for_pins())
        {
            self.pin_sidebar.pause();
            return;
        }
        let source = if self.gallery_active() {
            self.gallery_folder.pin_head()
        } else {
            let snapshot = if self.reference_active() {
                self.reference.folder.as_ref()
            } else {
                self.folder_snapshot.as_ref()
            };
            snapshot.filter(|s| !s.is_image_selection()).map(|s| {
                (
                    s.folder_path.as_path(),
                    s.items
                        .iter()
                        .take(PIN_IMAGES)
                        .map(|i| i.path.as_path())
                        .collect(),
                )
            })
        };
        let state = &mut self.pin_sidebar;
        if state.loader.is_none() {
            let notify = Arc::clone(&self.notify);
            state.loader = PinLoader::new(self.preview_cache.clone(), move || {
                notify(AppEvent::PinPreviewReady)
            })
            .ok();
        }
        if let Some(loader) = &mut state.loader {
            loader.request(
                &pins[range],
                self.media_order,
                source.as_ref().map(|(p, h)| (*p, h.as_slice())),
            );
            let completed: Vec<_> = loader.completed().collect();
            let changed = !completed.is_empty();
            for row in completed {
                state.install(ctx, row);
            }
            if changed {
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_export::tests::frame;
    use std::time::Instant;

    #[test]
    fn pin_pitch_outer_margins_and_grid_gaps() {
        for width in [480., 660., 1100., 1920.] {
            let full = Rect::from_min_size(pos2(0., 25.), vec2(width, 400.));
            for tab in [true, false] {
                let column = Column::new(full, tab).expect("space for both");
                let square = column.square(0, 0.);
                assert_eq!(column.square(1, 0.).top() - square.top(), 184.);
                assert_eq!(square.width(), 120.);
                if tab {
                    assert_eq!(square.center().x, view::gallery_side_inset(width) + 68.);
                    assert_eq!(square.center().y, 141.);
                    assert_eq!(
                        view::gallery_side_inset(column.grid.width()) + column.grid.left()
                            - square.center().x
                            + 68.,
                        184.
                    );
                } else {
                    assert_eq!(
                        column.grid.left() + view::pin_alignment(column.grid).0 - square.right(),
                        48.
                    );
                    assert_eq!(square.top(), 117.);
                }
                assert!(column.visible(0., 10000).len() <= 3);
                assert_eq!(column.visible(column.maximum(10000), 10000).end, 10000);
            }
        }
        assert!(
            Column::new(
                Rect::from_min_size(egui::Pos2::ZERO, vec2(340., 400.)),
                true
            )
            .is_none()
        );
    }

    fn button(p: egui::Pos2, pressed: bool, button: egui::PointerButton) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }
    fn center(output: &egui::FullOutput, name: &str) -> egui::Pos2 {
        let bounds = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree")
            .nodes
            .iter()
            .find_map(|(_, n)| (n.label() == Some(name)).then(|| n.bounds()).flatten())
            .expect("pin button");
        pos2(
            (bounds.x0 + bounds.x1) as f32 / 2.,
            (bounds.y0 + bounds.y1) as f32 / 2.,
        )
    }

    #[test]
    fn gallery_click_preserves_pin_scroll_and_revalidates_menu_membership() {
        let Some(root) = crate::tests::isolated_test_root(
            "pin_sidebar::tests::gallery_click_preserves_pin_scroll_and_revalidates_menu_membership",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let ctx = crate::fonts::test_context();
        ctx.enable_accesskit();
        ctx.global_style_mut(chrome::style);
        app.ui_context = Some(ctx);
        let size = vec2(900., 500.);
        for i in 0..12 {
            app.set_folder_pin(root.join(format!("album-{i}")), true);
        }
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let pos = center(&frame(&mut app, size, vec![]), "album-0");
        frame(
            &mut app,
            size,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    delta: vec2(0., -8.),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(app.pin_sidebar.offset > 0.);
        app.pin_sidebar.offset = 2. * PITCH;
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let pos = center(&frame(&mut app, size, vec![]), "album-2");
        let offset = app.pin_sidebar.offset;
        for pressed in [true, false] {
            frame(
                &mut app,
                size,
                button(pos, pressed, egui::PointerButton::Primary),
            );
        }
        frame(&mut app, size, vec![]);
        assert_eq!(app.gallery_folder.path, Some(root.join("album-2")));
        assert_eq!(app.pin_sidebar.offset, offset);
        let path = root.join("album-3");
        let intent = Intent {
            owner: app.thumbnail_view.menu_owner,
            path: path.clone(),
            scope: Scope::Pin { tab: true },
            action: Action::Open,
        };
        app.set_folder_pin(path, false);
        app.handle_thumbnail_menu(intent);
        assert_eq!(app.gallery_folder.path, Some(root.join("album-2")));
    }

    #[test]
    fn overlay_click_opens_folder_in_place_and_keeps_column_offset() {
        let Some(root) = crate::tests::isolated_test_root(
            "pin_sidebar::tests::overlay_click_opens_folder_in_place_and_keeps_column_offset",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let ctx = crate::fonts::test_context();
        ctx.enable_accesskit();
        ctx.global_style_mut(chrome::style);
        app.ui_context = Some(ctx);
        let size = vec2(1000., 550.);
        let old = root.join("original.png");
        app.tabs.open_new(old.clone(), MediaKind::Image);
        app.path = Some(old);
        app.media_kind = Some(MediaKind::Image);
        app.state = PlaybackState::Paused;
        app.thumbnail_view_open = true;
        app.thumbnail_header.set_gallery(true);
        for i in 0..10 {
            app.set_folder_pin(root.join(format!("sub-{i}")), true);
        }
        let folder = root.join("sub-3");
        std::fs::create_dir(&folder).expect("directory");
        let path = folder.join("file.bmp");
        crate::tab_transfer::tests::bitmap(&path);
        app.pin_sidebar.offset = 3. * PITCH;
        for _ in 0..4 {
            frame(&mut app, size, vec![]);
        }
        let pos = center(&frame(&mut app, size, vec![]), "sub-3");
        for pressed in [true, false] {
            frame(
                &mut app,
                size,
                button(pos, pressed, egui::PointerButton::Primary),
            );
        }
        assert!(app.pending_folder.is_some());
        let deadline = Instant::now() + Duration::from_secs(12);
        while app.pending_folder.is_some() {
            app.finish_folder_load();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        frame(&mut app, size, vec![]);
        assert_eq!(app.path, Some(path));
        assert!(app.thumbnail_view_open && !app.gallery_view_active());
        assert_eq!(app.pin_sidebar.offset, 3. * PITCH);
        let pos = center(&frame(&mut app, size, vec![]), "sub-3");
        for pressed in [true, false] {
            frame(
                &mut app,
                size,
                button(pos, pressed, egui::PointerButton::Secondary),
            );
        }
        frame(&mut app, size, vec![]);
        let output = frame(&mut app, size, vec![]);
        use crate::localization::{Language, Text};
        for action in [
            Text::ThumbnailOpen,
            Text::OpenNewTab,
            Text::OpenNewWindow,
            Text::CommandPasteFiles,
            Text::UnpinFolder,
            Text::CopyFolderLocation,
            Text::CommandRevealFile,
            Text::Properties,
        ] {
            let label = action.in_language(Language::English);
            assert!(
                output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree")
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(label)),
                "missing breadcrumb action {label}"
            );
        }
    }
}
