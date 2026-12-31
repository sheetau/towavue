//! An independent scroll surface in the grid's existing left gutter.
use egui::{Rect, pos2};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{
    AppEvent, Application, FolderIntent, UiAction, chrome,
    hover_help::HoverHelp,
    thumbnail_menu::{self, Action, Intent, Owner, Scope},
};

const GAP: f32 = 10.;
const EDGE: f32 = 8.;
const PAD: f32 = chrome::ITEM_PADDING as f32;

pub(super) fn bounds(viewport: Rect) -> Option<Rect> {
    // Vertical padding scrolls with the labels. Clip only at the viewport edges.
    let mut rail = viewport;
    rail.min.x += EDGE;
    rail.max.x = rail.left() + crate::gallery_rail::WIDTH;
    (rail.is_positive()
        && crate::thumbnail_view::gallery_minimum_inset(viewport.width())
            >= rail.right() - viewport.left())
    .then_some(rail)
}

// Only pointer ownership changes. Grid layout still uses the whole viewport.
pub(super) fn grid_input(mut viewport: Rect, rail: Option<Rect>) -> Rect {
    if let Some(rail) = rail {
        viewport.min.x = rail.right();
    }
    viewport
}

struct Label {
    name: String,
    top: f32,
    bottom: f32,
}

const WHEEL_SECONDS: f64 = 0.18;

struct Motion {
    start: f64,
    from: f32,
    to: f32,
}

impl Motion {
    fn position(&self, now: f64) -> f32 {
        let t = ((now - self.start) / WHEEL_SECONDS).clamp(0., 1.) as f32;
        self.from + (self.to - self.from) * (1. - (1. - t).powi(3))
    }
}

struct Drag {
    owner: Owner,
    tab: bool,
    index: usize,
    origin: egui::Pos2,
    crossed: bool,
    frame: u64,
}

#[derive(Default)]
pub(super) struct Sidebar {
    offset: f32,
    motion: Option<Motion>,
    wheel_frame: Option<u64>,
    drag: Option<Drag>,
    pins: Arc<Vec<PathBuf>>,
    density: f32,
    labels: Vec<Label>,
}

impl Sidebar {
    fn measure(&mut self, ui: &egui::Ui, pins: Arc<Vec<PathBuf>>) {
        let gallery = crate::gallery::title(None, crate::localization::language(ui.ctx()));
        let density = ui.ctx().pixels_per_point();
        if Arc::ptr_eq(&pins, &self.pins)
            && density == self.density
            && self
                .labels
                .first()
                .is_some_and(|first| first.name == gallery)
        {
            return;
        }
        // A drag index is valid only for the measured pin order.
        self.drag = None;
        self.motion = None;
        self.density = density;
        self.pins = pins;
        let mut top = EDGE;
        self.labels = std::iter::once(gallery)
            .chain(
                self.pins
                    .iter()
                    .map(|path| crate::folder_navigation::folder_name(path)),
            )
            .map(|name| {
                let width = layout(ui, &name, chrome::FOREGROUND).size().x;
                let bottom = top + width + 2. * PAD;
                let label = Label { name, top, bottom };
                top = bottom + GAP;
                label
            })
            .collect();
    }

    fn maximum(&self, bounds: Rect) -> f32 {
        (self.labels.last().map_or(0., |label| label.bottom + EDGE) - bounds.height()).max(0.)
    }

