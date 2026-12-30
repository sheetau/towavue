//! A single window-local Reference preview. Only the last visible canvas is
//! sampled. No document I/O, expansion of packed layers or GPU readback.
use super::*;
use crate::media_preview::SIZE;
use egui::{ColorImage, TextureHandle, pos2, vec2};
use std::sync::mpsc;

#[derive(Clone, Copy, PartialEq)]
struct Key {
    tab: TabId,
    graphics: u64,
    revision: u64,
    orientation: u64,
    center: Pos2,
    zoom: f32,
    view: Vec2,
    density: f32,
}

impl Key {
    fn new(board: &Board, tab: TabId, graphics: u64, density: f32) -> Option<Self> {
        let scene = &board.scene;
        let view = board.surface.view.size();
        if scene.layers.is_empty()
            || board.pending_fit
            || board.dragging()
            || !view.is_finite()
            || view.min_elem() <= 0.
        {
            return None;
        }
        Some(Self {
            tab,
            graphics,
            revision: scene.revision,
            orientation: scene.canvas_epoch,
            center: scene.camera.center,
            zoom: scene.camera.zoom,
            view,
            density: density.clamp(1., 2.),
        })
    }

    fn fit(self) -> Vec2 {
        self.view * (SIZE.x / self.view.x).min(SIZE.y / self.view.y)
    }
}

#[derive(Default)]
pub(crate) struct Card {
    cached: Option<(Key, Option<TextureHandle>)>,
    pending: Option<(Key, mpsc::Receiver<Option<ColorImage>>)>,
}

impl Card {
    pub fn cancel(&mut self, worker: &LatestTask) {
        if self.pending.take().is_some() {
            worker.clear();
        }
    }

    pub fn draw<N: Fn(AppEvent) + Send + Sync + 'static>(
        &mut self,
        ui: &mut egui::Ui,
        board: &Board,
        identity: (TabId, u64),
        worker: &LatestTask,
        notify: &Arc<N>,
    ) {
        let (bounds, _) = ui.allocate_exact_size(SIZE, egui::Sense::hover());
        let Some(key) = Key::new(board, identity.0, identity.1, ui.ctx().pixels_per_point()) else {
            self.cancel(worker);
            return;
        };
        if self.pending.as_ref().is_some_and(|(old, _)| *old != key) {
            self.cancel(worker);
        }
        if let Some((_, rx)) = &self.pending {
            match rx.try_recv() {
                Ok(image) => {
                    self.pending = None;
                    let texture = image.map(|pixels| {
                        ui.ctx()
                            .load_texture("reference-card", pixels, TextureOptions::LINEAR)
                    });
                    self.cached = Some((key, texture));
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
            }
        }
        if let Some((current, texture)) = &self.cached
            && *current == key
        {
            if let Some(texture) = texture {
                media_preview::image(
                    ui,
                    texture.id(),
                    Rect::from_center_size(bounds.center(), key.fit()),
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    bounds,
                );
            }
            return;
        }
        let visible = Rect::from_center_size(key.center, key.view / key.zoom);
        let layers: Vec<_> = board
            .scene
            .layers
            .iter()
            .filter(|layer| layer.opacity > 0. && layer.pose.intersects(visible))
            .cloned()
            .collect();
        // A private receiver per request prevents a late result crossing a
        // cancellation, a tab switch or a graphics-device replacement.
        let (tx, rx) = mpsc::channel();
        self.pending = Some((key, rx));
        let notify = Arc::clone(notify);
        worker.submit(move |cancel| {
            let image = compose(key, &layers, || cancel.is_cancelled());
            if !cancel.is_cancelled() && tx.send(image).is_ok() {
                notify(AppEvent::Redraw);
            }
        });
    }
}

fn compose(key: Key, layers: &[scene::Layer], cancelled: impl Fn() -> bool) -> Option<ColorImage> {
    let fit = key.fit() * key.density;
    let size = [
        fit.x.round().max(1.) as usize,
        fit.y.round().max(1.) as usize,
    ];
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32));
    let mut out = ColorImage::filled(size, chrome::BACKGROUND);
    let scale = key.zoom * (fit.x / key.view.x);
    for layer in layers {
        if cancelled() {
            return None;
        }
        let mut pose = layer.pose;
        pose.center = viewport.center() + (pose.center - key.center) * scale;
        pose.axes = pose.axes.map(|axis| axis * scale);
        let bounds = pose.bounds().intersect(viewport);
        if !bounds.is_positive() {
            continue;
        }
        // Large or packed images always have a precomputed level. Only small
        // inline images need conversion from their resident original.
        let source = if let Some((_, image)) = layer.image.preview() {
            image
        } else {
            let original = layer.image.original().upgrade()?;
            Arc::new(towavue_runtime_windows::premultiplied_color_image(
                &original.frames[0],
            ))
        };
        let (w, h) = layer.image.dimensions();
        let ratio = vec2(
            source.width() as f32 / w as f32,
            source.height() as f32 / h as f32,
        );
        let crop = pose.crop.shrink(0.5);
        for y in bounds.top().floor() as usize..bounds.bottom().ceil() as usize {
            if cancelled() {
                return None;
            }
            for x in bounds.left().floor() as usize..bounds.right().ceil() as usize {
                let p = pose.pixel(pos2(x as f32 + 0.5, y as f32 + 0.5));
                if !pose.crop.contains(p) {
                    continue;
                }
                let uv = crop.clamp(p).to_vec2() * ratio - Vec2::splat(0.5);
                let color = sample(&source, uv).gamma_multiply(layer.opacity);
                let dst = &mut out[(x, y)];
                *dst = dst.blend(color);
            }
        }
    }
    Some(out)
}

