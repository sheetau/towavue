use egui::{Context, Event, Id, PointerButton, Popup, Response, SetOpenCommand};

#[derive(Clone, Default)]
struct Toggle {
    frame: Option<u64>,
    suppress_release: bool,
    command: Option<SetOpenCommand>,
}

/// Closing on press prevents a parent modal from covering its open dropdown.
/// The matching release and discarded sizing passes must not reopen it.
pub fn menu_popup(response: &Response, popup: Id) -> Popup<'static> {
    let context: &Context = &response.ctx;
    crate::overlay_input::menu_opener_shown(context, popup, response.id);
    let id = popup.with("opener-toggle");
    let frame = context.cumulative_frame_nr();
    let mut state = context
        .data(|data| data.get_temp::<Toggle>(id))
        .unwrap_or_default();
    if state.frame != Some(frame) {
        state.frame = Some(frame);
        state.command = None;
        let mut suppress = state.suppress_release;
        let open = Popup::is_id_open(context, popup);
        let events = context.input(|input| input.events.clone());
        {
            for event in &events {
                match event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: true,
                        ..
                    } if open
                        && response.enabled()
                        && response.rect.contains(*pos)
                        && context.layer_id_at(*pos) == Some(response.layer_id) =>
                    {
                        state.command = Some(SetOpenCommand::Bool(false));
                        state.suppress_release = true;
                        suppress = true;
                    }
                    Event::PointerButton {
                        button: PointerButton::Primary,
                        pressed: false,
                        ..
                    }
                    | Event::WindowFocused(false)
                    | Event::PointerGone => {
                        state.suppress_release = false;
                    }
                    _ => {}
                }
            }
        }
        if response.clicked() && !suppress {
            state.command = Some(SetOpenCommand::Bool(!open));
        }
        context.data_mut(|data| data.insert_temp(id, state.clone()));
    }
    Popup::menu(response).id(popup).open_memory(state.command)
}

/// Apply the same frame and final content bounds to roots, cascades and context menus.
pub(crate) trait MenuPopup {
    fn show_menu<R>(
        self,
        contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<R>>;
}

impl MenuPopup for Popup<'_> {
    fn show_menu<R>(
        self,
        contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<R>> {
        self.style(super::menu_style).show(|ui| {
            let frame = egui::Frame::menu(ui.style());
            let result = framed_contents(ui, frame, contents);
            // Paint outside the shared fill, after clipping scroll highlights.
            // Preserve the content inset, hit regions and cascade anchors.
            ui.painter().rect_stroke(
                frame.fill_rect(ui.min_rect()),
                frame.corner_radius,
                egui::Stroke::new(1., super::BORDER),
                egui::StrokeKind::Outside,
            );
            result
        })
    }
}

pub(crate) trait PopupWindow {
    fn show_framed<R>(
        self,
        ctx: &Context,
        frame: egui::Frame,
        contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>>;
}

impl PopupWindow for egui::Window<'_> {
    fn show_framed<R>(
        self,
        ctx: &Context,
        frame: egui::Frame,
        contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>> {
        self.frame(frame)
            .show(ctx, |ui| framed_contents(ui, frame, contents))
    }
}

fn framed_contents<R>(
    ui: &mut egui::Ui,
    frame: egui::Frame,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let layer = ui.layer_id();
    let start = ui
        .ctx()
        .graphics_mut(|graphics| graphics.entry(layer).next_idx());
    let result = contents(ui);
    // Scroll rows and deferred keyboard highlights are now complete. The frame's
    // own paint slot precedes start; nested menus and tooltips own separate layers.
    let bounds = frame.fill_rect(ui.min_rect());
    let radius = (f32::from(frame.corner_radius.nw) - frame.stroke.width)
        .clamp(0.0, bounds.width().min(bounds.height()).max(0.0) * 0.5);
    let mut outline = Vec::new();
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        for index in start.0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                clipped.clip_rect = clipped.clip_rect.intersect(bounds);
                rounded_fill(
                    &mut clipped.shape,
                    clipped.clip_rect,
                    bounds,
                    radius,
                    &mut outline,
                );
            });
        }
    });
    result
}

// egui scissors content to rectangles. Intersect only solid fills that actually
// reach a rounded corner, preserving the original row radii and antialiasing.
fn rounded_fill(
    shape: &mut egui::Shape,
    clip: egui::Rect,
    bounds: egui::Rect,
    radius: f32,
    outline: &mut Vec<egui::Pos2>,
) {
    use egui::epaint::tessellator::path::rounded_rectangle;
    if let egui::Shape::Vec(shapes) = shape {
        for shape in shapes {
            rounded_fill(shape, clip, bounds, radius, outline);
        }
        return;
    }
    let egui::Shape::Rect(fill) = shape else {
        return;
    };
    let visible = fill.rect.intersect(clip);
    if !visible.is_positive()
        || radius <= 0.0
        || fill.fill == egui::Color32::TRANSPARENT
        || !fill.stroke.is_empty()
        || fill.brush.is_some()
        || fill.blur_width != 0.0
    {
        return;
    }
    let inner = bounds.shrink(radius);
    if [
        visible.left_top(),
        visible.right_top(),
        visible.right_bottom(),
        visible.left_bottom(),
    ]
    .iter()
    .all(|p| inner.clamp(*p).distance_sq(*p) <= radius * radius)
    {
        return;
    }
    if outline.is_empty() {
        rounded_rectangle(outline, bounds, egui::epaint::CornerRadiusF32::same(radius));
    }
    let mut points = Vec::new();
    rounded_rectangle(&mut points, fill.rect, fill.corner_radius.into());
    let mut scratch = Vec::with_capacity(points.len() + 4);
    let mut a = *outline.last().expect("rounded frame");
    for &b in outline.iter() {
        let Some(mut prev) = points.last().copied() else {
            break;
        };
        let edge = b - a;
        let distance = |p: egui::Pos2| (p.y - a.y) * edge.x - (p.x - a.x) * edge.y;
        let mut before = distance(prev);
        for &point in &points {
            let after = distance(point);
            if (before < 0.0 && after > 0.0) || (before > 0.0 && after < 0.0) {
                scratch.push(prev + (point - prev) * (before / (before - after)));
            }
            if after >= 0.0 {
                scratch.push(point);
            }
            prev = point;
            before = after;
        }
        std::mem::swap(&mut points, &mut scratch);
        scratch.clear();
        a = b;
    }
    *shape = if points.len() >= 3 {
        egui::Shape::convex_polygon(points, fill.fill, egui::Stroke::NONE)
    } else {
        egui::Shape::Noop
    };
}
