use crate::chrome::MenuPopup as _;
use crate::hover_help::HoverHelp;
use crate::scroll_style::ScrollAreaStyle as _;
use egui::{Color32, FontId, Id, Rect, Response, Ui};
use std::path::PathBuf;
use towavue_core::MediaKind;

pub(super) fn query_error(
    expression: &towavue_core::FileQuery,
    gallery: bool,
) -> Option<crate::localization::Text> {
    use crate::localization::Text;
    use towavue_core::FileQueryError;
    expression
        .error()
        .map(|error| match error {
            FileQueryError::Syntax => Text::FileQuerySyntax,
            FileQueryError::Date => Text::FileQueryDate,
            FileQueryError::UnsupportedProperty => Text::FileQueryProperty,
            FileQueryError::TooComplex => Text::FileQueryComplexity,
        })
        .or_else(|| {
            (!gallery && expression.uses_gallery_date()).then_some(Text::FileQueryGalleryOnly)
        })
}

#[cfg(test)]
pub(super) const INSET: f32 = 3.0;
pub(super) const SEARCH_MIN: f32 = 100.0;
pub(super) const SEARCH_MAX: f32 = 250.0;

pub(super) fn visible_filters(counts: &[usize; 4]) -> [bool; 4] {
    let kinds = counts[1..].iter().filter(|&&count| count > 0).count();
    [kinds != 1, counts[1] > 0, counts[2] > 0, counts[3] > 0]
}

pub(super) fn normalize_filter(counts: &[usize; 4], current: &mut Option<MediaKind>) {
    let index = match current {
        None => 0,
        Some(MediaKind::Image) => 1,
        Some(MediaKind::Video) => 2,
        Some(MediaKind::Audio) => 3,
    };
    if counts[index] == 0 {
        *current = None;
    }
}

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Counts {
    query: String,
    valid: bool,
    pub folder: bool,
    pub query_error: Option<crate::localization::Text>,
    dates: std::collections::BTreeMap<PathBuf, towavue_core::SearchDate>,
    today: Option<towavue_core::SearchDate>,
    pub values: [usize; 4],
}

impl Counts {
    pub fn invalidate(&mut self) {
        self.valid = false;
    }
    pub fn gallery_dates(
        &mut self,
        dates: &std::collections::BTreeMap<PathBuf, towavue_core::SearchDate>,
    ) {
        self.folder = false;
        self.dates.clone_from(dates);
        self.invalidate();
    }
    pub fn folder_source(&mut self) {
        self.folder = true;
        self.dates.clear();
        self.invalidate();
    }

    pub fn update(&mut self, paths: &[PathBuf], query: &str) {
        let today = towavue_runtime_windows::current_local_date();
        if self.valid && self.query == query && self.today == today {
            return;
        }
        self.today = today;
        let expression = towavue_core::FileQuery::new(query, today);
        self.query_error = query_error(&expression, !self.folder);
        self.values = [0; 4];
        for path in paths {
            let matches = if self.folder {
                expression.matches_path(path, true)
            } else {
                expression.matches_gallery(path, self.dates.get(path).copied())
            };
            if matches && let Some(kind) = MediaKind::from_path(path) {
                self.add(kind);
            }
        }
        self.query = query.into();
        self.valid = true;
    }
    pub fn add(&mut self, kind: MediaKind) {
        self.values[0] += 1;
        self.values[match kind {
            MediaKind::Image => 1,
            MediaKind::Video => 2,
            MediaKind::Audio => 3,
        }] += 1;
    }
}

pub(super) fn text_button_color(
    ui: &Ui,
    rect: Rect,
    id: Id,
    label: &str,
    selected: bool,
    color: Color32,
) -> Response {
    text_button(ui, rect, id, label, selected, color, 0.0)
}

fn text_button(
    ui: &Ui,
    rect: Rect,
    id: Id,
    label: &str,
    selected: bool,
    color: Color32,
    trailing: f32,
) -> Response {
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            response.enabled(),
            selected,
            label,
        )
    });
    let hot =
        response.hovered() || response.has_focus() || crate::file_drop::transfer::over(&response);
    let color = if hot {
        crate::chrome::FOREGROUND
    } else {
        color
    };
    let text = egui::RichText::new(label)
        .size(crate::chrome::TEXT_MD)
        .color(color);
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - trailing).max(0.0),
        egui::TextStyle::Body,
    );
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(rect.expand(1.0)))
        .galley(
            egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5),
            galley,
            color,
        );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn selector_button(ui: &Ui, rect: Rect, id: Id, popup: Id, label: &str) -> Response {
    use crate::chrome;
    let open = egui::Popup::is_id_open(ui.ctx(), popup);
    let response = text_button(
        ui,
        rect,
        id,
        label,
        false,
        if open {
            chrome::FOREGROUND
        } else {
            chrome::MUTED
        },
        18.0,
    );
    crate::fluent::paint(
        ui,
        egui::Rect::from_center_size(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Vec2::splat(crate::chrome::ICON_SIZE),
        ),
        if open {
            crate::fluent::Kind::ChevronUp
        } else {
            crate::fluent::Kind::ChevronDown
        },
        if open || response.hovered() || response.has_focus() {
            chrome::FOREGROUND
        } else {
            chrome::MUTED
        },
    );
    response
}

