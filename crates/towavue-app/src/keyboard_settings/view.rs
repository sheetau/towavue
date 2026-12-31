use super::*;
use crate::chrome::MenuPopup as _;

impl KeyboardSettings {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        bindings: &ShortcutBindings,
        enabled: bool,
    ) -> Option<Change> {
        let display_language = language(ui.ctx());
        if ui.input(|input| {
            !input.focused || input.events.contains(&egui::Event::WindowFocused(false))
        }) {
            self.cancel_capture();
        }
        let frame = ui.ctx().cumulative_frame_nr();
        if (enabled || self.edit.is_some()) && self.last_capture_frame != Some(frame) {
            self.last_capture_frame = Some(frame);
            let focused = enabled
                && (self.search_focused(ui.ctx())
                    || self.search_id.is_some_and(|id| {
                        ui.memory(|memory| {
                            memory.focused().is_none() && memory.had_focus_last_frame(id)
                        }) && ui.input(|input| input.key_pressed(egui::Key::Escape))
                    }));
            let capture = self.capturing();
            ui.input_mut(|input| {
                input.events.retain(|event| {
                    if let egui::Event::Key {
                        key,
                        pressed,
                        repeat,
                        modifiers,
                        ..
                    } = event
                    {
                        if let Some(stroke) = egui_stroke(*key, *modifiers) {
                            let control = focused && Self::search_control(&stroke);
                            if *pressed && !*repeat {
                                if control {
                                    self.apply_search_control(&stroke);
                                } else if capture {
                                    self.capture(stroke);
                                }
                            }
                            return !capture && !control;
                        }
                        return !capture;
                    }
                    // Native capture is intercepted before egui; this also prevents
                    // recorded characters from entering the offscreen search editor.
                    !(matches!(event, egui::Event::Text(_)) && (capture || self.capturing()))
                });
            });
        }
        let mut change = None;
        let available = ui.available_rect_before_wrap();
        let body = egui::Rect::from_min_max(
            available.min + egui::vec2(8.0, 8.0),
            egui::pos2(
                (available.right() - 8.0).max(available.left() + 8.0),
                available.bottom(),
            ),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            if !enabled || self.edit.is_some() {
                let opacity = ui.opacity();
                ui.disable();
                ui.set_opacity(opacity);
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.visuals_mut().clip_rect_margin = 0.0;
            self.search(ui);
            if self.record_search {
                ui.label(Text::RecordingKeysHelp.in_language(display_language));
            }
            ui.add_space(8.0);
            let rows = self.rows_in(bindings, display_language);
            let row_width = ui.available_width();
            let command_width = row_width * 0.42;
            let keys_width = row_width * 0.25;
            let (header, _) =
                ui.allocate_exact_size(egui::vec2(row_width, 24.0), egui::Sense::hover());
            for (left, width, text) in [
                (
                    34.0,
                    command_width - 34.0,
                    Text::KeyboardCommand.in_language(display_language),
                ),
                (
                    command_width,
                    keys_width,
                    Text::CommandOpenKeyboardSettings.in_language(display_language),
                ),
                (
                    command_width + keys_width,
                    (row_width - command_width - keys_width).max(0.0),
                    Text::KeyboardWhen.in_language(display_language),
                ),
            ] {
                cell_label(
                    ui,
                    egui::Rect::from_min_size(
                        header.min + egui::vec2(left + 4.0, 0.0),
                        egui::vec2((width - 8.0).max(0.0), 24.0),
                    ),
                    text,
                );
            }
            ui.add_space(1.0);
            if rows.is_empty() {
                let list = ui.available_rect_before_wrap();
                ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
                    ui.shrink_clip_rect(list);
                    crate::browser_controls::empty_result(
                        ui,
                        list.center(),
                        Some(Text::NoMatchingShortcuts),
                    );
                });
                let label = Text::NoMatchingShortcuts.in_language(display_language);
                let response =
                    ui.interact(list, ui.id().with("no-shortcuts"), egui::Sense::hover());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), label)
                });
            }
            let focused_row = self.row_focus.and_then(|(command, slot, id)| {
                ui.memory(|memory| memory.has_focus(id))
                    .then(|| {
                        rows.iter()
                            .position(|row| row.command.id == command && row.slot == slot)
                    })
                    .flatten()
            });
            let navigation = if focused_row.is_some() {
                crate::list_navigation::Navigation::for_list(ui)
            } else {
                Default::default()
            };
            let count = rows.len();
            let height = chrome::ROW_HEIGHT;
            let row_pitch = height + chrome::ITEM_GAP;
            let reveal = focused_row.filter(|_| navigation.moved()).map(|index| {
                navigation.destination(index, count, ui.available_height(), row_pitch)
            });
            let mut bar = ui.available_rect_before_wrap();
            crate::scroll_style::control_style(ui.style_mut());
            bar.max.y = (bar.bottom() - 8.0).max(bar.top());
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt("keyboard-rows")
                .scroll_bar_rect(bar);
            if let Some(index) = reveal {
                let offset = egui::scroll_area::State::load(
                    ui.ctx(),
                    ui.make_persistent_id(egui::IdSalt::new("keyboard-rows")),
                )
                .map_or(0.0, |state| state.offset.y);
                let row_top = chrome::ITEM_GAP + index as f32 * row_pitch;
                let top = if index == 0 { 0.0 } else { row_top };
                let bottom = row_top + height + if index + 1 == count { 8.0 } else { 0.0 };
                // The scroll viewport and virtual rows round independently at fractional DPI.
                let minimum = (bottom - ui.available_height() + 0.5 / ui.ctx().pixels_per_point())
                    .clamp(0.0, top);
                scroll = scroll.vertical_scroll_offset(offset.clamp(minimum, top));
            } else if let Some(offset) =
                crate::list_navigation::unfocused_scroll(ui, "keyboard-rows", row_pitch)
            {
                scroll = scroll.vertical_scroll_offset(offset);
            }
            ui.spacing_mut().item_spacing.y = chrome::ITEM_GAP;
            let draw_rows = |ui: &mut egui::Ui, range: std::ops::Range<usize>| {
                for index in range {
                    let row = &rows[index];
                    ui.push_id((row.command.id, row.slot), |ui| {
                        let (rect, response) = ui
                            .allocate_exact_size(egui::vec2(row_width, 24.0), egui::Sense::click());
                        if reveal == Some(index) {
                            response.request_focus();
                        }
                        if response.has_focus() {
                            self.row_focus = Some((row.command.id, row.slot, response.id));
                        }
                        // The edit button is a child hit target: keep the row hovered
                        // while the pointer crosses onto it, so it cannot disappear.
                        let hovered = response.contains_pointer() || response.has_focus();
                        if hovered || index % 2 == 1 {
                            let fill = if hovered {
                                chrome::SURFACE_HOVER
                            } else {
                                chrome::FLOATING_BACKGROUND
                            };
                            ui.painter().rect_filled(rect, chrome::RADIUS_XS, fill);
                        }
                        let edit_rect = egui::Rect::from_min_size(
                            rect.min + egui::vec2(4.0, 2.0),
                            egui::Vec2::splat(20.0),
                        );
                        let edit = hovered.then(|| {
                            let (glyph, label) = if row.slot.is_some() {
                                (
                                    fluent::Kind::Edit,
                                    Text::EditKeybinding.in_language(display_language),
                                )
                            } else {
                                (
                                    fluent::Kind::Add,
                                    Text::AddKeybinding.in_language(display_language),
                                )
                            };
                            icon(ui, edit_rect, glyph, label, false, None)
                        });
                        for (left, width, text) in [
                            (
                                34.0,
                                command_width - 34.0,
                                row.command.title_in(display_language),
                            ),
                            (command_width, keys_width, &row.keys),
                            (
                                command_width + keys_width,
                                (row_width - command_width - keys_width).max(0.0),
                                &row.when,
                            ),
                        ] {
                            let cell = egui::Rect::from_min_size(
                                rect.min + egui::vec2(left, 0.0),
                                egui::vec2(width, 24.0),
                            );
                            cell_label(ui, cell.shrink2(egui::vec2(4.0, 0.0)), text);
                        }
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                response.enabled(),
                                format!("{}: {}", row.command.title_in(display_language), row.keys),
                            )
                        });
                        if edit.is_some_and(|response| response.clicked())
                            || response.double_clicked()
                            || ui.input(|input| {
                                input.has_accesskit_action_request(
                                    response.id,
                                    egui::accesskit::Action::Click,
                                )
                            })
                            || response.has_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter))
                        {
                            self.begin_edit(row.command.id, row.slot, bindings);
                        }
                        egui::Popup::context_menu(&response).show_menu(|ui| {
                            let mut rows = chrome::Dropdown::new(ui);
                            if rows
                                .row(
                                    ui,
                                    true,
                                    false,
                                    Text::EditKeybinding.in_language(display_language),
                                )
                                .clicked()
                            {
                                self.begin_edit(row.command.id, row.slot, bindings);
                                ui.close();
                            }
                            if rows
                                .row(
                                    ui,
                                    true,
                                    false,
                                    Text::AddKeybinding.in_language(display_language),
                                )
                                .clicked()
                            {
                                self.begin_edit(row.command.id, None, bindings);
                                ui.close();
                            }
                            if rows
                                .row(
                                    ui,
                                    row.slot.is_some(),
                                    false,
                                    Text::RemoveKeybinding.in_language(display_language),
                                )
                                .clicked()
                            {
                                let mut replacement = bindings.all(row.command.id).to_vec();
                                if let Some(slot) = row.slot {
                                    replacement.remove(slot);
                                }
                                change = Some(Change {
                                    command: row.command.id,
                                    expected: bindings.all(row.command.id).to_vec(),
                                    replacement,
                                });
                                ui.close();
                            }
                            if rows
                                .row(
                                    ui,
                                    true,
                                    false,
                                    Text::ResetKeybindings.in_language(display_language),
                                )
                                .clicked()
                            {
                                change = Some(Change {
                                    command: row.command.id,
                                    expected: bindings.all(row.command.id).to_vec(),
                                    replacement: shortcuts::defaults().all(row.command.id).to_vec(),
                                });
                                ui.close();
                            }
                            rows.finish(ui);
                        });
                    });
                }
            };
            scroll.show_rows_padded_styled(ui, height, count, [chrome::ITEM_GAP, 8.0], draw_rows);
            let rule = egui::Stroke::new(1.0, chrome::TRACK);
            ui.painter()
                .hline(header.x_range(), header.bottom() + 0.5, rule);
        });
        self.edit_dialog(ui.ctx(), bindings).or(change)
    }

    fn search(&mut self, ui: &mut egui::Ui) {
        let display_language = language(ui.ctx());
        let (outer, _) = ui.allocate_exact_size(
            egui::vec2(
                ui.available_width(),
                chrome::SEARCH_BUTTON_SIZE + 2.0 * chrome::ITEM_GAP,
            ),
            egui::Sense::hover(),
        );
        let background = ui.painter().add(egui::Shape::Noop);
        let button_step = chrome::SEARCH_BUTTON_SIZE + 1.0;
        let buttons = [0.0, button_step, 2.0 * button_step].map(|offset| {
            egui::Rect::from_min_size(
                outer.right_top()
                    + egui::vec2(
                        -chrome::SEARCH_BUTTON_SIZE - chrome::ITEM_GAP - offset,
                        chrome::ITEM_GAP,
                    ),
                egui::Vec2::splat(chrome::SEARCH_BUTTON_SIZE),
            )
        });
        let text_rect = egui::Rect::from_min_max(
            outer.min,
            egui::pos2(buttons[2].left() - 2.0, outer.bottom()),
        );
        let search = ui.put(text_rect, |ui: &mut egui::Ui| {
            ui.spacing_mut().text_edit_width = f32::INFINITY;
            crate::resize::unframed_text_input(
                ui,
                Text::SearchKeybindings.in_language(display_language),
                &mut self.query,
            )
        });
        self.search_id = Some(search.id);
        if self.focus_search {
            search.request_focus();
            self.focus_search = false;
        }
        if icon(
            ui,
            buttons[2],
            fluent::Kind::Keyboard,
            Text::RecordKeys.in_language(display_language),
            self.record_search,
            Some("Alt+K"),
        )
        .clicked()
        {
            self.record_search = !self.record_search;
            self.recorded.clear();
            search.request_focus();
        }
        if icon(
            ui,
            buttons[1],
            fluent::Kind::ArrowSortDownLines,
            Text::SortByPrecedence.in_language(display_language),
            self.precedence,
            Some("Alt+P"),
        )
        .clicked()
        {
            self.precedence = !self.precedence;
            search.request_focus();
        }
        if ui
            .add_enabled_ui(!self.query.is_empty(), |ui| {
                icon(
                    ui,
                    buttons[0],
                    fluent::Kind::TabDismiss,
                    Text::ClearKeybindingSearch.in_language(display_language),
                    false,
                    Some("Escape"),
                )
            })
            .inner
            .clicked()
        {
            self.query.clear();
            self.recorded.clear();
            self.record_search = false;
            self.focus_search = true;
        }
        if search.has_focus() {
            // Escape clears this search instead of moving focus out before UI routing.
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    search.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                        ..Default::default()
                    },
                )
            });
        }
        let stroke = if search.has_focus() {
            egui::Stroke::new(1., chrome::MUTED)
        } else {
            ui.style().interact(&search).bg_stroke
        };
        ui.painter().set(
            background,
            egui::epaint::RectShape::new(
                outer,
                chrome::INPUT_RADIUS,
                ui.visuals().text_edit_bg_color(),
                stroke,
                egui::StrokeKind::Inside,
            ),
        );
    }

    fn edit_dialog(
        &mut self,
        context: &egui::Context,
        bindings: &ShortcutBindings,
    ) -> Option<Change> {
        let display_language = language(context);
        let edit = self.edit.as_mut()?;
        let mut change = None;
        let submit = std::mem::take(&mut edit.submit)
            || context
                .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let id = egui::Id::new("keyboard-edit");
        let previous = context.memory(|memory| memory.area_rect(id));
        let dialog = chrome::modal(context, id, false).show(context, |ui| {
            chrome::modal_body(
                ui,
                Text::KeyboardShortcut.in_language(display_language),
                &[],
                |ui| {
                    ui.label(Text::PressKeyCombination.in_language(display_language));
                    ui.spacing_mut().text_edit_width = f32::INFINITY;
                    chrome::text_edit(
                        ui,
                        egui::TextEdit::singleline(&mut edit.text)
                            .interactive(false)
                            .horizontal_align(egui::Align::Center)
                            .desired_width(f32::INFINITY),
                        false,
                    );
                    let parsed = edit.text.trim().parse::<KeySequence>();
                    if let Ok(sequence) = &parsed {
                        keycaps(ui, sequence);
                        let matches: Vec<_> = command_definitions()
                            .iter()
                            .filter(|other| {
                                other.id != edit.command
                                    && bindings.all(other.id).iter().any(|bound| {
                                        bound.strokes().starts_with(sequence.strokes())
                                            || sequence.strokes().starts_with(bound.strokes())
                                    })
                            })
                            .map(|other| other.title_in(display_language))
                            .collect();
                        if !matches.is_empty() {
                            ui.label(towavue_core::localization::formatted::also_used_by(
                                display_language,
                                &matches.join(", "),
                            ));
                        }
                        if submit {
                            let mut replacement = edit.expected.clone();
                            if let Some(slot) = edit.slot {
                                replacement[slot] = sequence.clone();
                            } else {
                                replacement.push(sequence.clone());
                            }
                            change = Some(Change {
                                command: edit.command,
                                expected: edit.expected.clone(),
                                replacement,
                            });
                        }
                    }
                },
            );
        });
        // The centered area anchors to its previous size. Resolve keycap and
        // conflict row changes now, before the next input or save notice.
        if previous.is_none_or(|rect| (rect.size() - dialog.response.rect.size()).length() > 0.1) {
            context.request_discard("shortcut recorder size changed");
        }
        // A final stroke and Enter can arrive together. Only the retained
        // pass should queue a save, without capturing the stroke twice.
        if submit && context.will_discard() {
            edit.submit = true;
            change = None;
        }
        if context.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.edit = None;
            self.cancel_capture();
        }
        change
    }
}

