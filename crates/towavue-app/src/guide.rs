use super::*;
use crate::localization::{Language, Text};
use crate::palette::Keycaps;

pub(super) struct Guide {
    marker: Option<PathBuf>,
    language: Language,
    pages: [Page; 5],
    page: usize,
    body_size: std::cell::Cell<Option<(f32, f32, f32)>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Back,
    Next,
    Close,
    Interrupted,
}

struct Page {
    title: String,
    heading: &'static str,
    rows: Vec<Row>,
}

impl Page {
    fn show_body(&self, ui: &mut egui::Ui) {
        const HEADING_SIZE: f32 = 16.0;
        let mut heading = ui.painter().layout(
            self.heading.to_owned(),
            egui::FontId::proportional(HEADING_SIZE),
            chrome::FOREGROUND,
            ui.available_width(),
        );
        if ui.is_visible() {
            chrome::embolden_foreground(&mut heading, HEADING_SIZE);
        }
        ui.add(egui::Label::new(heading));
        chrome::modal_group_gap(ui);
        for row in &self.rows {
            row.show(ui);
        }
    }
}

struct Row {
    shortcut: String,
    body: &'static str,
}

impl Row {
    fn text(body: &'static str) -> Self {
        Self {
            shortcut: String::new(),
            body,
        }
    }

    fn show(&self, ui: &mut egui::Ui) {
        let width = ui.available_width();
        let padding = f32::from(chrome::PADDING);
        let label = |ui: &mut egui::Ui, text: &str| {
            ui.add(egui::Label::new(egui::RichText::new(text).color(chrome::MUTED)).wrap());
        };
        if self.shortcut.is_empty() {
            ui.add_space(3.0);
            label(ui, self.body);
            ui.add_space(3.0);
            return;
        }
        // Menu paths are ordinary text. Never draw them as keyboard chords.
        let keys = Keycaps::new(ui, &self.shortcut, true);
        if self.shortcut.contains(" > ") || keys.width() > width {
            label(ui, &self.shortcut);
            if !self.body.is_empty() {
                label(ui, self.body);
            }
            return;
        }
        let inline = !self.body.is_empty() && width >= keys.width() + 100.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = padding * 2.0;
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(keys.width(), chrome::CONTROL_HEIGHT),
                egui::Sense::hover(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &self.shortcut)
            });
            keys.paint(ui, rect, true);
            if inline {
                label(ui, self.body);
            }
        });
        if !inline && !self.body.is_empty() {
            label(ui, self.body);
        }
    }
}

// This rollout also introduces the guide to existing users. Keep the same
// marker on later updates. A development preview must not consume a release.
pub(super) fn marker(root: &Path, executable: &Path) -> PathBuf {
    let profile = executable.parent();
    let development = profile
        .and_then(Path::file_name)
        .is_some_and(|name| name == "release" || name == "debug")
        && profile
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|name| name == "target");
    root.join("towavue").join(if development {
        "welcome-dev-v2.seen"
    } else {
        "welcome-v1.seen"
    })
}

