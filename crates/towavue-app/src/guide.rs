//! The empty Gallery and Help share one non-modal, scrollable surface.
use super::*;
use crate::localization::{Language, Text};
use crate::palette::Keycaps;
use crate::scroll_style::ScrollAreaStyle;
use egui::{Rect, Ui, Vec2, vec2};

const START: [CommandId; 4] = [
    CommandId::OpenFile,
    CommandId::OpenFolder,
    CommandId::OpenReference,
    CommandId::ToggleCommandPalette,
];
const SECTION_GAP: f32 = 30.;
const INSET: f32 = chrome::ITEM_PADDING as f32;
const ROW: f32 = chrome::CONTROL_HEIGHT;

fn tips(bindings: &ShortcutBindings) -> [(Text, String, bool); 13] {
    use CommandId::*;
    let key = |id| {
        bindings
            .get(id)
            .map(ToString::to_string)
            .unwrap_or_default()
    };
    let pair = |a, b| match (bindings.get(a), bindings.get(b)) {
        (Some(a), Some(b)) => format!("{a} / {b}"),
        _ => String::new(),
    };
    let has = |id, name: &str| bindings.all(id).iter().any(|s| s.to_string() == name);
    let mut images = pair(PreviousImage, NextImage);
    if has(PreviousImage, "A") && has(NextImage, "D") && images != "A / D" {
        if !images.is_empty() {
            images.push_str(" / ");
        }
        images.push_str("A / D");
    }
    let video = if has(TogglePause, "Space") {
        Text::GuideVideo
    } else {
        Text::GuideVideoMouse
    };
    [
        (
            Text::CommandGoToFile,
            bindings.label(GoToFile, CommandContext::default()),
            false,
        ),
        (Text::GuideFilters, String::new(), false),
        (Text::GuideAll, pair(PreviousMedia, NextMedia), true),
        (Text::GuideImages, images, false),
        (Text::GuideKind, pair(PreviousSameKind, NextSameKind), false),
        (Text::GuideFilmstrip, key(ToggleFilmstrip), false),
        (Text::GuideGallery, key(OpenGallery), true),
        (Text::GuideFolderView, key(ToggleFolderView), false),
        (Text::GuideGalleryView, key(ToggleGalleryView), false),
        (Text::GuideReading, key(ToggleReadingMode), false),
        (Text::GuideTimeline, key(ToggleTimeline), false),
        (Text::GuideExpandedMedia, key(ToggleExpandedMedia), false),
        (video, String::new(), true),
    ]
}

