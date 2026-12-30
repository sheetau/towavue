//! An independent scroll surface in the grid's existing left gutter.
use egui::{Rect, pos2};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{
    AppEvent, Application, FolderIntent, UiAction, chrome,
    hover_help::HoverHelp,
    thumbnail_menu::{self, Action, Intent, Owner, Scope},
    thumbnail_view::swipe,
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
pub(super) fn grid_input(mut viewport: Rect) -> Rect {
    if let Some(rail) = bounds(viewport) {
        viewport.min.x = rail.right();
    }
    viewport
}

struct Label {
    name: String,
    top: f32,
    bottom: f32,
}

#[derive(Default)]
pub(super) struct Sidebar {
    offset: f32,
    gesture: Option<swipe::State>,
    wheel_active: bool,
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

    fn scroll(
        &mut self,
        ui: &egui::Ui,
        bounds: Rect,
        id: egui::Id,
        blocked: bool,
    ) -> egui::Response {
        let maximum = self.labels.last().map_or(0., |label| label.bottom + EDGE) - bounds.height();
        if maximum <= 0. {
            self.offset = 0.;
            self.gesture = None;
            self.wheel_active = false;
            return ui.interact(bounds, id, egui::Sense::hover());
        }
        let response = ui.interact(bounds, id, egui::Sense::drag());
        self.gesture.get_or_insert_default().update_vertical(
            &response,
            id,
            &mut self.offset,
            maximum,
            blocked,
        );
        // Never inherit a smoothed wheel tail from the media grid.
        if !blocked && ui.rect_contains_pointer(bounds) {
            ui.input_mut(|input| {
                if input.pointer.any_pressed() {
                    self.wheel_active = false;
                } else if input
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::MouseWheel { .. }))
                {
                    self.wheel_active = true;
                }
                let delta = std::mem::take(&mut input.smooth_scroll_delta.y);
                if self.wheel_active {
                    self.offset -= delta;
                }
            });
        } else {
            self.wheel_active = false;
        }
        self.offset = self.offset.clamp(0., maximum);
        response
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
                    occupied.max.y = occupied.bottom().min(occupied.top() + last.bottom);
                }
                ui.set_min_size(occupied.size());
                ui.set_max_size(occupied.size());
                ui.set_clip_rect(occupied.intersect(ui.clip_rect()));
                let id = ui.make_persistent_id("pinned-folders");
                let blocked = !enabled || egui::Popup::is_any_open(ctx);
                let response = state.scroll(ui, bounds, id, blocked);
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
                    if let Some(path) = path {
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
                    if hovered && !response.dragged() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let menu_open = blocked
                        && egui::Popup::is_id_open(ctx, egui::Popup::default_response_id(&card));
                    let drag_target = accepts_drop
                        && !blocked
                        && path.is_some_and(|path| crate::file_drop::transfer::pin(&card, path));
                    paint(
                        ui,
                        rect,
                        &label.name,
                        selected.as_ref() == path,
                        hovered || menu_open || drag_target,
                    );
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
                    if blocked {
                        continue;
                    }
                    let clicked = if state.gesture.is_some() {
                        swipe::clicked(&card)
                    } else {
                        card.clicked()
                    };
                    if clicked && (path.is_none() || (tab && card.double_clicked())) {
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
                assert!(state.gesture.is_some());
                assert_eq!(state.labels[0].top, 8.);
                let last = state.labels.last().expect("last label");
                assert!((short.height() - (last.bottom - state.offset) - 8.).abs() < 0.001);
                state.offset = 10.;
                state.scroll(ui, rail, ui.id().with(2), false);
                assert!(state.gesture.is_none());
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
        let gallery = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.angle < 0. && t.galley.text() == "Gallery" => {
                    Some(t.pos + vec2(t.galley.size().y / 2., -t.galley.size().x / 2.))
                }
                _ => None,
            })
            .expect("leading Gallery control");
        for pressed in [true, false] {
            frame(
                &mut app,
                size,
                button(gallery, pressed, egui::PointerButton::Primary),
            );
        }
        assert!(app.gallery_view_active());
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
        assert!(app.pin_sidebar.offset > 0.);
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