fn pages(language: Language, bindings: &ShortcutBindings) -> [Page; 5] {
    use CommandId::*;
    let t = |text: Text| text.in_language(language);
    let key = |id: CommandId| {
        bindings
            .get(id)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                let menu = match id {
                    OpenFile | GoToFile | OpenGallery | OpenReference => Text::File,
                    _ => Text::MenuView,
                };
                format!(
                    "{} > {}",
                    t(menu),
                    t(towavue_core::localization::command_text(id))
                )
            })
    };
    let line = |id, label| Row {
        shortcut: key(id),
        body: if bindings.get(id).is_none() && label == towavue_core::localization::command_text(id)
        {
            ""
        } else {
            t(label)
        },
    };
    let pair = |a, b| format!("{} / {}", key(a), key(b));
    let mut images = pair(PreviousImage, NextImage);
    let has = |id, name: &str| {
        bindings
            .all(id)
            .iter()
            .any(|binding| binding.to_string() == name)
    };
    if has(PreviousImage, "A") && has(NextImage, "D") && images != "A / D" {
        images.push_str(" / A / D");
    }
    let video = if has(TogglePause, "Space") {
        Text::GuideVideo
    } else {
        Text::GuideVideoMouse
    };
    let mut recent = line(GoToFile, Text::GuideRecent);
    if !bindings.all(GoToFile).is_empty() {
        recent.shortcut = bindings
            .all(GoToFile)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" / ");
    }
    let rows = [
        (
            Text::GuideFind,
            vec![
                Row {
                    shortcut: key(ToggleCommandPalette),
                    body: "",
                },
                Row::text(t(Text::GuideFindText)),
                Row::text(t(Text::GuideCustomize)),
            ],
        ),
        (
            Text::GuideOpen,
            vec![
                line(OpenFile, Text::CommandOpenFile),
                recent,
                Row::text(t(Text::GuideFilters)),
            ],
        ),
        (
            Text::GuideNavigate,
            vec![
                Row {
                    shortcut: pair(PreviousMedia, NextMedia),
                    body: t(Text::GuideAll),
                },
                Row {
                    shortcut: pair(PreviousSameKind, NextSameKind),
                    body: t(Text::GuideKind),
                },
                Row {
                    shortcut: images,
                    body: t(Text::GuideImages),
                },
                line(ToggleFilmstrip, Text::GuideFilmstrip),
                Row::text(t(Text::GuideDrag)),
            ],
        ),
        (
            Text::GuideTools,
            vec![
                line(OpenGallery, Text::GuideGallery),
                line(ToggleFolderView, Text::GuideFolderView),
                line(ToggleGalleryView, Text::GuideGalleryView),
                line(ToggleReadingMode, Text::GuideReading),
                line(ToggleTimeline, Text::GuideTimeline),
                Row::text(t(video)),
            ],
        ),
        (
            Text::Reference,
            vec![
                line(OpenReference, Text::NewReference),
                Row::text(t(Text::GuideReference)),
                Row::text(t(Text::GuideReferenceSave)),
            ],
        ),
    ];
    let count = rows.len();
    let mut page = 0;
    rows.map(|(heading, rows)| {
        page += 1;
        Page {
            title: format!("{} · {page}/{count}", t(Text::CommandWelcome)),
            heading: t(heading),
            rows,
        }
    })
}