/// The active Gallery/ThumbnailView consumes this request when its header is drawn.
pub(super) fn request_search_focus(context: &egui::Context) {
    context.data_mut(|data| data.insert_temp(Id::new("browser-search-focus"), true));
}

pub(super) fn search_active(ui: &Ui, id: Id, query: &str) -> bool {
    !query.is_empty()
        || ui
            .data(|data| data.get_temp::<bool>(id.with("editing")))
            .unwrap_or(false)
}

/// Empty editors give the status slot back on blur. A live query stays visible.
pub(super) fn search(ui: &mut Ui, rect: Rect, id: Id, label: &str, query: &mut String) -> bool {
    let requested = ui.is_enabled()
        && ui.data_mut(|data| {
            data.remove_temp::<bool>(Id::new("browser-search-focus"))
                .unwrap_or(false)
        });
    let mut editing = search_active(ui, id, query) || requested;
    let button_rect = Rect::from_min_size(
        rect.min,
        egui::Vec2::splat(crate::chrome::STATUS_BUTTON_SIZE),
    );
    let button = ui
        .push_id(id.with("button"), |ui| {
            crate::status_bar::icon_at(
                ui,
                button_rect,
                crate::fluent::Kind::Search,
                editing,
                crate::localization::Text::MenuSearch
                    .in_language(crate::localization::language(ui.ctx())),
            )
        })
        .inner;
    // A discard redraw can see the same click after editing has changed.
    let frame = ui.ctx().cumulative_frame_nr();
    let toggled = button.clicked()
        && ui.data(|data| data.get_temp::<u64>(id.with("toggle-frame"))) != Some(frame);
    if toggled {
        ui.data_mut(|data| data.insert_temp(id.with("toggle-frame"), frame));
    }
    let closed = toggled && editing && !requested;
    let opened = requested || (toggled && !editing);
    let mut changed = false;
    if closed {
        changed = !query.is_empty();
        query.clear();
        editing = false;
        ui.memory_mut(|memory| memory.surrender_focus(id));
        ui.ctx().request_discard("Restore browser status content");
    } else {
        editing |= opened;
    }
    if editing {
        let gap = f32::from(crate::chrome::PADDING);
        let input = Rect::from_min_max(
            egui::pos2(rect.left() + 26.0, rect.top()),
            egui::pos2(
                (rect.left() + 26.0 + SEARCH_MAX + gap + 24.0).min(rect.right()),
                rect.top() + 24.0,
            ),
        );
        let close = Rect::from_min_size(
            egui::pos2((input.right() - 24.0).max(input.left()), input.top()),
            egui::vec2(24.0, 24.0),
        );
        let text_rect = Rect::from_min_max(
            input.min,
            egui::pos2((close.left() - gap).max(input.left()), input.bottom()),
        );
        let response = ui.place(text_rect, |ui: &mut Ui| {
            ui.style_mut().override_font_id = Some(FontId::proportional(crate::chrome::TEXT_MD));
            ui.spacing_mut().text_edit_width = f32::INFINITY;
            ui.visuals_mut().override_text_color = Some(crate::chrome::FOREGROUND);
            crate::resize::unframed_text_input_with_id(ui, id, "", query)
        });
        let response = response.help_text(crate::localization::query_help(
            crate::localization::language(ui.ctx()),
            crate::localization::Text::FileQueryHelp,
        ));
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, response.enabled(), label)
        });
        if opened {
            response.request_focus();
        }
        changed = response.changed();
        if response.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                        ..Default::default()
                    },
                )
            });
        }
        let close_button = crate::status_bar::icon_at(
            ui,
            close,
            crate::fluent::Kind::TabDismiss,
            false,
            crate::localization::text(ui.ctx(), crate::localization::Text::Cancel),
        );
        // Keep the editor through a press on its own controls. Otherwise
        // the Search release would reopen the empty field that just blurred.
        let empty_blur = ui.is_enabled()
            && !opened
            && query.is_empty()
            && !ui.memory(|memory| memory.has_focus(id))
            && !button.is_pointer_button_down_on()
            && !close_button.is_pointer_button_down_on();
        if empty_blur
            || close_button.clicked()
            || (response.has_focus()
                && ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)))
        {
            changed |= !query.is_empty();
            query.clear();
            editing = false;
            ui.memory_mut(|memory| memory.surrender_focus(id));
            ui.ctx().request_discard("Restore browser status content");
        }
    }
    ui.data_mut(|data| data.insert_temp(id.with("editing"), editing));
    if opened {
        ui.ctx().request_discard("Show browser search editor");
    }
    changed
}

