use super::*;
use crate::hover_help::HoverHelp;
use egui::{Rect, Sense, Ui, Vec2};
use towavue_runtime_windows::ViewPreference;

pub(super) const POSITIONS: [CommandId; 4] = [
    CommandId::FilmstripBottom,
    CommandId::FilmstripTop,
    CommandId::FilmstripLeft,
    CommandId::FilmstripRight,
];
const GAP: f32 = 10.;
const MIN: f32 = 48.;
const MAX: f32 = 144.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Settings {
    pub visible: bool,
    pub filtered: bool,
    pub extent: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            visible: false,
            filtered: false,
            extent: 96.,
        }
    }
}

#[derive(Default)]
pub(super) struct Filmstrip {
    pub defaults: Arc<std::sync::Mutex<Settings>>,
    pub tabs: BTreeMap<TabId, Settings>,
    pub position: u16,
    pub count: usize,
    listing: Option<egui::Id>,
    source: Option<egui::Id>,
    indices: Vec<usize>,
    current: Option<usize>,
    anchor: usize,
    shift: f32,
    reset: bool,
    pending: Option<egui::Id>,
    centering: bool,
    wheel_tail: f32,
    last_step: Option<(u64, f64)>,
    resize_start: Option<(f32, f32)>,
    swipe: thumbnail_view::swipe::State,
}

struct Band {
    media: Rect,
    strip: Rect,
    handle: Rect,
    axis: usize,
    sign: f32,
    extent: f32,
    maximum: f32,
}

impl Band {
    fn new(bounds: Rect, side: CommandId, extent: f32, density: f32, grab: f32) -> Self {
        let axis = usize::from(matches!(
            side,
            CommandId::FilmstripLeft | CommandId::FilmstripRight
        ));
        let near = matches!(side, CommandId::FilmstripTop | CommandId::FilmstripLeft);
        let cross = 1 - axis;
        let maximum = (MAX / density)
            .floor()
            .clamp(MIN, MAX)
            .min((bounds.size()[cross] - GAP * 2. - MIN).max(0.));
        let extent = extent.clamp(MIN.min(maximum), maximum);
        let size = (extent + GAP * 2.).min(bounds.size()[cross]);
        let mut media = bounds;
        let mut strip = bounds;
        if near {
            media.min[cross] += size;
            strip.max[cross] = media.min[cross];
        } else {
            media.max[cross] -= size;
            strip.min[cross] = media.max[cross];
        }
        let mut handle = strip;
        if near {
            handle.min[cross] = strip.max[cross] - 2. * grab;
        } else {
            handle.max[cross] = strip.min[cross] + 2. * grab;
        }
        Self {
            media,
            strip,
            handle,
            axis,
            sign: if near { 1. } else { -1. },
            extent,
            maximum,
        }
    }

    fn length(&self, size: Vec2) -> f32 {
        let ratio = size[self.axis] / size[1 - self.axis].max(1.);
        (self.extent * ratio).clamp(24_f32.min(self.extent), self.extent * 1.6)
    }

    fn rect(&self, center: f32, length: f32) -> Rect {
        let mut size = Vec2::splat(self.extent);
        size[self.axis] = length;
        let mut pos = self.strip.center();
        pos[self.axis] = center;
        Rect::from_center_size(pos, size)
    }
}

fn fitted_texture(card: Rect, size: Vec2) -> Rect {
    Rect::from_center_size(card.center(), size * (card.size() / size).min_elem())
}

impl Filmstrip {
    pub fn seed(&mut self, tab: TabId) -> &mut Settings {
        self.tabs
            .entry(tab)
            .or_insert_with(|| *self.defaults.lock().expect("filmstrip defaults"))
    }

    fn settings(&self, tab: Option<TabId>) -> Settings {
        tab.and_then(|id| self.tabs.get(&id))
            .copied()
            .unwrap_or_else(|| *self.defaults.lock().expect("filmstrip defaults"))
    }

    pub fn recenter(&mut self) {
        self.pending = None;
        self.centering = false;
        self.wheel_tail = 0.;
        self.reset = true;
        self.shift = 0.;
        self.swipe = Default::default();
    }

    pub fn scroll_home(&mut self) {
        self.centering = self.current.is_some();
        self.wheel_tail = 0.;
        self.swipe = Default::default();
    }