pub(super) fn icon(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    glyph: fluent::Kind,
    label: &str,
    selected: bool,
    shortcut: Option<&str>,
) -> egui::Response {
    let help = shortcut.map_or_else(|| label.to_owned(), |key| format!("{label} ({key})"));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id((label, glyph)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .help_text(help.clone())
        .disabled_help_text(help);
    let toggle = matches!(
        glyph,
        fluent::Kind::Keyboard | fluent::Kind::ArrowSortDownLines
    );
    let hovered = response.hovered() || response.has_focus();
    if glyph != fluent::Kind::TabDismiss && hovered {
        ui.painter()
            .rect_filled(rect, chrome::INPUT_RADIUS, chrome::SURFACE_HOVER);
    }
    let color = if selected || (!toggle && hovered) {
        chrome::FOREGROUND
    } else {
        chrome::MUTED
    };
    fluent::paint(ui, rect, glyph, color);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    response
}

fn cell_label(ui: &mut egui::Ui, rect: egui::Rect, text: &str) -> egui::Response {
    let response = ui
        .new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        )
        .add(
            egui::Label::new(text)
                .selectable(false)
                .truncate()
                .show_tooltip_when_elided(false),
        );
    if crate::hover_help::row_elided(&response) {
        response.help_text(text)
    } else {
        response
    }
}