fn brand(ui: &mut Ui, rect: Rect) {
    let title = ui.painter().layout_no_wrap(
        "Welcome to towavue".into(),
        egui::FontId::proportional(chrome::TEXT_LG),
        chrome::FOREGROUND,
    );
    let tagline = egui::WidgetText::from(
        egui::RichText::new("Ahead of every frame")
            .italics()
            .size(chrome::TEXT_SM)
            .color(chrome::MUTED),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let center = rect.center();
    let left = center.x - (50. + title.size().x.max(tagline.size().x)) * 0.5;
    let logo = Rect::from_min_size(egui::pos2(left, rect.top()), Vec2::splat(40.));
    chrome::sized_logo(ui, logo, None, false, 32.);
    let top = center.y - (title.size().y + 5. + tagline.size().y) * 0.5;
    let origin = egui::pos2(logo.right() + 10., top);
    ui.painter().galley(
        origin + vec2(0., title.size().y + 5.),
        tagline,
        chrome::MUTED,
    );
    ui.painter().galley(origin, title, chrome::FOREGROUND);
}

pub(super) fn show(
    ui: &mut Ui,
    language: Language,
    bindings: &ShortcutBindings,
    enabled: bool,
) -> Option<CommandId> {
    let viewport = ui.available_rect_before_wrap();
    let width = (viewport.width() - 24.).clamp(1., 390.);
    let inner = (width - 2. * INSET).max(1.);
    let mut height =
        40. + SECTION_GAP * 2. + (ROW + 5.) * 2. + START.len() as f32 * (ROW + chrome::ITEM_GAP)
            - chrome::ITEM_GAP;
    // Measure wrapped tips once so even translated or remapped rows center
    // on the first frame and can scroll all the way to the bottom.
    let tips = tips(bindings).map(|(label, binding, group)| {
        let mut caps = Keycaps::new(ui, &binding, false);
        let elided = caps.fit_row(ui, inner, false);
        let label = label.in_language(language);
        let text = ui.painter().layout(
            label.into(),
            egui::FontId::proportional(chrome::TEXT_MD),
            chrome::MUTED,
            (inner - caps.width() - 5.).max(1.),
        );
        let gap = if group { 14. } else { chrome::ITEM_GAP };
        let h = (text.size().y + 6.).max(ROW);
        height += h + gap;
        (text, caps, label, binding, elided, gap, h)
    });
    height -= chrome::ITEM_GAP;
    let margin = ((viewport.height() - height) * 0.5).max(SECTION_GAP);
    // Inset the bar's hit region along with the painted track. Keep the page
    // centered and its scroll range relative to the full media viewport.
    let track = crate::image_scroll::bar_track(viewport, 1, ui.spacing().scroll.bar_width);
    let overflow = (height + 2. * margin - viewport.height()).max(0.);
    let mut host = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(track)
            .id_salt("gallery-guide"),
    );
    host.shrink_clip_rect(viewport);
    let host_clip = host.clip_rect();
    if !enabled {
        let opacity = host.opacity();
        host.disable();
        host.set_opacity(opacity);
    }
    host.style_mut().animation_time = 0.;
    host.spacing_mut().scroll.floating = true;
    host.spacing_mut().scroll.floating_allocated_width = 0.;
    const SALT: &str = "guide-scroll";
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(SALT)
        .auto_shrink([false, false])
        .min_scrolled_height(0.)
        .content_margin(0)
        .animated(false)
        .scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR);
    let frame = ui.ctx().cumulative_frame_nr();
    let stamp = host.id().with("last-guide-frame");
    let previous = ui.data_mut(|data| {
        let previous = data.get_temp::<u64>(stamp);
        data.insert_temp(stamp, frame);
        previous
    });
    // Leave the scroll area's stored position intact while another tab is active.
    if previous != Some(frame) && enabled && overflow > 0. {
        // Apply the wheel once, even if egui discards and repeats this pass.
        let id = host.make_persistent_id(egui::IdSalt::new(SALT));
        let offset =
            crate::list_navigation::unfocused_scroll(&host, SALT, ROW).unwrap_or_else(|| {
                egui::scroll_area::State::load(ui.ctx(), id)
                    .unwrap_or_default()
                    .offset
                    .y
            });
        let wheel = crate::wheel_input::direct_scroll_distances(&host, viewport, enabled)
            .map_or(0., |events| events.sum::<f32>());
        scroll = scroll.vertical_scroll_offset((offset + wheel).clamp(0., overflow));
    }
    scroll
        .show_styled(&mut host, |ui| {
            ui.set_clip_rect(host_clip);
            let (_, area) = ui.allocate_space(vec2(track.width(), track.height() + overflow));
            let top = area.top() - track.top() + viewport.top() + margin;
            let body = Rect::from_min_size(
                egui::pos2(viewport.center().x - width * 0.5, top),
                vec2(width, height),
            );
            let mut content = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(body)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let ui = &mut content;
            ui.spacing_mut().item_spacing.y = chrome::ITEM_GAP;
            let (_, logo) = ui.allocate_space(vec2(width, 40.));
            brand(ui, logo);
            let heading = |ui: &mut Ui, title: Text| {
                ui.add_space(SECTION_GAP - chrome::ITEM_GAP);
                let (_, rect) = ui.allocate_space(vec2(width, ROW));
                let mut label =
                    ui.new_child(egui::UiBuilder::new().max_rect(
                        rect.with_min_x(rect.left() + INSET - f32::from(chrome::PADDING)),
                    ));
                chrome::modal_heading(
                    &mut label,
                    title.in_language(language),
                    egui::TextWrapMode::Truncate,
                );
                ui.add_space(5. - chrome::ITEM_GAP);
            };
            heading(ui, Text::GuideFinish);
            let mut command = None;
            for id in START {
                let label = towavue_core::localization::command_text(id).in_language(language);
                let binding = bindings.label(id, CommandContext::default());
                if crate::reference::command_row(ui, width, label, &binding).clicked() {
                    command = Some(id);
                }
            }
            heading(ui, Text::GuideTools);
            for (text, caps, label, binding, elided, gap, h) in tips {
                ui.add_space(gap - chrome::ITEM_GAP);
                let (rect, response) = ui.allocate_exact_size(vec2(width, h), egui::Sense::hover());
                let rect = rect.shrink2(vec2(INSET, 0.));
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Label,
                        true,
                        crate::hover_help::shortcut(label, &binding),
                    )
                });
                if elided {
                    response.on_hover_text(crate::hover_help::shortcut(label, &binding));
                }
                ui.painter().galley(
                    rect.left_center() - vec2(0., text.size().y * 0.5),
                    text,
                    chrome::MUTED,
                );
                caps.paint(ui, rect, false);
            }
            command
        })
        .inner
}

pub(super) fn back_button(ui: &mut Ui, language: Language) -> bool {
    let label = Text::GuideReturn.in_language(language);
    let font = egui::FontId::proportional(chrome::TEXT_MD);
    let text = ui
        .painter()
        .layout_no_wrap(label.into(), font, chrome::MUTED);
    let label_x = (chrome::STATUS_BUTTON_SIZE + chrome::ICON_SIZE) * 0.5 + 2.;
    let size = vec2(
        (label_x + text.size().x + INSET).min(ui.available_width()),
        ROW,
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    let color = if response.hovered() || response.has_focus() {
        chrome::FOREGROUND
    } else {
        chrome::MUTED
    };
    let icon = Rect::from_min_size(rect.min, Vec2::splat(chrome::STATUS_BUTTON_SIZE));
    crate::fluent::paint(ui, icon, crate::fluent::Kind::ChevronLeft, color);
    ui.painter_at(rect).galley_with_override_text_color(
        rect.left_center() + vec2(label_x, -text.size().y * 0.5),
        text,
        color,
    );
    response.clicked()
}

#[cfg(test)]
mod tests;