pub(super) fn labels(ui: &Ui) -> [(&'static str, Option<MediaKind>); 4] {
    use crate::localization::{self, Text};
    let language = localization::language(ui.ctx());
    [
        (Text::GalleryAll.in_language(language), None),
        (Text::Image.in_language(language), Some(MediaKind::Image)),
        (Text::Video.in_language(language), Some(MediaKind::Video)),
        (Text::Audio.in_language(language), Some(MediaKind::Audio)),
    ]
}

pub(super) fn filter_size(ui: &Ui, counts: &[usize; 4]) -> egui::Vec2 {
    let visible = visible_filters(counts);
    let widths: Vec<_> = labels(ui)
        .iter()
        .enumerate()
        .filter(|(i, _)| visible[*i])
        .map(|(i, (label, _))| crate::status_bar::width(ui, &format!("{label} {}", counts[i])))
        .collect();
    egui::vec2(
        widths.iter().sum::<f32>()
            + widths.len().saturating_sub(1) as f32 * crate::chrome::ITEM_GAP,
        24.0,
    )
}

pub(super) fn filter_button(
    ui: &mut Ui,
    slot: Rect,
    label: &str,
    count: usize,
    selected: bool,
    clickable: bool,
) -> Response {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        label,
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(crate::chrome::TEXT_MD),
            color: if selected {
                crate::chrome::FOREGROUND
            } else {
                Color32::PLACEHOLDER
            },
            ..Default::default()
        },
    );
    job.append(
        &format!(" {}", count),
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(crate::chrome::TEXT_MD),
            color: if selected {
                crate::chrome::MUTED
            } else if ui.is_enabled()
                && (ui.rect_contains_pointer(slot)
                    || ui.memory(|memory| memory.has_focus(ui.next_auto_id())))
            {
                crate::chrome::FAINT
            } else {
                crate::chrome::DISABLED
            },
            ..Default::default()
        },
    );
    // Separate color runs can have different advances from a single measured
    // string. Anchor the shaped run itself, including at fractional densities.
    let padding = crate::chrome::TAB_PADDING * 2.0;
    let mut galley = ui.painter().layout_job(job);
    if galley.size().x + padding > slot.width() + 0.5 {
        let mut job = (*galley.job).clone();
        job.wrap.max_width = (slot.width() - padding).max(0.);
        job.wrap.max_rows = 1;
        galley = ui.painter().layout_job(job);
    }
    let slot = slot.with_min_x(slot.right() - galley.size().x - padding);
    let response = crate::status_bar::item_at_tinted(
        ui,
        slot,
        galley,
        clickable,
        crate::chrome::FAINT,
        crate::chrome::MUTED,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            response.enabled(),
            selected,
            label,
        )
    });
    response
}

fn selected_filter(
    ui: &Ui,
    counts: &[usize; 4],
    current: Option<MediaKind>,
) -> (&'static str, usize) {
    let options = labels(ui);
    let index = options
        .iter()
        .position(|(_, kind)| *kind == current)
        .unwrap_or_default();
    (options[index].0, counts[index])
}

/// Reserve only the selected button when the full filter row does not fit.
pub(super) fn filter_width(
    ui: &Ui,
    counts: &[usize; 4],
    current: &mut Option<MediaKind>,
    budget: f32,
) -> f32 {
    normalize_filter(counts, current);
    let width = filter_size(ui, counts).x;
    if width <= budget {
        width
    } else {
        let (label, count) = selected_filter(ui, counts, *current);
        crate::status_bar::width(ui, &format!("{label} {count}")).min(budget.max(0.0))
    }
}