impl Guide {
    fn body_height(&self, ui: &mut egui::Ui) -> f32 {
        let width = ui.available_width();
        let density = ui.ctx().pixels_per_point();
        if let Some((w, d, height)) = self.body_size.get()
            && w == width
            && d == density
        {
            return height;
        }
        // Measure with the actual row widgets and current bindings. Keep
        // inactive pages out of the visible and accessible widget trees.
        let mut height = 0.0_f32;
        for (index, page) in self.pages.iter().enumerate() {
            let mut measure = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("guide-measure", index))
                    .invisible(),
            );
            measure.set_width(width);
            measure
                .ctx()
                .accesskit_node_builder(measure.unique_id(), |node| node.set_hidden());
            page.show_body(&mut measure);
            height = height.max(measure.min_size().y);
        }
        if !ui.is_sizing_pass() {
            self.body_size.set(Some((width, density, height)));
        }
        height
    }

    pub(super) fn show(&self, context: &egui::Context) -> Option<Action> {
        let page = &self.pages[self.page];
        let last = self.page + 1 == self.pages.len();
        let labels = [
            Text::GuideBack,
            if last {
                Text::GuideFinish
            } else {
                Text::GuideNext
            },
        ]
        .map(|text| text.in_language(self.language));
        let mut action = None;
        let id = egui::Id::new("getting-started");
        let modal = chrome::modal(context, id, false).show(context, |ui| {
            // Both action labels share one slot, including when the footer wraps.
            let mut reserved = labels;
            let advance =
                [Text::GuideNext, Text::GuideFinish].map(|t| t.in_language(self.language));
            let width = |label: &str| {
                ui.painter()
                    .layout_no_wrap(
                        label.into(),
                        egui::FontId::proportional(chrome::TEXT_MD),
                        chrome::MUTED,
                    )
                    .size()
                    .x
            };
            reserved[1] = if width(advance[0]) > width(advance[1]) {
                advance[0]
            } else {
                advance[1]
            };
            let titles = self.pages.each_ref().map(|page| page.title.as_str());
            chrome::paged_modal_body(ui, &page.title, &titles, &reserved, |ui| {
                // Keep the reference line lengths with the shared modal type size.
                ui.set_width(ui.available_width().min(30.0 * chrome::TEXT_MD));
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(chrome::PADDING, 0))
                    .show(ui, |ui| {
                        let height = self.body_height(ui);
                        // Keep fractional glyph extents inside one shared page slot.
                        let (slot, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), height),
                            egui::Sense::hover(),
                        );
                        page.show_body(&mut ui.new_child(egui::UiBuilder::new().max_rect(slot)));
                    });
            });
            let buttons = chrome::actions_with_emphasis(
                ui,
                &[(labels[0], self.page > 0), (labels[1], true)],
                Some((1, reserved[1])),
            );
            if buttons[0].clicked() {
                action = Some(Action::Back);
            } else if buttons[1].clicked() {
                action = Some(Action::Next);
            }
        });
        if modal.is_top_modal && !modal.any_popup_open && action.is_none() {
            context.input_mut(|input| {
                if input.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                    action = Some(Action::Close);
                } else if input.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                    action = Some(Action::Next);
                }
            });
        }
        action
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn open_guide(&mut self, marker: Option<PathBuf>) {
        if self.modal_input_blocked() {
            return;
        }
        let language = self.language();
        self.guide = Some(Guide {
            marker,
            language,
            body_size: Default::default(),
            pages: pages(language, &self.shortcuts),
            page: 0,
        });
        self.request_redraw();
    }

    pub(super) fn guide_action(&mut self, action: Action) {
        let Some(guide) = self.guide.as_mut() else {
            return;
        };
        match action {
            Action::Back => guide.page = guide.page.saturating_sub(1),
            Action::Next if guide.page + 1 < guide.pages.len() => guide.page += 1,
            _ => {
                let marker = guide.marker.take();
                self.guide = None;
                self.refresh_pointer_position();
                if action != Action::Interrupted
                    && let Some(path) = marker
                    && let Some(parent) = path.parent()
                    && let Err(error) = std::fs::create_dir_all(parent)
                        .and_then(|_| std::fs::File::create_new(&path))
                    && error.kind() != std::io::ErrorKind::AlreadyExists
                {
                    towavue_runtime_windows::diagnostic!(
                        "Could not record guide completion: {error}"
                    );
                }
            }
        }
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_text(language: Language, bindings: &ShortcutBindings) -> [(String, String); 5] {
        pages(language, bindings).map(|page| {
            (
                page.title,
                page.rows
                    .into_iter()
                    .flat_map(|row| [row.shortcut, row.body.to_owned()])
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })
    }

    #[test]
    fn guide_follows_language_and_current_shortcuts() {
        let mut bindings = shortcuts::defaults();
        for language in [
            Language::English,
            Language::Japanese,
            Language::Russian,
            Language::Spanish,
        ] {
            let guide = page_text(language, &bindings);
            assert!(guide[0].1.contains("Ctrl+Shift+P"));
            for token in ["Ctrl+O", "Ctrl+P / Ctrl+T", "folder:", "@"] {
                assert!(guide[1].1.contains(token));
            }
            for token in ["Shift+Tab", "Ctrl+Left", "Ctrl+Right", "A / D"] {
                assert!(guide[2].1.contains(token), "{token}: {}", guide[2].1);
            }
            assert!(
                guide[2]
                    .1
                    .contains(Text::GuideFilmstrip.in_language(language))
            );
            assert!(guide[3].1.contains("Ctrl+E"));
            assert!(guide[4].1.contains("Ctrl+N") && guide[4].1.contains(".ref"));
            let speed = if language == Language::Japanese {
                "2倍速"
            } else {
                "2×"
            };
            assert!(guide[3].1.contains(speed));
            for (index, (title, _)) in guide.iter().enumerate() {
                assert_eq!(
                    title,
                    &format!(
                        "{} · {}/5",
                        Text::CommandWelcome.in_language(language),
                        index + 1
                    )
                );
            }
        }
        bindings.set(CommandId::ToggleCommandPalette, "F8".parse().expect("key"));
        bindings.remove(CommandId::TogglePause);
        let guide = page_text(Language::Japanese, &bindings);
        assert!(guide[0].1.starts_with("F8"));
        assert!(!guide[3].1.contains("Space"));
        bindings.remove(CommandId::OpenFile);
        bindings.remove(CommandId::ToggleFolderView);
        let guide = page_text(Language::English, &bindings);
        assert!(!guide[2].1.contains("speed boost"));
        assert_eq!(guide[1].1.lines().next(), Some("File > Open file"));
        assert!(guide[3].1.contains("View > "));
    }

    #[path = "visual.rs"]
    mod visual;

    fn sample(language: Language, page: usize) -> Guide {
        Guide {
            marker: None,
            language,
            body_size: Default::default(),
            pages: pages(language, &shortcuts::defaults()),
            page,
        }
    }

    #[test]
    fn guide_buttons_keycaps_and_keyboard_follow_the_modal_style() {
        let context = crate::fonts::test_context();
        context.global_style_mut(chrome::style);
        context.global_style_mut(|style| style.animation_time = 0.0);
        context.enable_accesskit();
        let mut time = 0.0;
        let mut frame = |page, events| {
            time += 0.25;
            let mut action = None;
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, 360.0),
                    )),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |_| {
                    action = sample(Language::English, page).show(&context);
                },
            );
            (output, action)
        };
        for _ in 0..3 {
            frame(0, vec![]);
        }
        let (out, _) = frame(0, vec![]);
        let buttons = &out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree")
            .nodes;
        let button = |label| {
            &buttons
                .iter()
                .find(|(_, n)| n.label() == Some(label))
                .expect("guide button")
                .1
        };
        assert!(button("Back").is_disabled());
        assert!(
            !buttons
                .iter()
                .any(|(_, node)| node.label() == Some("Close"))
        );
        let bounds = button("Next").bounds().expect("bounds");
        let point = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        let check_button = |output: &egui::FullOutput, color| {
            let mut fills = Vec::new();
            for shape in &output.shapes {
                if let egui::Shape::Rect(rect) = &shape.shape
                    && rect.rect.center().distance(point) < 1.0
                {
                    assert!(rect.stroke.is_empty(), "unexpected button border");
                    fills.push(rect.fill);
                }
            }
            assert_eq!(fills, [color]);
        };
        check_button(&out, chrome::FOREGROUND);
        let heading = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Find a command" => Some(&t.galley),
                _ => None,
            })
            .expect("separate page heading in its original case");
        assert_eq!(heading.job.sections[0].format.font_id.size, 16.0);
        let regular = context.fonts_mut(|fonts| fonts.layout_job((*heading.job).clone()));
        assert!(heading.num_vertices > regular.num_vertices);
        assert_eq!(
            out.shapes
                .iter()
                .filter(
                    |s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == egui::Color32::TRANSPARENT && r.stroke.color == chrome::KEYCAP_SELECTED_BORDER)
                )
                .count(),
            3
        );
        let (over, _) = frame(0, vec![egui::Event::PointerMoved(point)]);
        check_button(&over, chrome::MUTED);
        let click = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        check_button(&frame(0, vec![click(true)]).0, chrome::MUTED);
        assert_eq!(frame(0, vec![click(false)]).1, Some(Action::Next));
        for _ in 0..3 {
            frame(1, vec![]);
        }
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(frame(1, vec![key(egui::Key::Enter)]).1, Some(Action::Next));
        assert_eq!(
            frame(1, vec![key(egui::Key::Escape)]).1,
            Some(Action::Close)
        );
    }

    #[test]
    fn interrupted_guide_preserves_first_run_until_dismissal() {
        let Some(root) = crate::tests::isolated_test_root(
            "guide::tests::interrupted_guide_preserves_first_run_until_dismissal",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let marker = root.join("guide.seen");
        app.open_guide(Some(marker.clone()));
        assert!(app.modal_input_blocked());
        app.handle_ui_action(UiAction::Guide(Action::Next));
        assert_eq!(app.guide.as_ref().expect("guide").page, 1);
        app.handle_ui_action(UiAction::Guide(Action::Back));
        assert_eq!(app.guide.as_ref().expect("guide").page, 0);
        app.guide_action(Action::Interrupted);
        assert!(!app.modal_input_blocked() && !marker.exists());
        app.open_guide(Some(marker.clone()));
        for _ in 0..5 {
            app.handle_ui_action(UiAction::Guide(Action::Next));
        }
        assert!(!app.modal_input_blocked() && marker.exists());
        app.open_guide(None);
        app.handle_ui_action(UiAction::Guide(Action::Close));
        assert!(!app.modal_input_blocked());
    }

    #[test]
    fn localized_guide_keeps_actions_inside_short_and_narrow_views() {
        for language in [
            Language::English,
            Language::Japanese,
            Language::Russian,
            Language::Spanish,
        ] {
            let context = crate::fonts::test_context();
            context.global_style_mut(chrome::style);
            context.global_style_mut(|style| style.animation_time = 0.0);
            for (width, height, density) in [
                (640.0, 360.0, 1.0),
                (640.0, 360.0, 1.25),
                (310.0, 196.0, 1.25),
                (230.0, 170.0, 2.0),
            ] {
                context.set_pixels_per_point(density);
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
                let mut guide = sample(language, 0);
                let mut first = None;
                for page in [0, 1, 2, 3, 4, 2, 0] {
                    guide.page = page;
                    let draw = || {
                        context.run_ui(
                            egui::RawInput {
                                screen_rect: Some(screen),
                                ..Default::default()
                            },
                            |_| {
                                guide.show(&context);
                            },
                        )
                    };
                    for _ in 0..3 {
                        draw();
                    }
                    let out = draw();
                    if width >= 640.0 {
                        for shape in &out.shapes {
                            if let egui::Shape::Rect(cap) = &shape.shape
                                && cap.stroke.color == chrome::KEYCAP_SELECTED_BORDER
                            {
                                assert!(
                                    shape.clip_rect.right() >= cap.rect.right() + 0.5 / density,
                                    "keycap must have room for its right edge on page {page}"
                                );
                            }
                        }
                    }
                    fn find_rect(shape: &egui::Shape, fill: egui::Color32) -> Option<egui::Rect> {
                        match shape {
                            egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                            egui::Shape::Vec(items) => {
                                items.iter().find_map(|item| find_rect(item, fill))
                            }
                            _ => None,
                        }
                    }
                    let rect = |color| {
                        out.shapes
                            .iter()
                            .find_map(|item| find_rect(&item.shape, color))
                            .expect("visible frame or button")
                    };
                    let geometry = (rect(chrome::BACKGROUND), rect(chrome::FOREGROUND));
                    let expected = first.get_or_insert(geometry);
                    assert_eq!(*expected, geometry, "{language:?} {page} {width}");
                    for label in [
                        Text::GuideBack,
                        if page == 4 {
                            Text::GuideFinish
                        } else {
                            Text::GuideNext
                        },
                    ] {
                        let visible = out.shapes.iter().any(|shape| {
                            matches!(&shape.shape, egui::Shape::Text(text)
                                if text.galley.text() == label.in_language(language)
                                    && screen.expand(1.0).contains_rect(text.visual_bounding_rect()))
                        });
                        assert!(visible, "{language:?} {page} {width} {label:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn local_preview_and_installed_guide_have_independent_markers() {
        let root = Path::new("preferences");
        let preview = marker(root, Path::new("target/release/towavue.exe"));
        assert_eq!(preview, marker(root, Path::new("target/debug/towavue.exe")));
        assert_ne!(
            preview,
            marker(root, Path::new("Programs/towavue/towavue.exe"))
        );
    }
}