    pub fn select(&mut self, tab: TabId, path: &Path) {
        self.pending = Some(egui::Id::new((Some(tab), Some(path))));
    }

    fn sync(
        &mut self,
        snapshot: Option<&FolderSnapshot>,
        path: Option<&Path>,
        kind: MediaKind,
        tab: Option<TabId>,
    ) {
        let filtered = self.settings(tab).filtered;
        let Some(snapshot) = snapshot else {
            self.listing = None;
            self.recenter();
            self.source = None;
            self.indices.clear();
            self.count = 0;
            self.current = None;
            return;
        };
        // Snapshots are immutable. Reuse the Shell-order projection between
        // repaints, even when the same folder is playing a video.
        let key = egui::Id::new((
            &snapshot.folder_path,
            snapshot.generation,
            snapshot.captured_at,
            snapshot.items.len(),
            kind,
            filtered,
        ));
        let changed = self.listing != Some(key);
        if changed {
            self.listing = Some(key);
            self.indices.clear();
            self.count = 0;
            for (index, item) in snapshot.items.iter().enumerate() {
                self.count += usize::from(item.kind == kind);
                if !filtered || item.kind == kind {
                    self.indices.push(index);
                }
            }
        }
        let source = egui::Id::new((tab, path));
        if changed || self.source != Some(source) {
            // A same-folder refresh can land between press and the first
            // drag delta. Preserve the gesture if the anchor did not move.
            let centered = self.current == Some(self.anchor) && self.shift == 0.;
            self.current = self
                .indices
                .iter()
                .position(|&i| Some(snapshot.items[i].path.as_path()) == path);
            if self.pending == Some(source)
                && self.current.is_some()
                && self.anchor < self.indices.len()
            {
                self.pending = None;
                self.scroll_home();
            } else if self.source != Some(source)
                || self.anchor >= self.indices.len()
                || (centered && self.current != Some(self.anchor))
            {
                self.recenter();
            }
            self.centering &= self.current.is_some();
            self.source = Some(source);
        }
    }