pub(super) fn filters(
    ui: &mut Ui,
    rect: Rect,
    counts: &[usize; 4],
    current: &mut Option<MediaKind>,
) {
    normalize_filter(counts, current);
    let visible = visible_filters(counts);
    let single = counts[1..].iter().filter(|&&n| n > 0).count() == 1;
    let labels = labels(ui);
    let size = filter_size(ui, counts);
    if size.x > rect.width() {
        let (label, count) = selected_filter(ui, counts, *current);
        let width = crate::status_bar::width(ui, &format!("{label} {count}")).min(rect.width());
        let response = filter_button(
            ui,
            rect.with_min_x(rect.right() - width),
            label,
            count,
            true,
            true,
        );
        crate::welcome::filter_menu::show(&response, |ui, chosen| {
            for (i, (label, kind)) in labels.iter().enumerate() {
                if visible[i]
                    && chosen(
                        &ui.selectable_label(*current == *kind, format!("{label} {}", counts[i])),
                    )
                {
                    *current = *kind;
                    ui.close();
                    ui.ctx().request_discard("Update media filter");
                }
            }
        });
        return;
    }
    let mut x = rect.right() - size.x;
    for (index, (label, kind)) in labels.into_iter().enumerate() {
        if !visible[index] {
            continue;
        }
        let selected = *current == kind || (single && current.is_none());
        let w = crate::status_bar::width(ui, &format!("{label} {}", counts[index]));
        let slot = Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, 24.0));
        let response = filter_button(ui, slot, label, counts[index], selected, !selected);
        if response.clicked() {
            *current = kind;
            ui.ctx().request_discard("Update media filter");
        }
        x += w + crate::chrome::ITEM_GAP;
    }
}

pub(super) enum GalleryFolderAction {
    Select(Option<PathBuf>),
    OpenTab(PathBuf),
    Unpin(PathBuf),
    Move(PathBuf, PathBuf),
}

pub(super) fn folder_pin(ui: &mut Ui, rect: Rect, path: &std::path::Path) -> Response {
    use crate::{
        chrome, fluent,
        localization::{self, Text},
    };
    let label = localization::text(ui.ctx(), Text::UnpinFolder);
    let response = ui
        .interact(
            rect,
            ui.id().with(("folder-pin", path)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .help_text(label);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            response.enabled(),
            format!("{label}: {}", crate::folder_navigation::folder_name(path)),
        )
    });
    fluent::paint(
        ui,
        rect,
        fluent::Kind::Pin,
        if response.hovered() || response.has_focus() {
            chrome::FOREGROUND
        } else {
            chrome::MUTED
        },
    );
    response
}

pub(super) fn gallery_source_popup(status: Id) -> Id {
    status.with("source-popup")
}

pub(super) fn empty_result(ui: &Ui, center: egui::Pos2, error: Option<crate::localization::Text>) {
    ui.painter().text(
        center,
        egui::Align2::CENTER_CENTER,
        crate::localization::text(
            ui.ctx(),
            error.unwrap_or(crate::localization::Text::NoMatchingFiles),
        ),
        FontId::proportional(crate::chrome::TEXT_LG),
        crate::chrome::MUTED,
    );
}

pub(super) fn search_editor(search: Rect, notice: Option<&str>) -> Rect {
    // Keep messages next to the editor during a search, never over the media.
    if notice.is_some() {
        let controls = 26. + f32::from(crate::chrome::PADDING) + 24.;
        let width = (search.width() - 150.).clamp(controls + SEARCH_MIN, controls + SEARCH_MAX);
        search.with_max_x((search.left() + width).min(search.right()))
    } else {
        search
    }
}

