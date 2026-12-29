//! Paint only. The original button retains layout, focus, capture and dispatch.
use crate::{chrome, fluent, reading_input::ReadingDrag, track_drag};
use egui::{Color32, Painter, Rect, Response, Vec2, vec2};

const SIDE: f32 = chrome::STATUS_BUTTON_SIZE;
const RADIUS: f32 = 6.0;
const PITCH: f32 = 16.0;

fn overlay(button: &Response) -> Painter {
    button.ctx.set_cursor_icon(egui::CursorIcon::None);
    button.ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        button.id.with("drag-slider"),
    ))
}

// Paint the union first so the two reading controls share one inner border.
fn backdrop(painter: &Painter, arms: &[Rect]) {
    for &rect in arms {
        painter.rect_filled(rect, chrome::RADIUS_XS, chrome::BORDER);
    }
    for &rect in arms {
        painter.rect_filled(rect.shrink(1.), chrome::RADIUS_XS - 1, chrome::BACKGROUND);
    }
}

fn tint(selected: bool) -> Color32 {
    if selected {
        chrome::FOREGROUND
    } else {
        chrome::MUTED
    }
}

// Both gestures have a real neutral state. The midpoint to either neighboring
// icon is the original activation threshold, including when reversing course.
fn icons(button: &Response, offset: f32, paint: impl Fn(&Painter, Rect, usize)) {
    let painter = overlay(button);
    let rect = Rect::from_center_size(button.rect.center(), Vec2::splat(SIDE));
    backdrop(
        &painter,
        &[rect.union(rect.translate(vec2(2.0 * SIDE, 0.0)))],
    );
    painter.circle_filled(
        rect.center() + vec2((1.0 + offset) * SIDE, 0.0),
        RADIUS,
        chrome::TRACK,
    );
    for i in 0..3 {
        paint(&painter, rect.translate(vec2(i as f32 * SIDE, 0.0)), i);
    }
}

pub(super) fn transport(button: &Response, current: chrome::Icon, drag: &track_drag::Drag) {
    use chrome::Icon;
    let selected = match drag.icon() {
        Some(Icon::PreviousTrack) => 0,
        Some(Icon::NextTrack) => 2,
        _ => 1,
    };
    icons(button, drag.marker(), |painter, rect, i| {
        let icon = [Icon::PreviousTrack, current, Icon::NextTrack][i];
        fluent::paint_icon(painter, rect, icon.artwork(), tint(i == selected));
    });
}

pub(super) fn reading(button: &Response, drag: &ReadingDrag) {
    if !drag.was_enabled {
        icons(button, drag.entry_marker(), |painter, rect, i| {
            let direction = [Some(true), None, Some(false)][i];
            chrome::paint_reading_icon(
                painter,
                rect,
                false,
                direction,
                tint(direction == drag.direction),
            );
        });
        return;
    }

    let painter = overlay(button);
    let center = button.rect.center();
    let book = Rect::from_center_size(center, Vec2::splat(SIDE));
    let pages = drag.settings.page_count;
    let first = drag.settings.first_page_count;
    let (up, right) = drag.marker_offsets();
    let label = painter.layout_no_wrap(
        crate::localization::Text::ReadingFirstScale
            .in_language(crate::localization::language(&button.ctx))
            .into(),
        egui::FontId::proportional(10.0),
        chrome::MUTED,
    );
    // Reserve the label and the same end padding on both arms before fitting ticks.
    const GAP: f32 = 3.0;
    const END: f32 = 6.0;
    const VERTICAL_TICKS: usize = 9;
    let prefix = label.size().x + GAP * 2.0;
    let bounds = button.ctx.content_rect();
    let vertical =
        ((book.top() - bounds.top() - GAP - END) / VERTICAL_TICKS as f32).clamp(0.0, PITCH);
    let horizontal =
        ((bounds.right() - book.right() - prefix - END) / pages as f32).clamp(0.0, PITCH);
    let mut column = book;
    column.min.y -= VERTICAL_TICKS as f32 * vertical + GAP + END;
    let mut row = book;
    row.max.x += pages as f32 * horizontal + prefix + END;
    backdrop(&painter, &[column, row]);
    chrome::paint_reading_icon(
        &painter,
        book,
        true,
        Some(drag.settings.reversed),
        chrome::FOREGROUND,
    );

    painter.galley(
        book.right_center() + vec2(GAP, -label.size().y * 0.5),
        label,
        chrome::MUTED,
    );
    for (axis, start, pitch, count, min, value, offset) in [
        (vec2(0.0, -1.0), GAP, vertical, 10, 2, pages, up),
        (vec2(1.0, 0.0), prefix, horizontal, pages, 1, first, right),
    ] {
        let tick = |n: f32| center + axis * (SIDE * 0.5 + start + (n - min as f32 + 0.5) * pitch);
        let marker = (value as f32 + offset).clamp(min as f32, count as f32);
        painter.circle_filled(tick(marker), RADIUS.min(pitch * 0.5), chrome::TRACK);
        for n in min..=count {
            painter.text(
                tick(n as f32),
                egui::Align2::CENTER_CENTER,
                n.to_string(),
                egui::FontId::proportional(10.0_f32.min(pitch)),
                tint(n == value),
            );
        }
    }
}
