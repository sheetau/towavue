//! A separate vertical viewport shared by the two browser sources and Gallery.
use egui::{Rect, Vec2, pos2};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use towavue_runtime_windows::{MediaCounts, PinCounts};

use crate::{
    AppEvent, Application, UiAction, chrome,
    hover_help::HoverHelp,
    thumbnail_menu::{self, Action, Intent, Scope},
    thumbnail_view::{
        self as view, GALLERY_CELL_SIZE as CELL, GALLERY_DIAMETER as DIAMETER, GALLERY_GAP as GAP,
        swipe,
    },
};
const SIZE: f32 = 100.;
const PITCH: f32 = SIZE + 10.;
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
        let media_cell = if tab { CELL } else { DIAMETER };
        // Preserve the Gallery cell's inset on both sides of the smaller square.
        let cell = SIZE + media_cell - DIAMETER;
        let mut grid = full;
        grid.min.x += cell + GAP;
        if grid.width() < media_cell + 2. * view::gallery_minimum_inset(full.width()) {
            return None;
        }
        let (left, padding) = if tab {
            (
                view::gallery_side_inset(grid.width()),
                GAP + (CELL - DIAMETER) / 2.,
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
        let first = ((offset - self.padding - SIZE) / PITCH).floor() as isize + 1;
        let end = ((offset + self.bounds.height() - self.padding) / PITCH).ceil() as usize;
        (first.max(0) as usize).min(count)..end.min(count)
    }
}

#[derive(Default)]
pub(super) struct Sidebar {
    offset: f32,
    swipe: swipe::State,
    wheel_active: bool,
    counts: Option<PinCounts>,
    shown: bool,
    settle_until: f64,
}

impl Sidebar {
    pub fn finish_frame(&mut self) {
        if !std::mem::take(&mut self.shown)
            && let Some(worker) = &mut self.counts
        {
            worker.request(&[]);
        }
    }
}