    fn resize(&mut self, ui: &Ui, band: &Band, enabled: bool, tab: TabId) -> bool {
        if !enabled || band.maximum <= MIN {
            self.resize_start = None;
            return false;
        }
        let cross = 1 - band.axis;
        let response = ui.interact(band.handle, ui.id().with("filmstrip-size"), Sense::DRAG);
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(if cross == 1 {
                egui::CursorIcon::ResizeVertical
            } else {
                egui::CursorIcon::ResizeHorizontal
            });
        }
        let opacity = chrome::resize_highlight(
            ui.ctx(),
            response.id,
            response.hovered(),
            response.dragged(),
        );
        if opacity > 0. {
            let mut line = band.handle;
            if band.sign > 0. {
                line.min[cross] = line.max[cross] - chrome::RESIZE_LINE;
            } else {
                line.max[cross] = line.min[cross] + chrome::RESIZE_LINE;
            }
            ui.painter()
                .rect_filled(line, 0., chrome::FOREGROUND.gamma_multiply(opacity));
        }
        if response.dragged() || response.drag_stopped() {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            if let Some(p) = pointer {
                let (origin, start) = *self.resize_start.get_or_insert_with(|| {
                    (
                        ui.input(|i| i.pointer.press_origin()).unwrap_or(p)[cross],
                        band.extent,
                    )
                });
                let extent = (start + band.sign * (p[cross] - origin))
                    .round()
                    .clamp(MIN, band.maximum);
                let settings = self.seed(tab);
                if settings.extent != extent {
                    settings.extent = extent;
                    ui.ctx().request_repaint();
                }
            }
        }
        if response.drag_stopped() {
            return self.resize_start.take().is_some();
        }
        if !response.dragged() {
            self.resize_start = None;
        }
        false
    }

    // Keep a card-relative scroll origin. An asynchronous texture changing
    // size outside the viewport cannot move the anchor or require reflow.
    fn cards(
        &mut self,
        band: &Band,
        snapshot: &FolderSnapshot,
        view: &thumbnail_view::ThumbnailView,
        delta: f32,
        ctx: &egui::Context,
    ) -> Vec<(usize, Rect)> {
        if self.indices.is_empty() || band.extent <= 0. {
            return vec![];
        }
        let length = |index: usize| {
            let item = &snapshot.items[self.indices[index]];
            band.length(view.filmstrip_texture(&item.path).map_or(
                Vec2::splat(1.),
                |(tex, uv, _)| {
                    if item.kind == MediaKind::Audio {
                        egui::vec2(240., 160.)
                    } else {
                        tex.size_vec2() * uv.size()
                    }
                },
            ))
        };
        // Advance once per frame, including when egui repeats a layout pass.
        // Keep wheel travel in points so a newly loaded image cannot change it.
        let frame = ctx.cumulative_frame_nr();
        if self.last_step.is_none_or(|(last, _)| last != frame) {
            let now = ctx.input(|i| i.time);
            let dt = self
                .last_step
                .map_or(1. / 60., |(_, t)| (now - t).clamp(0., 0.05));
            self.last_step = Some((frame, now));
            let fraction = (1. - (-dt / 0.055).exp()) as f32;
            let tolerance = 0.5 / ctx.pixels_per_point();
            if let Some(target) = self.current.filter(|_| self.centering) {
                // A filename click can span an entire library. Skip distant
                // cards by index and resolve only the final stretch in points.
                let distance = self.anchor.abs_diff(target);
                if distance > 64 {
                    let step = ((distance as f32 * fraction) as usize).max(1).min(distance);
                    self.anchor = if target > self.anchor {
                        self.anchor + step
                    } else {
                        self.anchor - step
                    };
                    self.shift = 0.;
                } else {
                    let mut remaining = -self.shift;
                    if distance > 0 {
                        let inner = self.anchor.min(target) + 1..self.anchor.max(target);
                        let travel = (length(self.anchor) + length(target)) * 0.5
                            + inner.map(length).sum::<f32>()
                            + GAP * distance as f32;
                        remaining += if target > self.anchor {
                            travel
                        } else {
                            -travel
                        };
                    }
                    if remaining.abs() <= tolerance {
                        self.anchor = target;
                        self.shift = 0.;
                        self.centering = false;
                    } else {
                        self.shift += remaining * fraction;
                    }
                }
            }
            let step = if self.wheel_tail.abs() <= tolerance {
                self.wheel_tail
            } else {
                // Idle time before a detent is not animation time.
                let dt = dt.min(f64::from(ctx.input(|i| i.stable_dt))).min(1. / 30.);
                self.wheel_tail * (1. - (-dt / 0.055).exp()) as f32
            };
            self.shift += step;
            self.wheel_tail -= step;
            if self.centering || self.wheel_tail != 0. {
                ctx.request_repaint();
            }
        }
        self.shift += delta;
        let mut width = length(self.anchor);
        while self.shift.abs() > 0. {
            let direction = if self.shift > 0. { 1 } else { -1 };
            let Some(next) = self
                .anchor
                .checked_add_signed(direction)
                .filter(|&i| i < self.indices.len())
            else {
                self.shift = 0.;
                self.wheel_tail = 0.;
                self.swipe.stop_at_edge();
                break;
            };
            let adjacent = length(next);
            let step = (width + adjacent) * 0.5 + GAP;
            if self.shift.abs() <= step * 0.5 {
                break;
            }
            self.shift -= step.copysign(self.shift);
            self.anchor = next;
            width = adjacent;
        }
        self.swipe.limit_strip_coast(ctx, |travel| {
            // Only measure cards within reach of this flick, starting at the
            // current anchor. The first and last centers are the scroll limits.
            let direction = if travel > 0. { 1 } else { -1 };
            let mut remaining = -self.shift * travel.signum();
            let mut index = self.anchor;
            let mut previous = width;
            while remaining < travel.abs() {
                let Some(next) = index
                    .checked_add_signed(direction)
                    .filter(|&i| i < self.indices.len())
                else {
                    break;
                };
                let adjacent = length(next);
                remaining += (previous + adjacent) * 0.5 + GAP;
                previous = adjacent;
                index = next;
            }
            remaining
        });
        let center = band.strip.center()[band.axis] - self.shift;
        let mut cards = vec![(self.anchor, band.rect(center, width))];
        for direction in [-1isize, 1] {
            let mut index = self.anchor;
            let mut edge = center + (width * 0.5 + GAP) * direction as f32;
            while edge >= band.strip.min[band.axis] && edge <= band.strip.max[band.axis] {
                let Some(next) = index
                    .checked_add_signed(direction)
                    .filter(|&i| i < self.indices.len())
                else {
                    break;
                };
                index = next;
                let size = length(index);
                cards.push((index, band.rect(edge + size * 0.5 * direction as f32, size)));
                edge += (size + GAP) * direction as f32;
            }
        }
        cards
    }

    #[expect(clippy::too_many_arguments)]
    fn show(
        &mut self,
        ui: &mut Ui,
        band: &Band,
        snapshot: &FolderSnapshot,
        view: &thumbnail_view::ThumbnailView,
        deleted: Option<&Path>,
        requests: &mut Vec<(PathBuf, MediaKind)>,
        actions: &mut Vec<UiAction>,
    ) {
        if self.indices.is_empty() || band.extent <= 0. {
            return;
        }
        let mut body = band.strip;
        let cross = 1 - band.axis;
        if band.sign > 0. {
            body.max[cross] = band.handle.min[cross];
        } else {
            body.min[cross] = band.handle.max[cross];
        }
        let surface = ui.interact(body, ui.id().with("swipe"), Sense::DRAG);
        let reset = std::mem::take(&mut self.reset);
        if reset {
            self.anchor = self.current.unwrap_or_default();
            self.shift = 0.;
        }
        let enabled = ui.is_enabled() && !egui::Popup::is_any_open(ui.ctx());
        if self
            .last_step
            .is_none_or(|(last, _)| last != ui.ctx().cumulative_frame_nr())
        {
            if let Some(events) = wheel_input::direct_scroll_distances(ui, body, enabled && !reset)
            {
                for distance in events {
                    self.centering = false;
                    if distance * self.wheel_tail < 0. {
                        self.wheel_tail = 0.;
                    }
                    self.wheel_tail += distance;
                }
            } else {
                self.wheel_tail = 0.;
            }
        }
        if ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| body.contains(p))
        }) {
            self.centering = false;
        }
        let drag = self.swipe.strip_delta(
            &surface,
            surface.id.with((self.source, band.axis)),
            band.axis,
            reset || !enabled,
        );
        let cards = self.cards(band, snapshot, view, drag, ui.ctx());
        let mut badges = Vec::new();
        let mut outline = None;
        for (index, rect) in cards {
            let item = &snapshot.items[self.indices[index]];
            let held = deleted == Some(item.path.as_path());
            if !held {
                requests.push((item.path.clone(), item.kind));
            }
            let mut image = None;
            if let Some((texture, uv, duration)) = view.filmstrip_texture(&item.path) {
                let target = if item.kind == MediaKind::Audio {
                    ui.painter().rect_filled(rect, 0., chrome::BORDER);
                    Rect::from_center_size(
                        rect.center(),
                        egui::vec2(rect.width(), rect.height() * 2. / 3.),
                    )
                } else {
                    let size = texture.size_vec2() * uv.size();
                    let target = fitted_texture(rect, size);
                    image = Some(target);
                    transparency::thumbnail(ui.painter(), target);
                    target
                };
                ui.painter().image(
                    texture.id(),
                    target,
                    uv,
                    thumbnail_view::thumbnail_tint(item.kind),
                );
                if let Some(duration) = duration {
                    badges.push((rect, duration));
                }
            } else {
                ui.painter().rect_filled(rect, 0., chrome::BORDER);
            }
            if Some(index) == self.current {
                outline = Some(thumbnail_view::thumbnail_outline(
                    rect,
                    image,
                    ui.pixels_per_point(),
                ));
            }
            let response = ui
                .interact(rect, ui.id().with(&item.path), Sense::CLICK)
                .help_path(&item.path);
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    response.enabled(),
                    Some(index) == self.current,
                    display_name(&item.path),
                )
            });
            if held {
                continue;
            }
            thumbnail_menu::show(
                ui,
                &response,
                &item.path,
                thumbnail_menu::Scope::ThumbnailView,
                view.menu_owner,
                actions,
            );
            if thumbnail_view::swipe::clicked(&response) {
                actions.push(if thumbnail_view::click_modifiers(&response).ctrl {
                    UiAction::OpenThumbnailViewWindow(item.path.clone())
                } else {
                    UiAction::OpenThumbnailViewMedia(item.path.clone(), false)
                });
            } else if response.middle_clicked() {
                actions.push(UiAction::OpenThumbnailViewMedia(item.path.clone(), true));
            }
        }
        // On very narrow cards a badge may extend into the next cell.
        // Keep the paint order independent of which card anchors the strip.
        for (rect, duration) in badges {
            thumbnail_view::draw_duration(ui, rect, duration, true);
        }
        if let Some(rect) = outline {
            ui.painter().rect_stroke(
                rect,
                0.,
                egui::Stroke::new(1., chrome::FOREGROUND),
                egui::StrokeKind::Outside,
            );
        }
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn strip_settings(&self) -> Settings {
        self.filmstrip.settings(self.tabs.active_id())
    }

    // Update just the changed field: another tab can own newer values for the others.
    pub(super) fn change_strip_setting(&mut self, update: impl Fn(&mut Settings)) {
        if let Some(id) = self.tabs.active_id() {
            update(self.filmstrip.seed(id));
        }
        update(&mut self.filmstrip.defaults.lock().expect("filmstrip defaults"));
    }

    pub(super) fn shows_filmstrip(&self) -> bool {
        self.strip_settings().visible
            && self.media_kind.is_some()
            && self.path.is_some()
            && !self.reference_active()
            && !self.keyboard_settings_active()
    }

    pub(super) fn prepare_filmstrip(&mut self) -> Option<Arc<FolderSnapshot>> {
        if !self.shows_filmstrip() || self.thumbnail_view_open {
            return None;
        }
        let deleted = self
            .displayed_tab
            .and_then(|tab| self.deleted_sources.get(&tab));
        let held = deleted.map(|d| {
            self.thumbnail_view
                .deleted_snapshot(d, self.folder_snapshot.as_ref())
        });
        if deleted.is_none() {
            self.thumbnail_view.set_held_deleted(None);
        }
        self.filmstrip.sync(
            held.as_deref().or(self.folder_snapshot.as_ref()),
            self.path.as_deref(),
            self.media_kind?,
            self.tabs.active_id(),
        );
        held
    }

    pub(super) fn draw_filmstrip(
        &mut self,
        root: &mut Ui,
        bounds: Rect,
        held: Option<&FolderSnapshot>,
        requests: &mut Vec<(PathBuf, MediaKind)>,
        actions: &mut Vec<UiAction>,
    ) -> Rect {
        let side = self.filmstrip_position();
        let band = Band::new(
            bounds,
            side,
            self.strip_settings().extent,
            root.ctx().pixels_per_point(),
            root.style().interaction.resize_grab_radius_side,
        );
        if self.thumbnail_view_open {
            self.filmstrip.resize_start = None;
            return band.media;
        }
        let mut ui = root.new_child(
            egui::UiBuilder::new()
                .id_salt("media-filmstrip")
                .max_rect(band.strip),
        );
        ui.shrink_clip_rect(band.strip);
        let enabled =
            !self.modal_input_blocked() && !self.palette_open && !self.file_drop.pointer.is_local();
        if !enabled {
            ui.disable();
        }
        if let Some(tab) = self.tabs.active_id()
            && self.filmstrip.resize(
                &ui,
                &band,
                enabled && !egui::Popup::is_any_open(ui.ctx()),
                tab,
            )
        {
            let extent = self.strip_settings().extent;
            self.change_strip_setting(|s| s.extent = extent);
            self.remember_preference(ViewPreference::FilmstripExtent, extent as u16);
        }
        if let Some(snapshot) = held.or(self.folder_snapshot.as_ref()) {
            let deleted = held.and(self.path.as_deref());
            self.filmstrip.show(
                &mut ui,
                &band,
                snapshot,
                &self.thumbnail_view,
                deleted,
                requests,
                actions,
            );
        }
        band.media
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, pos2, vec2};

    #[test]
    fn four_edges_swap_axes_and_bound_extreme_shapes() {
        let screen = Rect::from_min_size(pos2(0., 32.), vec2(840., 520.));
        for (side, axis, near) in [
            (CommandId::FilmstripBottom, 0, false),
            (CommandId::FilmstripTop, 0, true),
            (CommandId::FilmstripLeft, 1, true),
            (CommandId::FilmstripRight, 1, false),
        ] {
            let band = Band::new(screen, side, 96., 1., 3.);
            assert_eq!(band.axis, axis);
            assert_eq!(band.strip.size()[1 - axis], 116.);
            assert_eq!(band.strip.union(band.media), screen);
            assert_eq!(band.strip.min[1 - axis] == screen.min[1 - axis], near);
            let mut extreme = Vec2::splat(1.);
            extreme[axis] = 1000.;
            assert_eq!(band.length(extreme), 96. * 1.6);
            assert_eq!(band.length(Vec2::splat(1.) / extreme), 24.);
            assert_eq!(band.length(Vec2::splat(32.)), 96.);
            assert_eq!(Band::new(screen, side, 144., 2., 3.).extent, 72.);
        }
    }

    #[test]
    fn outline_follows_the_fitted_texture_on_both_axes_at_half_pixels() {
        for density in [1., 1.25, 1.5, 2.] {
            for size in [vec2(100., 10.), vec2(10., 100.)] {
                let card = Rect::from_center_size(
                    pos2(100.5, 100.5) / density,
                    Vec2::splat(100.) / density,
                );
                let image = fitted_texture(card, size);
                let outline = thumbnail_view::thumbnail_outline(card, Some(image), density);
                let expected = Rect::from_center_size(pos2(100., 100.), size).expand(3.);
                assert!((outline.min * density - expected.min).length() < 0.001);
                assert!((outline.max * density - expected.max).length() < 0.001);
                assert_eq!(
                    thumbnail_view::thumbnail_outline(card, None, density),
                    card.expand(3. / density)
                );
            }
        }
    }

    fn press(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn click(pos: Pos2) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            press(pos, true),
            press(pos, false),
        ]
    }

    #[test]
    fn wheel_reverses_without_stale_travel_at_either_edge() {
        let Some(root) = crate::tests::isolated_test_root(
            "filmstrip::tests::wheel_reverses_without_stale_travel_at_either_edge",
        ) else {
            return;
        };
        let ctx = fonts::test_context();
        ctx.global_style_mut(chrome::style);
        let mut app = ui_reference_tests::fixture(&root, &ctx, "image-filmstrip");
        app.dispatch(CommandId::ToggleFilmstrip);
        let point = pos2(480., 511.);
        let mut time = 0.;
        let mut frame = |app: &mut Application<fn(AppEvent)>, wheel: f32, dt: f64| {
            time += dt;
            let mut events = vec![Event::PointerMoved(point)];
            if wheel != 0. {
                events.push(Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0., wheel),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 600.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| app.draw_ui(ui, &mut Vec::new()),
            );
        };
        for _ in 0..3 {
            frame(&mut app, 0., 0.016);
        }
        let line = ctx.options(|o| o.input_options.line_scroll_speed);
        for (edge, sign) in [(0, 1.), (app.filmstrip.indices.len() - 1, -1.)] {
            app.filmstrip.anchor = edge;
            app.filmstrip.shift = 0.;
            frame(&mut app, sign, 0.016);
            assert_eq!(app.filmstrip.wheel_tail, 0.);
            frame(&mut app, -sign, 1.0);
            let start = app.filmstrip.shift * sign;
            assert!(start > 0. && start < line * 0.5);
            frame(&mut app, sign, 0.016);
            assert!(app.filmstrip.shift * sign < start);
            for _ in 0..30 {
                frame(&mut app, 0., 0.016);
            }
            assert_eq!((app.filmstrip.anchor, app.filmstrip.shift), (edge, 0.));
            frame(&mut app, -sign, 0.016);
            for _ in 0..30 {
                frame(&mut app, 0., 0.016);
            }
            assert!((app.filmstrip.shift * sign - line).abs() < 0.01);
        }
    }

    #[test]
    fn playback_timeline_and_strip_keep_their_own_space_and_filter() {
        let Some(root) = crate::tests::isolated_test_root(
            "filmstrip::tests::playback_timeline_and_strip_keep_their_own_space_and_filter",
        ) else {
            return;
        };
        for (scene, label) in [("audio-timeline", "Audio 5"), ("video-timeline", "Video 5")] {
            let ctx = fonts::test_context();
            ctx.global_style_mut(chrome::style);
            let mut app = ui_reference_tests::fixture(&root, &ctx, scene);
            app.dispatch(CommandId::ToggleFilmstrip);
            assert!(app.shows_filmstrip() && app.timeline_is_visible());
            for width in [960., 420.] {
                let mut draw = |events| {
                    ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 600.))),
                            events,
                            ..Default::default()
                        },
                        |ui| app.draw_ui(ui, &mut Vec::new()),
                    )
                };
                draw(vec![]);
                let out = draw(vec![]);
                let filter = out
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label && !t.galley.elided => {
                            Some(t)
                        }
                        _ => None,
                    })
                    .expect("type and count stay in status bar");
                assert!(filter.pos.y > 570. && filter.pos.x + filter.galley.size().x <= width);
                let center = pos2(width * 0.5, 585.);
                assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r)
                    if r.stroke.color==chrome::FOREGROUND && (r.rect.center().x-center.x).abs()<=1. && r.rect.bottom()<500. && r.rect.height()>90.)), "strip above timeline: {scene} at {width}");
            }
        }
    }

    #[test]
    fn loading_video_accepts_swipes_across_a_folder_refresh() {
        let Some(root) = crate::tests::isolated_test_root(
            "filmstrip::tests::loading_video_accepts_swipes_across_a_folder_refresh",
        ) else {
            return;
        };
        let ctx = fonts::test_context();
        ctx.global_style_mut(chrome::style);
        let mut app = ui_reference_tests::fixture(&root, &ctx, "video-timeline");
        app.dispatch(CommandId::ToggleFilmstrip);
        app.state = PlaybackState::Loading;
        let mut time = 0.;
        let mut draw = |app: &mut Application<fn(AppEvent)>, events| {
            time += 0.016;
            let mut actions = vec![];
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 600.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| app.draw_ui(ui, &mut actions),
            );
            assert!(actions.is_empty());
            output
        };
        draw(&mut app, vec![]);
        let output = draw(&mut app, vec![]);
        let center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.stroke.color == chrome::FOREGROUND
                        && (rect.rect.center().x - 480.).abs() < 1.
                        && rect.rect.height() > 90.
                        && rect.rect.bottom() < 500. =>
                {
                    Some(rect.rect.center())
                }
                _ => None,
            })
            .expect("active filmstrip card");
        let start = app.filmstrip.anchor;
        let dx = if start > 0 { 120. } else { -120. };
        draw(
            &mut app,
            vec![Event::PointerMoved(center), press(center, true)],
        );
        app.filmstrip.listing = None;
        draw(&mut app, vec![]);
        let end = center + vec2(dx, 0.);
        draw(&mut app, vec![Event::PointerMoved(end)]);
        draw(&mut app, vec![press(end, false)]);
        assert_ne!(app.filmstrip.anchor, start);
        assert_eq!(app.state, PlaybackState::Loading);
    }

    #[test]
    fn media_strip_swipes_over_cards_and_only_clicks_open_files() {
        let Some(root) = crate::tests::isolated_test_root(
            "filmstrip::tests::media_strip_swipes_over_cards_and_only_clicks_open_files",
        ) else {
            return;
        };
        let ctx = fonts::test_context();
        ctx.global_style_mut(chrome::style);
        let mut app = ui_reference_tests::fixture(&root, &ctx, "image-filmstrip");
        let snapshot = app.folder_snapshot.as_mut().expect("listing");
        snapshot.items[0].kind = MediaKind::Video;
        snapshot.items[0].path = root.join("short.mp4");
        let current = snapshot.items[1].path.clone();
        let next = snapshot.items[2].path.clone();
        app.dispatch(CommandId::ToggleFilmstrip);
        assert!(app.shows_filmstrip());
        let mut time = 0.;
        let mut frame = |app: &mut Application<fn(AppEvent)>, events| {
            time += 0.05;
            let mut actions = vec![];
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 600.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| app.draw_ui(ui, &mut actions),
            );
            (output, actions)
        };
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        let original = app.image_viewport;
        assert_eq!(app.filmstrip.count, 4);
        assert_eq!(app.filmstrip.anchor, 1);
        let center = pos2(480., 511.);
        let adjacent = center + vec2(106., 0.);
        frame(
            &mut app,
            vec![Event::PointerMoved(adjacent), press(adjacent, true)],
        );
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        assert!(frame(&mut app, vec![press(adjacent, false)]).1.is_empty());
        let (_, actions) = frame(&mut app, click(adjacent));
        assert!(
            actions == [UiAction::OpenThumbnailViewMedia(next.clone(), false)],
            "expected one adjacent click, got {} actions",
            actions.len()
        );
        assert_eq!(
            app.thumbnail_view_target(&next).map(|(_, k)| k),
            Some(MediaKind::Image)
        );
        frame(
            &mut app,
            vec![Event::PointerMoved(center), press(center, true)],
        );
        let end = center - vec2(115., 0.);
        frame(&mut app, vec![Event::PointerMoved(end)]);
        let (_, actions) = frame(&mut app, vec![press(end, false)]);
        assert!(actions.is_empty());
        assert!(app.filmstrip.anchor > 1, "card swipes move the strip");
        assert_eq!(app.path.as_ref(), Some(&current));
        let (_, actions) = frame(&mut app, click(center));
        assert!(actions.is_empty(), "a braking click cannot open a file");
        let text_center = |out: &egui::FullOutput, label: &str| {
            out.shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.pos.y > 570. && t.galley.text().contains(label) => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing status label {label}"))
        };
        let output = frame(&mut app, vec![]).0;
        let filename = text_center(&output, "Study.png");
        let (_, actions) = frame(&mut app, click(filename));
        assert!(!actions.contains(&UiAction::Command(CommandId::SearchCurrentFiles)));
        frame(&mut app, vec![]);
        assert!(app.filmstrip.centering);
        for _ in 0..12 {
            frame(&mut app, vec![]);
        }
        let output = frame(&mut app, vec![]).0;
        assert!(!app.filmstrip.centering);
        assert_eq!(app.filmstrip.anchor, 1);
        assert_eq!(app.filmstrip.shift, 0.);
        let tab = app.tabs.active_id().expect("active");
        app.filmstrip.select(tab, &next);
        let sync = |app: &mut Application<fn(AppEvent)>, path: &Path| {
            app.filmstrip.sync(
                app.folder_snapshot.as_ref(),
                Some(path),
                MediaKind::Image,
                Some(tab),
            );
        };
        sync(&mut app, &next);
        assert!(app.filmstrip.centering && !app.filmstrip.reset);
        sync(&mut app, &current);
        assert!(app.filmstrip.reset && !app.filmstrip.centering);
        let filter = text_center(&output, "Image 4");
        let (_, actions) = frame(&mut app, click(filter));
        assert!(actions.contains(&UiAction::ToggleFilmstripFilter));
        app.handle_ui_action(UiAction::ToggleFilmstripFilter);
        frame(&mut app, vec![]);
        assert_eq!(app.filmstrip.indices, [1, 2, 3, 4]);
        assert_eq!(app.filmstrip.anchor, 0);
        frame(
            &mut app,
            vec![
                Event::PointerMoved(center),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0., -108.),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        for _ in 0..10 {
            frame(&mut app, vec![]);
        }
        assert!(app.filmstrip.anchor > 0 || app.filmstrip.shift > 0.);
        assert_eq!(app.path.as_ref(), Some(&current));
        app.thumbnail_view_open = true;
        frame(&mut app, vec![]);
        assert_eq!(app.image_viewport, original);
        app.close_thumbnail_view();
        app.dispatch(CommandId::FilmstripRight);
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        assert!(app.image_viewport.x < original.x && app.image_viewport.y > original.y);
        let handle = pos2(846., 200.);
        let moved = handle - vec2(20., 0.);
        frame(
            &mut app,
            vec![Event::PointerMoved(handle), press(handle, true)],
        );
        frame(&mut app, vec![Event::PointerMoved(moved)]);
        frame(&mut app, vec![press(moved, false)]);
        assert_eq!(app.strip_settings().extent, 116.);
        let snapshot = app.folder_snapshot.as_ref().expect("listing");
        app.filmstrip.sync(
            Some(snapshot),
            Some(&snapshot.items[0].path),
            MediaKind::Video,
            app.tabs.active_id(),
        );
        assert_eq!(app.filmstrip.indices, [0]);
        assert_eq!(app.filmstrip.count, 1);
        app.filmstrip
            .sync(Some(snapshot), None, MediaKind::Video, app.tabs.active_id());
        app.filmstrip.scroll_home();
        assert!(
            !app.filmstrip.centering,
            "no repaint loop without a current card"
        );
    }
}