    fn scroll(
        &mut self,
        ui: &egui::Ui,
        bounds: Rect,
        id: egui::Id,
        blocked: bool,
    ) -> egui::Response {
        let maximum = self.maximum(bounds);
        let response = ui.interact(bounds, id, egui::Sense::hover());
        if maximum <= 0. {
            self.offset = 0.;
            self.motion = None;
            return response;
        }
        self.offset = self.offset.clamp(0., maximum);
        let ctx = ui.ctx();
        let frame = ctx.cumulative_frame_nr();
        if self.wheel_frame == Some(frame) {
            return response;
        }
        let last = self.wheel_frame.replace(frame);
        if blocked
            || last.is_some_and(|f| frame > f + 1)
            || ui.input(|input| input.pointer.primary_down())
        {
            self.motion = None;
            return response;
        }
        let now = ui.input(|i| i.time);
        if let Some(motion) = &self.motion {
            self.offset = motion.position(now).clamp(0., maximum);
            if now - motion.start >= WHEEL_SECONDS {
                self.offset = motion.to.clamp(0., maximum);
                self.motion = None;
            }
        }
        // Clamp the destination before easing. Even a one-point remainder
        // occupies the entire duration of a detent.
        if let Some(distances) = crate::wheel_input::direct_scroll_distances(ui, bounds, true) {
            let previous = self.motion.as_ref().map_or(self.offset, |m| m.to);
            let target = distances.fold(previous, |p, delta| (p + delta).clamp(0., maximum));
            if previous != target {
                self.motion = Some(Motion {
                    start: now,
                    from: self.offset,
                    to: target,
                });
            }
        }
        if self.motion.is_some() {
            ctx.request_repaint();
        }
        response
    }

    pub(super) fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

    // Label zero is Gallery. Convert an insertion gap to the final row
    // occupied by the dragged folder, accounting for removal of its old row.
    fn insertion(&self, from: usize, y: f32) -> Option<(usize, f32)> {
        let gap = self
            .labels
            .partition_point(|label| (label.top + label.bottom) * 0.5 < y)
            .max(1);
        if gap == from || gap == from + 1 {
            return None;
        }
        let target = gap - usize::from(gap > from);
        Some((target, self.labels[gap - 1].bottom + GAP * 0.5))
    }
}

fn layout(ui: &egui::Ui, name: &str, color: egui::Color32) -> Arc<egui::Galley> {
    ui.painter().layout_no_wrap(
        name.to_owned(),
        egui::FontId::proportional(chrome::TEXT_MD),
        color,
    )
}