fn sample(image: &ColorImage, at: Vec2) -> Color32 {
    let max_x = image.width() - 1;
    let max_y = image.height() - 1;
    let at = at.clamp(Vec2::ZERO, vec2(max_x as f32, max_y as f32));
    let x = at.x as usize;
    let y = at.y as usize;
    let row = |i| image[(x, i)].lerp_to_gamma(image[((x + 1).min(max_x), i)], at.x - x as f32);
    row(y).lerp_to_gamma(row((y + 1).min(max_y)), at.y - y as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(rgba: [u8; 4]) -> Arc<DecodedImage> {
        let mut image = super::super::tests::pixels(40, 40);
        let frame = &mut Arc::get_mut(&mut image).expect("unique fixture").frames[0];
        frame.rgba.as_chunks_mut::<4>().0.fill(rgba);
        image
    }

    #[test]
    fn visible_canvas_respects_the_camera_crop_rotation_opacity_and_stack() {
        let mut board = Board::default();
        let tab = towavue_core::TabSet::default().open_reference();
        let view = Rect::from_min_size(Pos2::ZERO, SIZE);
        board.surface.view = view;
        let scene = &mut board.scene;
        for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            scene.add(vec![solid(color)], Some(Pos2::ZERO), view, None);
        }
        scene.camera = scene::Camera::default();
        let front = &mut scene.layers[1];
        front.pose.crop.max.x = 10.;
        front.pose.rotate(std::f32::consts::FRAC_PI_2);
        front.opacity = 0.5;
        let key = Key::new(&board, tab, 0, 1.).expect("view");
        let image = compose(key, &board.scene.layers, || false).expect("thumbnail");
        assert_eq!(image.size, [160, 108]);
        assert_eq!(image[(0, 0)], chrome::BACKGROUND);
        assert_eq!(image[(80, 68)], Color32::RED);
        assert_eq!(image[(94, 54)], Color32::from_rgb(127, 0, 128));
        assert!(compose(key, &board.scene.layers, || true).is_none());
        board.scene.camera.center = pos2(20., 0.);
        board.scene.camera.zoom = 2.;
        let moved = Key::new(&board, tab, 0, 2.5).expect("zoomed");
        let image = compose(moved, &board.scene.layers, || false).expect("zoomed thumbnail");
        assert_eq!(image.size, [320, 216]);
        assert_eq!(image[(200, 108)], chrome::BACKGROUND);
        assert_eq!(image[(80, 160)], Color32::RED);
        board.scene.rotate_canvas(Pos2::ZERO, 0.25);
        assert!(Key::new(&board, tab, 0, 2.5) != Some(moved));
    }

    #[test]
    fn parked_reference_uses_the_tab_card_and_reuses_its_uploaded_canvas() {
        let Some(root) = crate::tests::isolated_test_root(
            "reference::preview::tests::parked_reference_uses_the_tab_card_and_reuses_its_uploaded_canvas",
        ) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let mut app = Application::new(None, move |event| {
            let _ = tx.send(event);
        })
        .expect("app");
        let ctx = fonts::test_context();
        ctx.global_style_mut(chrome::style);
        app.ui_context = Some(ctx.clone());
        app.open_reference();
        if let Some(id) = app.tabs.gallery() {
            app.tabs.take_gallery(id);
        }
        let id = app.tabs.reference().expect("first");
        let board = &mut app.reference;
        board.path = Some(root.join("detail.ref"));
        board.scene.add(
            vec![solid([20, 120, 200, 255])],
            None,
            board.surface.view,
            None,
        );
        app.open_reference();
        let selected = app.tabs.reference();
        let frame = |app: &mut Application<_>, y| {
            ctx.run_ui(
                egui::RawInput {
                    // Sample settled card colors after the 120 ms hover fade.
                    time: Some(ctx.cumulative_frame_nr() as f64 * 0.2),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 576.))),
                    events: vec![egui::Event::PointerMoved(pos2(90., y))],
                    ..Default::default()
                },
                |ui| app.draw_top_bar(ui, &mut Vec::new()),
            )
        };
        for _ in 0..3 {
            frame(&mut app, 16.);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.tab_preview.is_idle() && Instant::now() < deadline {
            let _ = rx.recv_timeout(Duration::from_millis(10));
        }
        let output = frame(&mut app, 16.);
        let thumbnail = |output: &egui::FullOutput| {
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Mesh(m)
                    if m.calc_bounds().width() > 150.
                        && m.calc_bounds().top() >= 32.
                        && m.texture_id != egui::TextureId::Managed(0) =>
                {
                    Some(m.texture_id)
                }
                _ => None,
            })
        };
        let texture = thumbnail(&output).expect("parked canvas preview");
        let divider = |output: &egui::FullOutput| {
            output.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::LineSegment { points: [a,b], stroke }
                if a.y > SIZE.y && a.y == b.y && (b.x - a.x - SIZE.x).abs() < 0.1
                    && *stroke == egui::Stroke::new(1.,chrome::BORDER))
            })
        };
        assert!(divider(&output));
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.pos.y>120. && t.galley.text().contains("detail.ref"))));
        frame(&mut app, 300.);
        frame(&mut app, 16.);
        assert_eq!(thumbnail(&frame(&mut app, 16.)), Some(texture));
        assert!(app.tab_preview.is_idle());
        let parked = app
            .parked_references
            .get_mut(&id)
            .expect("background board");
        parked.scene.camera.center.x += 1.;
        let output = frame(&mut app, 16.);
        assert_ne!(thumbnail(&output), Some(texture));
        assert!(divider(&output), "the pending card keeps its divider");
        assert_eq!(app.tabs.reference(), selected);
    }
}