fn keycaps(ui: &mut egui::Ui, sequence: &KeySequence) {
    let display_language = language(ui.ctx());
    let mut tokens = Vec::new();
    for (index, stroke) in sequence.strokes().iter().enumerate() {
        if index > 0 {
            tokens.push((
                Text::ChordTo.in_language(display_language).to_owned(),
                false,
            ));
        }
        for (index, key) in stroke.to_string().split('+').enumerate() {
            if index > 0 {
                tokens.push(("+".to_owned(), false));
            }
            tokens.push((key.to_owned(), true));
        }
    }
    if tokens.is_empty() {
        return;
    }
    let width = ui.available_width();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut rows = vec![(0.0_f32, Vec::new())];
    for (text, cap) in tokens {
        let galley = ui
            .painter()
            .layout_no_wrap(text, font.clone(), chrome::MUTED);
        let size = galley.size().x + if cap { 10.0 } else { 0.0 };
        if rows
            .last()
            .is_some_and(|(used, row)| !row.is_empty() && used + 4.0 + size > width)
        {
            rows.push((0.0, Vec::new()));
        }
        let (used, row) = rows.last_mut().expect("keycap row");
        *used += size + if row.is_empty() { 0.0 } else { 4.0 };
        row.push((galley, cap, size));
    }
    // Measure complete rows before centering; egui's main alignment aligns each
    // allocation, rather than centering a sequence of differently sized widgets.
    for (used, row) in rows {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
        let mut left = rect.center().x - used * 0.5;
        for (galley, cap, size) in row {
            let bounds = chrome::keycap_rect(
                ui,
                egui::pos2(left + size * 0.5, rect.center().y),
                egui::vec2(size, galley.size().y + 6.0),
            );
            if cap {
                ui.painter().rect(
                    bounds,
                    3.0,
                    chrome::BACKGROUND,
                    egui::Stroke::new(1.0, chrome::BORDER),
                    egui::StrokeKind::Inside,
                );
            }
            let origin = egui::pos2(
                left + if cap { 5.0 } else { 0.0 },
                bounds.center().y - galley.size().y * 0.5,
            );
            ui.painter().galley(origin, galley, chrome::MUTED);
            left += size + 4.0;
        }
    }
}