fn paint(
    ui: &egui::Ui,
    square: Rect,
    name: String,
    counts: Option<MediaCounts>,
    selected: bool,
    hovered: bool,
) {
    let border = if selected {
        chrome::FOREGROUND
    } else if hovered {
        chrome::MUTED
    } else {
        chrome::FAINT
    };
    ui.painter().rect_stroke(
        square,
        0.,
        egui::Stroke::new(1., border),
        egui::StrokeKind::Inside,
    );
    let content = square.shrink(f32::from(chrome::ITEM_PADDING));
    let line = |text, size| {
        crate::hover_help::filename_galley(
            ui,
            text,
            chrome::FOREGROUND,
            content.width(),
            1,
            size,
            0.,
        )
    };
    let title = line(name, chrome::TEXT_MD);
    let rows = counts.map(|c| {
        towavue_core::localization::formatted::pin_media_counts(
            crate::localization::language(ui.ctx()),
            c.images,
            c.videos,
            c.audio,
        )
        .map(|label| line(label, chrome::TEXT_SM))
    });
    let gap = 10.;
    let height = title.size().y
        + rows.as_ref().map_or(0., |rows| {
            gap + rows.iter().map(|r| r.size().y).sum::<f32>()
        });
    let painter = ui.painter().with_clip_rect(content);
    let mut y = content.center().y - height / 2.;
    for (i, row) in std::iter::once(title)
        .chain(rows.into_iter().flatten())
        .enumerate()
    {
        if i == 1 {
            y += gap;
        }
        let size = row.size();
        painter.galley(
            pos2(content.center().x - size.x / 2., y),
            row,
            chrome::FOREGROUND,
        );
        y += size.y;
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
        state.shown = true;
        let delay = state.settle_until - ui.input(|i| i.time);
        if delay > 0. {
            ctx.request_repaint_after(Duration::from_secs_f64(delay));
        } else if state.counts.is_none() && !visible.is_empty() {
            let notify = Arc::clone(&self.notify);
            state.counts = PinCounts::new(move || notify(AppEvent::PinCountsReady)).ok();
        }
        if let Some(worker) = &mut state.counts {
            worker.request(if delay > 0. {
                &[]
            } else {
                &pins[visible.clone()]
            });
        }
        let mut excluded = Vec::with_capacity(visible.len());
        for index in visible {
            let path = &pins[index];
            let square = column.square(index, state.offset);
            let name = crate::folder_navigation::folder_name(path);
            let card = ui
                .interact(square, id.with(path), egui::Sense::click())
                .help_path(path);
            card.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, !blocked, name.clone())
            });
            let counts = state.counts.as_ref().and_then(|worker| worker.get(path));
            paint(
                ui,
                square,
                name,
                counts,
                selected.as_ref() == Some(path),
                !blocked && card.hovered(),
            );
            excluded.push(square);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_export::tests::frame;
    use egui::vec2;
    use std::time::Instant;
    use towavue_core::{MediaKind, PlaybackState};

    #[test]
    fn pin_pitch_outer_margins_and_grid_gaps() {
        for width in [480., 660., 1100., 1920.] {
            let full = Rect::from_min_size(pos2(0., 25.), vec2(width, 400.));
            for tab in [true, false] {
                let column = Column::new(full, tab).expect("space for both");
                let square = column.square(0, 0.);
                assert_eq!(column.square(1, 0.).top() - square.top(), 110.);
                assert_eq!(square.width(), 100.);
                if tab {
                    assert_eq!(
                        square.center().x,
                        view::gallery_side_inset(column.grid.width()) + 58.
                    );
                    assert_eq!(square.center().y, 131.);
                    assert_eq!(
                        view::gallery_side_inset(column.grid.width()) + column.grid.left()
                            - square.right(),
                        GAP + 8.
                    );
                } else {
                    assert_eq!(
                        column.grid.left() + view::pin_alignment(column.grid).0 - square.right(),
                        48.
                    );
                    assert_eq!(square.top(), 117.);
                }
                assert!(column.visible(0., 10000).len() <= 4);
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

    #[test]
    fn pin_labels_and_border_keep_their_size_and_spacing() {
        let ctx = crate::fonts::test_context();
        ctx.global_style_mut(chrome::style);
        let square = Rect::from_min_size(pos2(20., 20.), Vec2::splat(SIZE));
        for density in [1., 1.25, 2.] {
            ctx.set_pixels_per_point(density);
            for (selected, hovered, border) in [
                (false, false, chrome::FAINT),
                (false, true, chrome::MUTED),
                (true, false, chrome::FOREGROUND),
                (true, true, chrome::FOREGROUND),
            ] {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(180.))),
                        ..Default::default()
                    },
                    |ui| {
                        paint(
                            ui,
                            square,
                            "A long folder name that needs an ellipsis".into(),
                            Some(MediaCounts {
                                images: 1,
                                videos: 0,
                                audio: 2,
                            }),
                            selected,
                            hovered,
                        );
                    },
                );
                assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.rect==square&&r.stroke.width==1.&&r.stroke.color==border&&r.stroke_kind==egui::StrokeKind::Inside)));
                let lines: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some(t),
                        _ => None,
                    })
                    .collect();
                assert_eq!(lines.len(), 4);
                assert!(lines[0].galley.elided);
                for (index, line) in lines.iter().enumerate() {
                    let format = &line.galley.job.sections[0].format;
                    assert_eq!(format.color, chrome::FOREGROUND);
                    assert_eq!(
                        format.font_id.size,
                        if index == 0 {
                            chrome::TEXT_MD
                        } else {
                            chrome::TEXT_SM
                        }
                    );
                    assert!(line.galley.size().x <= 86.5);
                    assert_eq!(line.galley.rows.len(), 1);
                    assert!(
                        (line.pos.x + line.galley.size().x / 2. - square.center().x).abs() < 1.
                    );
                }
                assert_eq!(lines[1].galley.text(), "1 image");
                assert_eq!(lines[2].galley.text(), "0 videos");
                assert_eq!(lines[3].galley.text(), "2 audio files");
                assert!(
                    (lines[1].pos.y - lines[0].pos.y - lines[0].galley.size().y - 10.).abs() < 1.
                );
                let bottom = lines[3].pos.y + lines[3].galley.size().y;
                assert!(((lines[0].pos.y + bottom) / 2. - square.center().y).abs() < 1.);
            }
        }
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