/// Shared status layout keeps search and filters within the same 24-point row.
pub(super) fn gallery_status(
    ui: &mut Ui,
    id: Id,
    counts: &[usize; 4],
    (folders, folder): (&[PathBuf], Option<&std::path::Path>),
    query: &mut String,
    filter: &mut Option<MediaKind>,
    (summary, notice): (&str, Option<&str>),
) -> Option<GalleryFolderAction> {
    use crate::localization::Text;
    let language = crate::localization::language(ui.ctx());
    let rect = ui.available_rect_before_wrap();
    let filter_width = filter_width(
        ui,
        counts,
        filter,
        (rect.width() - (31.0 + SEARCH_MIN + 26.0)).max(0.0),
    );
    let filters = egui::Rect::from_min_max(
        egui::pos2(rect.right() - filter_width, rect.top()),
        rect.max,
    );
    let search = egui::Rect::from_min_max(
        rect.min,
        egui::pos2((filters.left() - 2.0).max(rect.left()), rect.bottom()),
    );
    let editor = search_editor(search, notice);
    if crate::browser_controls::search(
        ui,
        editor,
        id,
        Text::GallerySearch.in_language(language),
        query,
    ) {
        ui.ctx().request_discard("Refresh Gallery search status");
    }
    let mut choice = None;
    let label = if crate::browser_controls::search_active(ui, id, query) {
        search.with_min_x((editor.right() + 2.).min(search.right()))
    } else {
        let gallery = Text::Gallery.in_language(language);
        let title = crate::gallery::title(folder, language);
        let width = ui
            .painter()
            .layout_no_wrap(
                title.clone(),
                FontId::proportional(crate::chrome::TEXT_MD),
                crate::chrome::MUTED,
            )
            .size()
            .x
            .ceil()
            + 18.0;
        let area = Rect::from_min_max(search.min + egui::vec2(28.0, 0.0), search.max);
        // Keep space for the hovered filename even with a long folder name.
        let width = width.min(SEARCH_MAX).min((area.width() * 0.6).max(18.0));
        let button = area.with_max_x((area.left() + width).min(area.right()));
        if button.width() >= 18.0 {
            let popup = gallery_source_popup(id);
            let response = selector_button(ui, button, id.with("source"), popup, &title);
            crate::chrome::menu_popup(&response, popup)
                .align(egui::RectAlign::TOP_START)
                .gap(2.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_menu(|ui| {
                    let font = egui::TextStyle::Button.resolve(ui.style());
                    let width = folders
                        .iter()
                        .map(|path| crate::folder_navigation::folder_name(path))
                        .chain(std::iter::once(gallery.to_owned()))
                        .map(|name| {
                            ui.painter()
                                .layout_no_wrap(name, font.clone(), crate::chrome::FOREGROUND)
                                .size()
                                .x
                        })
                        .fold(0.0, f32::max)
                        + ui.spacing().interact_size.y
                        + 2.0 * ui.spacing().button_padding.x;
                    let row_height = ui.spacing().interact_size.y;
                    let pin_width = if folders.is_empty() { 0.0 } else { row_height };
                    // The popup remembers its previous width, even if it only
                    // contained Gallery. Let new or longer pins expand it again.
                    let screen = ui.ctx().content_rect();
                    let margin = egui::Frame::menu(ui.style()).total_margin().sum();
                    let max_width = (screen.width() - margin.x).max(1.0);
                    ui.set_width((width.ceil() + pin_width).min(max_width));
                    if !folders.is_empty() {
                        let available =
                            (button.top() - screen.top() - 16.0 - row_height).max(row_height);
                        ui.set_max_height(available + row_height + 4.0);
                        egui::ScrollArea::vertical()
                            .max_height(available)
                            .show_rows_popup_styled(
                                ui,
                                f32::from(ui.spacing().menu_margin.right),
                                row_height,
                                folders.len(),
                                |ui, range| {
                                    use crate::menu::pins;
                                    let (dragged, cancel) = pins::pin_drag(ui, folders);
                                    if let Some(pins::Action::Move(from, to)) = cancel {
                                        choice = Some(GalleryFolderAction::Move(from, to));
                                    }
                                    for path in &folders[range] {
                                        let (_, action) = pins::row(
                                            ui,
                                            path,
                                            dragged,
                                            Some(folder == Some(path.as_path())),
                                        );
                                        if let Some(action) = action {
                                            choice = Some(match action {
                                                pins::Action::Move(from, to) => {
                                                    GalleryFolderAction::Move(from, to)
                                                }
                                                pins::Action::Unpin(path) => {
                                                    GalleryFolderAction::Unpin(path)
                                                }
                                                pins::Action::Open(path, background) => {
                                                    ui.close();
                                                    if background {
                                                        GalleryFolderAction::OpenTab(path)
                                                    } else {
                                                        GalleryFolderAction::Select(Some(path))
                                                    }
                                                }
                                            });
                                        }
                                    }
                                },
                            );
                        crate::chrome::separator(ui);
                    }
                    if crate::chrome::menu_checkbox(ui, &mut folder.is_none(), gallery).clicked() {
                        choice = Some(GalleryFolderAction::Select(None));
                        ui.close();
                    }
                });
        }
        area.with_min_x((button.right() + 2.0).min(area.right()))
    };
    if label.width() > 2. * crate::chrome::TAB_PADDING {
        let color = if notice.is_some() {
            crate::chrome::FOREGROUND
        } else {
            crate::chrome::MUTED
        };
        crate::status_bar::item_at(
            ui,
            label,
            egui::RichText::new(notice.unwrap_or(summary))
                .size(crate::chrome::TEXT_MD)
                .color(color),
            false,
        );
    }
    crate::browser_controls::filters(ui, filters, counts, filter);
    choice
}
