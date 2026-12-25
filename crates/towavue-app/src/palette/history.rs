use super::*;
use crate::localization::{Text, language, text};
use towavue_core::localization::formatted;

impl CommandPalette {
    pub(super) fn show_commands(
        &mut self,
        ui: &mut egui::Ui,
        commands: CommandContext,
        shortcuts: &ShortcutBindings,
        history: &[CommandId],
        navigation: (Navigation, Option<egui::Modifiers>),
        query_changed: bool,
    ) -> Option<Choice> {
        let language = language(ui.ctx());
        let (navigation, enter) = navigation;
        let query = self.query[1..].trim().to_lowercase();
        let (matches, recent_count, direct_count) =
            search::ranked_available(&query, language, history, Some(commands));
        let enabled = vec![true; matches.len()];
        let previous_index = self.selected;
        self.selected = self
            .selected_command
            .and_then(|command| {
                matches
                    .iter()
                    .position(|definition| definition.id == command)
            })
            .filter(|index| enabled[*index])
            .or_else(|| enabled.iter().position(|enabled| *enabled));
        self.selected = navigate_enabled(self.selected, &enabled, navigation, self.list_height);
        let selection_changed = previous_index != self.selected
            || self.selected_command != self.selected.map(|index| matches[index].id);
        self.selected_command = self.selected.map(|index| matches[index].id);
        let mut chosen = enter.zip(self.selected_command).map(|(modifiers, id)| {
            if modifiers.ctrl && !modifiers.alt {
                Choice::Configure(id)
            } else {
                Choice::Command(id)
            }
        });
        let context = ui.ctx().clone();
        overlay_scroll_bar(ui);
        let output = egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .min_scrolled_height(1.0)
            .max_height(Hints::list_height(ui, self.selected_command.is_some()))
            .show_popup_styled(ui, crate::chrome::PADDING as f32, |ui| {
                row::clip_to_divider(ui);
                ui.spacing_mut().item_spacing.y = crate::chrome::ITEM_GAP;
                if matches.is_empty() {
                    row::heading(ui, text(ui.ctx(), Text::NoMatchingCommands));
                }
                for (index, definition) in matches.iter().enumerate() {
                    let group = if index == direct_count {
                        text(ui.ctx(), Text::SimilarCommands)
                    } else if index == 0 && recent_count > 0 {
                        text(ui.ctx(), Text::RecentlyUsed)
                    } else if index == recent_count && recent_count > 0 {
                        text(ui.ctx(), Text::OtherCommands)
                    } else {
                        ""
                    };
                    if !group.is_empty() {
                        row::category(ui, group);
                    }
                    // The command catalog documents every configured alternative, including
                    // keys temporarily owned by another mode (such as video rotation).
                    let shortcut = shortcuts
                        .all(definition.id)
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" / ");
                    let (_, row) =
                        ui.allocate_space(egui::vec2(ui.available_width(), RESULT_HEIGHT));
                    let mut row_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("command-row", definition.id))
                            .max_rect(row),
                    );
                    let ui = &mut row_ui;
                    let selected = self.selected == Some(index);
                    let controls = selected || ui.rect_contains_pointer(row);
                    let row_actions =
                        RowActions::new(row, index < recent_count && controls, controls);
                    let body = row_actions.body;
                    let title = search::title(definition, language);
                    let title = self.next_values.get(&definition.id).map_or_else(
                        || title.to_owned(),
                        |value| {
                            let action = Text::PaletteSetTo
                                .in_language(language)
                                .replace("{value}", value);
                            format!("{title} ({action})")
                        },
                    );
                    let title = self.original_files.title(definition.id, &title);
                    let background = ui.painter().add(egui::Shape::Noop);
                    let mut atoms = egui::Atoms::new((
                        highlight::label(
                            &title,
                            &query,
                            crate::chrome::TEXT_MD,
                            egui::Color32::PLACEHOLDER,
                        ),
                        egui::Atom::grow(),
                    ));
                    let mut caps = row::Keycaps::new(ui, &shortcut, selected);
                    let keys_elided = caps.fit_row(ui, body.width(), selected);
                    let cap_width = caps.width();
                    if cap_width > 0.0 {
                        atoms.push_right(
                            egui::Atom::default()
                                .atom_size(egui::vec2(cap_width + row::KEY_GAP, 0.0)),
                        );
                    }
                    let response = ui
                        .push_id(definition.id, |ui| row_button(ui, body, selected, atoms))
                        .inner;
                    let hint = self.original_files.hint(definition.id, language);
                    // Keep the full multi-stroke binding readable as text even
                    // when the wider key column can now fit every stroke.
                    let sequence = shortcut.split(" / ").any(|keys| keys.contains(' '));
                    if hint.is_some()
                        || crate::hover_help::row_elided(&response)
                        || keys_elided
                        || sequence
                    {
                        response.clone().help_ui(|ui| {
                            ui.set_max_width(
                                (context.content_rect().width() - 32.0).clamp(1.0, 588.0),
                            );
                            if let Some(hint) = hint {
                                ui.label(hint);
                            }
                            ui.add(
                                egui::Label::new(crate::hover_help::shortcut(&title, &shortcut))
                                    .wrap(),
                            );
                        });
                    }
                    ui.painter()
                        .set(background, row_background(ui, row, &response, selected));
                    caps.paint(
                        ui,
                        egui::Rect::from_min_max(
                            egui::pos2(body.right() - cap_width, body.top()),
                            body.max,
                        ),
                        selected,
                    );
                    context.accesskit_node_builder(response.id, |node| {
                        node.clear_toggled();
                        node.set_label(title.as_str());
                        if !shortcut.is_empty() {
                            node.set_description(shortcut.clone());
                        }
                    });
                    if (navigation.moved() || query_changed || selection_changed) && selected {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() && !query_changed {
                        chosen = Some(Choice::Command(definition.id));
                    }
                    if let Some(rect) = row_actions.configure {
                        let configure = ui
                            .push_id(("configure-command", definition.id), |ui| {
                                row_icon(ui, rect, crate::fluent::Kind::Settings)
                            })
                            .inner
                            .help_text(text(ui.ctx(), Text::ConfigureKeybinding));
                        context.accesskit_node_builder(configure.id, |node| {
                            node.set_label(formatted::configure_keybinding(
                                language,
                                options::title(definition.id, language)
                                    .unwrap_or_else(|| definition.title_in(language)),
                            ));
                        });
                        if configure.clicked() && !query_changed {
                            chosen = Some(Choice::Configure(definition.id));
                        }
                    }
                    if let Some(close_rect) = row_actions.remove {
                        let remove = ui
                            .push_id(("remove-command", definition.id), |ui| {
                                row_icon(ui, close_rect, crate::fluent::Kind::TabDismiss)
                            })
                            .inner
                            .help_text(text(ui.ctx(), Text::RemoveRecentlyUsed));
                        context.accesskit_node_builder(remove.id, |node| {
                            node.set_label(formatted::remove_recent_command(
                                language,
                                options::title(definition.id, language)
                                    .unwrap_or_else(|| definition.title_in(language)),
                            ));
                        });
                        if remove.clicked() && !query_changed {
                            chosen = Some(Choice::RemoveCommand(definition.id));
                            self.selected_command = None;
                        }
                    }
                }
            });
        self.list_height = output.inner_rect.height();
        if let Some(id) = self.selected_command {
            Hints::Command(id).paint(ui);
        }
        chosen
    }
}