fn paint(ui: &egui::Ui, rect: Rect, name: &str, selected: bool, hovered: bool) {
    let color = if selected {
        chrome::FOREGROUND
    } else if hovered {
        chrome::MUTED
    } else {
        chrome::FAINT
    };
    let text = layout(ui, name, color);
    let pos = pos2(rect.center().x - text.size().y * 0.5, rect.bottom() - PAD);
    ui.painter().add(
        egui::epaint::TextShape::new(pos, text, color).with_angle(-std::f32::consts::FRAC_PI_2),
    );
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn pin_source_valid(&self, owner: Owner, tab: bool) -> bool {
        self.tabs.active_id() == Some(owner.tab)
            && self.media_generation == owner.instance
            && !self.modal_input_blocked()
            && !self.palette_open
            && !self
                .ui_context
                .as_ref()
                .is_some_and(egui::Popup::is_any_open)
            && if tab {
                self.gallery_active() && !self.showing_guide()
            } else {
                self.thumbnail_view_open
            }
    }

    pub(super) fn pin_drag_pointer(&self, ctx: &egui::Context) -> Option<egui::Pos2> {
        let drag = self.pin_sidebar.drag.as_ref()?;
        if !drag.crossed
            || self.pinned_folders().is_empty()
            || ctx.cumulative_frame_nr() > drag.frame + 1
            || !self.pin_source_valid(drag.owner, drag.tab)
        {
            return None;
        }
        ctx.input(|i| {
            (i.focused && i.pointer.primary_down())
                .then(|| i.pointer.interact_pos().unwrap_or(drag.origin))
        })
    }

    pub(super) fn open_pin_source(&mut self, owner: Owner, tab: bool, folder: Option<PathBuf>) {
        if !self.pin_source_valid(owner, tab) {
            return;
        }
        if let Some(path) = folder {
            if tab && self.pinned_folders().contains(&path) {
                self.request_folder_open(path, FolderIntent::GalleryPin(owner));
            }
        } else if tab {
            self.select_gallery_folder(None);
        } else if !self.gallery_view_active() {
            self.switch_thumbnail_source();
        }
    }

    pub(super) fn draw_pins(
        &mut self,
        ctx: &egui::Context,
        bounds: Rect,
        tab: bool,
        enabled: bool,
        actions: &mut Vec<UiAction>,
    ) -> Rect {
        egui::Area::new(egui::Id::new(("browser-pins", tab)))
            .order(egui::Order::Middle)
            .fade_in(false)
            .movable(false)
            .sense(egui::Sense::hover())
            .fixed_pos(bounds.min)
            .constrain(false)
            .show(ctx, |ui| {
                if !tab {
                    ctx.set_sublayer(
                        egui::LayerId::new(egui::Order::Middle, "thumbnail_view".into()),
                        ui.layer_id(),
                    );
                }
                let pins = self.pinned_folders();
                let selected = if tab {
                    self.gallery_folder.path.as_deref()
                } else if self.gallery_view_active() {
                    None
                } else {
                    self.browsing_folder()
                }
                .map(Path::to_owned);
                let labels = (enabled && !pins.is_empty()).then(|| self.original_labels());
                let background = enabled.then(|| self.background_menu()).flatten();
                let owner = self.thumbnail_view.menu_owner;
                let accepts_drop =
                    enabled && !tab && !self.gallery_view_active() && !self.reference_active();
                let scope = Scope::Pin { tab };
                let state = &mut self.pin_sidebar;
                state.measure(ui, pins);
                // Leave the empty gutter below a short list to the media grid.
                let mut occupied = bounds;
                if let Some(last) = state.labels.last() {
                    occupied.max.y = occupied.bottom().min(occupied.top() + last.bottom + EDGE);
                }
                ui.set_min_size(occupied.size());
                ui.set_max_size(occupied.size());
                ui.set_clip_rect(occupied.intersect(ui.clip_rect()));
                let id = ui.make_persistent_id("pinned-folders");
                let blocked = !enabled || egui::Popup::is_any_open(ctx);
                let response = state.scroll(ui, bounds, id, blocked);
                let frame = ctx.cumulative_frame_nr();
                let (press, release) =
                    crate::view_drag_button_positions(&response, egui::PointerButton::Primary);
                let point = release.or_else(|| ui.input(|i| i.pointer.interact_pos()));
                let cancelled = blocked
                    || crate::cursor::pointer_gestures_cancelled(ctx)
                    || ui.input(|i| {
                        !i.focused
                            || i.key_pressed(egui::Key::Escape)
                            || (!i.pointer.primary_down() && release.is_none())
                    });
                if cancelled
                    || state.drag.as_ref().is_some_and(|drag| {
                        Some(drag.owner) != owner || drag.tab != tab || frame > drag.frame + 1
                    })
                {
                    state.cancel_drag();
                }
                if !cancelled && let (Some(origin), Some(owner)) = (press, owner) {
                    let y = origin.y - bounds.top() + state.offset;
                    let index = state.labels.partition_point(|label| label.bottom < y);
                    if index > 0 && state.labels.get(index).is_some_and(|label| label.top <= y) {
                        state.drag = Some(Drag {
                            owner,
                            tab,
                            index,
                            origin,
                            crossed: false,
                            frame,
                        });
                    }
                }
                if let Some(drag) = &mut state.drag {
                    drag.crossed |= point.is_some_and(|p| p.distance_sq(drag.origin) > 36.);
                    let advance = drag.crossed && drag.frame != frame && release.is_none();
                    drag.frame = frame;
                    if advance && let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) {
                        // Only the press has to hit the label. Project the captured
                        // pointer onto the rail for both scrolling and dropping.
                        let projected = pos2(
                            bounds.center().x,
                            pointer.y.clamp(bounds.top(), bounds.bottom()),
                        );
                        let delta = crate::tab_drag::edge_scroll(ui, bounds, projected, 1);
                        let next = (state.offset - delta).clamp(0., state.maximum(bounds));
                        if next != state.offset {
                            state.offset = next;
                            ctx.request_repaint();
                        }
                    }
                }
                let dragging = state.drag.as_ref().filter(|d| d.crossed).map(|d| d.index);
                let first = state
                    .labels
                    .partition_point(|label| label.bottom <= state.offset);
                let end = state
                    .labels
                    .partition_point(|label| label.top < state.offset + bounds.height());
                let mut excluded = Vec::with_capacity(end - first);
                for index in first..end {
                    let label = &state.labels[index];
                    let path = index.checked_sub(1).map(|i| &state.pins[i]);
                    let mut rect = bounds;
                    rect.min.y = bounds.top() + label.top - state.offset;
                    rect.max.y = bounds.top() + label.bottom - state.offset;
                    let mut card = ui.interact(rect, id.with(path), egui::Sense::click());
                    if dragging.is_none()
                        && let Some(path) = path
                    {
                        card = card.help_path(path);
                    }
                    card.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            !blocked,
                            label.name.clone(),
                        )
                    });
                    let hovered = !blocked && card.hovered();
                    if hovered && dragging.is_none() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let menu_open = blocked
                        && egui::Popup::is_id_open(ctx, egui::Popup::default_response_id(&card));
                    let drag_target = accepts_drop
                        && !blocked
                        && path.is_some_and(|path| crate::file_drop::transfer::pin(&card, path));
                    let dragged = dragging == Some(index) && release.is_none();
                    let opacity = ui.opacity();
                    if dragged {
                        ui.multiply_opacity(0.5);
                    }
                    paint(
                        ui,
                        rect,
                        &label.name,
                        selected.as_ref() == path,
                        hovered || menu_open || drag_target,
                    );
                    if dragged {
                        ui.set_opacity(opacity);
                    }
                    excluded.push(rect);
                    if let (Some(path), Some(labels)) = (path, labels.as_ref())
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
                    if blocked || dragging.is_some() {
                        continue;
                    }
                    let clicked = card.clicked();
                    if !tab && path.is_none() && card.middle_clicked() {
                        actions.push(UiAction::Command(towavue_core::CommandId::OpenGallery));
                    } else if clicked && (path.is_none() || (tab && card.double_clicked())) {
                        if let Some(owner) = owner {
                            actions.push(UiAction::PinSource(owner, tab, path.cloned()));
                        }
                    } else if let Some(path) = path
                        && (clicked || card.middle_clicked())
                    {
                        actions.push(UiAction::ThumbnailMenu(Intent {
                            owner,
                            scope,
                            path: path.clone(),
                            action: if card.middle_clicked() {
                                Action::Tab
                            } else {
                                Action::Open
                            },
                        }));
                    }
                }
                if let Some(menu) = background {
                    menu.show(ui, &response, &excluded, actions);
                }
                if release.is_some() {
                    state.cancel_drag();
                }
                if let Some(from) = dragging
                    && let Some(point) = point.filter(|p| p.y.is_finite())
                    && let Some((target, y)) = state.insertion(
                        from,
                        (point.y - bounds.top()).clamp(0., bounds.height()) + state.offset,
                    )
                {
                    if release.is_some() {
                        let pins = state.pins.clone();
                        if Arc::ptr_eq(&pins, &self.pinned_folders()) {
                            self.move_folder_pin(pins[from - 1].clone(), pins[target - 1].clone());
                        }
                    } else if bounds.height() >= 2. {
                        let y = (bounds.top() + y - state.offset)
                            .clamp(bounds.top() + 1., bounds.bottom() - 1.);
                        ui.painter().rect_filled(
                            Rect::from_center_size(pos2(bounds.center().x, y), egui::vec2(20., 2.)),
                            0,
                            chrome::FOREGROUND,
                        );
                    }
                }
                occupied
            })
            .inner
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_export::tests::frame;
    use egui::vec2;
    use std::time::Instant;
    use towavue_core::{MediaKind, PlaybackState};

    use std::time::Duration;

    #[test]
    fn compact_rail_hugs_rotated_text_and_only_scrolls_on_overflow() {
        let ctx = crate::fonts::test_context();
        ctx.global_style_mut(chrome::style);
        let mut state = Sidebar::default();
        for density in [1., 1.25, 2.] {
            ctx.set_pixels_per_point(density);
            let viewport = Rect::from_min_size(pos2(0., 25.), vec2(480., 400.));
            let rail = bounds(viewport).expect("rail");
            assert_eq!(rail.width(), 20.);
            assert_eq!(rail.min, pos2(8., 25.));
            assert_eq!(rail.bottom(), 425.);
            let pins = Arc::new(vec![PathBuf::from("Short"), PathBuf::from("Long folder")]);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                state.measure(ui, pins.clone());
                assert_eq!(state.labels[1].top - state.labels[0].bottom, GAP);
                let mut short = rail;
                short.max.y = short.top() + 20.;
                state.offset = f32::MAX;
                state.scroll(ui, short, ui.id().with(1), false);
                assert_eq!(state.labels[0].top, 8.);
                let last = state.labels.last().expect("last label");
                assert!((short.height() - (last.bottom - state.offset) - 8.).abs() < 0.001);
                state.offset = 10.;
                state.scroll(ui, rail, ui.id().with(2), false);
                assert!(state.motion.is_none());
                assert_eq!(state.offset, 0.);
                for (index, label) in state.labels.iter().enumerate() {
                    let mut rect = rail;
                    rect.min.y += label.top;
                    rect.max.y = rail.top() + label.bottom;
                    paint(ui, rect, &label.name, index == 0, index == 1);
                }
            });
            let lines: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) => Some(t),
                    _ => None,
                })
                .collect();
            assert_eq!(lines.len(), 3);
            for ((line, label), color) in lines.iter().zip(&state.labels).zip([
                chrome::FOREGROUND,
                chrome::MUTED,
                chrome::FAINT,
            ]) {
                assert_eq!(line.angle, -std::f32::consts::FRAC_PI_2);
                assert_eq!(line.fallback_color, color);
                assert!((line.pos.x + line.galley.size().y * 0.5 - rail.center().x).abs() < 0.01);
                assert!((label.bottom - label.top - line.galley.size().x - 14.).abs() < 0.01);
            }
        }
    }

    #[test]
    fn middle_click_gallery_opens_the_tab_only_from_browser_views() {
        let Some(root) = crate::tests::isolated_test_root(
            "pin_sidebar::tests::middle_click_gallery_opens_the_tab_only_from_browser_views",
        ) else {
            return;
        };
        let size = vec2(900., 500.);
        let path = root.join("image.bmp");
        crate::tab_transfer::tests::bitmap(&path);
        for gallery_view in [false, true] {
            let mut app = Application::new(None, |_| {}).expect("app");
            let ctx = crate::fonts::test_context();
            ctx.enable_accesskit();
            ctx.global_style_mut(chrome::style);
            app.ui_context = Some(ctx);
            let existing = app.tabs.gallery().expect("initial Gallery");
            if !gallery_view {
                app.tabs.take_gallery(existing);
            }
            app.set_folder_pin(root.clone(), true);
            let media = crate::tab_transfer::tests::install(
                &mut app,
                path.clone(),
                crate::tab_transfer::tests::decoded(false),
            );
            app.thumbnail_view_open = true;
            app.thumbnail_header.set_gallery(gallery_view);
            let middle_click = |app: &mut Application<_>| {
                for _ in 0..3 {
                    frame(app, size, vec![]);
                }
                let pos = gallery_center(&frame(app, size, vec![]));
                for pressed in [true, false] {
                    frame(app, size, button(pos, pressed, egui::PointerButton::Middle));
                }
            };
            middle_click(&mut app);
            assert!(app.gallery_active());
            assert_eq!(app.tabs.tab_ids().count(), 2);
            assert!(app.tabs.tab_ids().any(|tab| tab == media));
            if gallery_view {
                assert_eq!(app.tabs.active_id(), Some(existing));
            }
            app.select_gallery_folder(Some(root.clone()));
            let active = app.tabs.active_id();
            middle_click(&mut app);
            assert_eq!(app.tabs.active_id(), active);
            assert_eq!(app.tabs.tab_ids().count(), 2);
            assert_eq!(app.gallery_folder.path.as_ref(), Some(&root));
        }
    }

    #[test]
    fn gallery_pin_switches_source_then_opens_folder_view_in_place() {
        let Some(root) = crate::tests::isolated_test_root(
            "pin_sidebar::tests::gallery_pin_switches_source_then_opens_folder_view_in_place",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let ctx = crate::fonts::test_context();
        ctx.enable_accesskit();
        ctx.global_style_mut(chrome::style);
        app.ui_context = Some(ctx);
        let size = vec2(900., 500.);
        let folder = root.join("album");
        std::fs::create_dir(&folder).expect("folder");
        let path = folder.join("first.bmp");
        crate::tab_transfer::tests::bitmap(&path);
        app.set_folder_pin(folder.clone(), true);
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let pos = center(&frame(&mut app, size, vec![]), "album");
        let count = app.tabs.tab_ids().count();
        for i in 0..2 {
            for pressed in [true, false] {
                frame(
                    &mut app,
                    size,
                    button(pos, pressed, egui::PointerButton::Primary),
                );
            }
            if i == 0 {
                assert_eq!(app.gallery_folder.path.as_ref(), Some(&folder));
                assert!(app.gallery_active());
            }
        }
        assert!(matches!(
            app.pending_folder,
            Some((_, FolderIntent::GalleryPin(_)))
        ));
        let deadline = Instant::now() + Duration::from_secs(12);
        while app.pending_folder.is_some() {
            app.finish_folder_load();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.tabs.tab_ids().count(), count);
        assert_eq!(app.path, Some(path));
        assert!(app.thumbnail_view_open && !app.gallery_view_active());
        for _ in 0..4 {
            frame(&mut app, size, vec![]);
        }
        let output = frame(&mut app, size, vec![]);
        let gallery = gallery_center(&output);
        for pressed in [true, false] {
            frame(
                &mut app,
                size,
                button(gallery, pressed, egui::PointerButton::Primary),
            );
        }
        assert!(app.gallery_view_active());
        app.set_folder_pin(folder, false);
        let output = frame(&mut app, size, vec![]);
        assert!(app.thumbnail_view.pin_bounds.is_none());
        assert!(!output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.angle < 0. && t.galley.text()=="Gallery")));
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
    // The source selector and the tab can have the same accessible name.
    fn gallery_center(output: &egui::FullOutput) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.angle < 0. && t.galley.text() == "Gallery" => {
                    Some(t.pos + vec2(t.galley.size().y / 2., -t.galley.size().x / 2.))
                }
                _ => None,
            })
            .expect("leading Gallery control")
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
    fn short_and_long_wheel_distances_follow_the_same_timing() {
        for (start, end) in [(0., 1.), (60., 0.), (0., 120.), (121., 120.)] {
            let motion = Motion {
                start: 0.,
                from: start,
                to: end,
            };
            for step in 0..=10 {
                let t = f64::from(step) / 10.;
                let fraction = (motion.position(t * WHEEL_SECONDS) - start) / (end - start);
                assert!((fraction - (1. - (1. - t as f32).powi(3))).abs() < 0.00001);
            }
        }
    }

    #[test]
    fn pin_drag_previews_gaps_and_moves_only_on_valid_release() {
        let Some(root) = crate::tests::isolated_test_root(
            "pin_sidebar::tests::pin_drag_previews_gaps_and_moves_only_on_valid_release",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let ctx = crate::fonts::test_context();
        ctx.enable_accesskit();
        ctx.global_style_mut(chrome::style);
        app.ui_context = Some(ctx.clone());
        let size = vec2(900., 500.);
        let pins = ["first", "second", "third"].map(|name| root.join(name));
        for pin in &pins {
            app.set_folder_pin(pin.clone(), true);
        }
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let output = frame(&mut app, size, vec![]);
        let first = center(&output, "first");
        let second = center(&output, "second");
        let third = center(&output, "third");
        let gallery = gallery_center(&output);
        assert!(gallery.y < first.y && (gallery.x - first.x).abs() < 1.);
        let after = third + vec2(540., 6.);
        let primary = egui::PointerButton::Primary;
        let marker = |output: &egui::FullOutput| {
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.fill == chrome::FOREGROUND && r.rect.size() == vec2(20., 2.) =>
                {
                    Some(r.rect.center())
                }
                _ => None,
            })
        };
        for cancel in [true, false] {
            frame(&mut app, size, button(first, true, primary));
            for p in [gallery, first - vec2(0., 8.), second - vec2(0., 6.)] {
                let preview = frame(&mut app, size, vec![egui::Event::PointerMoved(p)]);
                assert!(
                    marker(&preview).is_none(),
                    "unexpected gap at {p:?} for {first:?}"
                );
            }
            let preview = frame(&mut app, size, vec![egui::Event::PointerMoved(after)]);
            let line = marker(&preview).expect("gap after last pin");
            assert_eq!(line.x, third.x);
            assert!(line.y > after.y);
            assert_eq!(app.pin_drag_pointer(&ctx), Some(after));
            let outside = frame(
                &mut app,
                size,
                vec![egui::Event::PointerMoved(pos2(-30., after.y))],
            );
            assert_eq!(marker(&outside), Some(line));
            assert_eq!(app.pinned_folders().as_slice(), pins.as_slice());
            if cancel {
                frame(
                    &mut app,
                    size,
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            frame(&mut app, size, button(pos2(-30., after.y), false, primary));
            assert!(app.pin_drag_pointer(&ctx).is_none());
            if cancel {
                assert_eq!(app.pinned_folders().as_slice(), pins.as_slice());
            }
        }
        assert_eq!(
            app.pinned_folders().as_slice(),
            [pins[1].clone(), pins[2].clone(), pins[0].clone()]
        );
        assert!(app.gallery_folder.path.is_none());
        assert_eq!(app.pin_sidebar.offset, 0.);

        for i in 0..20 {
            app.set_folder_pin(root.join(format!("album-{i}")), true);
        }
        for _ in 0..3 {
            frame(&mut app, size, vec![]);
        }
        let output = frame(&mut app, size, vec![]);
        let start = center(&output, "second");
        let rail = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.angle < 0. && t.galley.text() == "second" => {
                    Some(s.clip_rect)
                }
                _ => None,
            })
            .expect("rail");
        frame(&mut app, size, button(start, true, primary));
        let bottom = pos2(550., rail.bottom() - 3.);
        frame(&mut app, size, vec![egui::Event::PointerMoved(bottom)]);
        let offset = app.pin_sidebar.offset;
        frame(&mut app, size, vec![]);
        assert!(offset > 0. && app.pin_sidebar.offset > offset);
        let before = app.pin_sidebar.offset;
        let top = pos2(550., rail.top() + 3.);
        frame(&mut app, size, vec![egui::Event::PointerMoved(top)]);
        assert!(app.pin_sidebar.offset < before);
        frame(&mut app, size, button(top, false, primary));
        assert_eq!(app.pinned_folders()[0], pins[1]);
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
        let hovered = frame(&mut app, size, vec![egui::Event::PointerMoved(pos)]);
        assert_eq!(
            hovered.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
        let rail = hovered
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.angle < 0. && t.galley.text() == "Gallery" => {
                    Some((s.clip_rect, t))
                }
                _ => None,
            })
            .expect("Gallery rail");
        // The title begins after eight points of scrollable space and seven of padding.
        assert!((rail.1.pos.y - rail.1.galley.size().x - rail.0.top() - 15.).abs() < 0.01);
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
        assert_eq!(app.pin_sidebar.offset, 0.);
        frame(&mut app, size, vec![]);
        assert!(app.pin_sidebar.offset > 0. && app.pin_sidebar.offset < 8.);
        for _ in 0..12 {
            frame(&mut app, size, vec![]);
        }
        assert_eq!(app.pin_sidebar.offset, 8.);
        app.pin_sidebar.offset = 105.;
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
        std::fs::create_dir(root.join("sub-4")).expect("inactive folder");
        let path = folder.join("file.bmp");
        crate::tab_transfer::tests::bitmap(&path);
        app.pin_sidebar.offset = 130.;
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
        assert_eq!(app.pin_sidebar.offset, 130.);
        let pos = center(&frame(&mut app, size, vec![]), "sub-4");
        for pressed in [true, false] {
            frame(
                &mut app,
                size,
                button(pos, pressed, egui::PointerButton::Secondary),
            );
        }
        frame(&mut app, size, vec![]);
        let output = frame(
            &mut app,
            size,
            vec![egui::Event::PointerMoved(pos2(750., 300.))],
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text()=="sub-4" && t.angle<0. && t.fallback_color==chrome::MUTED)),
            "the context menu keeps its inactive pin highlighted"
        );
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
