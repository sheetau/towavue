use super::*;
use towavue_core::{ListingOrder, OrderKey, SortDirection};

pub(crate) fn order_label(key: OrderKey) -> Text {
    match key {
        OrderKey::Shell => Text::OrderShell,
        OrderKey::Name => Text::OrderName,
        OrderKey::Created => Text::OrderCreated,
        OrderKey::Modified => Text::OrderModified,
        OrderKey::Accessed => Text::OrderAccessed,
        OrderKey::Size => Text::OrderSize,
        OrderKey::Extension => Text::SavePickerExtension,
    }
}

pub(crate) fn order_keys(folders: bool) -> impl Iterator<Item = OrderKey> + Clone {
    ListingOrder::KEYS
        .into_iter()
        .filter(move |&key| ListingOrder::valid_for(key, folders))
}

pub(crate) const ORDER_DIRECTIONS: [(SortDirection, Text); 2] = [
    (SortDirection::Ascending, Text::OrderAscending),
    (SortDirection::Descending, Text::OrderDescending),
];

pub(crate) fn submenu(
    ui: &mut egui::Ui,
    folders: bool,
    requested: Option<egui::Id>,
    ancestor: Option<egui::Rect>,
    choices: &mut Choices,
) -> egui::Response {
    let (title, order) = if folders {
        (Text::DirectoryOrder, choices.directory_order)
    } else {
        (Text::MediaOrder, choices.media_order)
    };
    numeric::submenu(ui, title, true, requested, ancestor, |ui, available| {
        let keyboard = MenuKeyboard::begin(ui);
        let back = keyboard.left;
        let mut items = Vec::new();
        let keys = order_keys(folders);
        let directions = ORDER_DIRECTIONS;
        let width = keys
            .clone()
            .map(order_label)
            .chain(directions.map(|(_, label)| label))
            .map(|label| sizing::text_width(ui, text(ui.ctx(), label)))
            .fold(0.0, f32::max)
            + ui.spacing().interact_size.y
            + 2.0 * ui.spacing().button_padding.x
            + 1.0;
        ui.set_width(width.min(available));
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let height = sizing::height(ui);
        crate::logo_menu::drag::scroll(ui, egui::Id::new(title), height, |ui| {
            let mut row = |ui: &mut egui::Ui, label, value: ListingOrder, enabled| {
                let mut checked = enabled && value == order;
                let response = ui
                    .add_enabled_ui(enabled, |ui| {
                        crate::chrome::menu_checkbox(ui, &mut checked, text(ui.ctx(), label))
                    })
                    .inner;
                if response.gained_focus() {
                    response.scroll_to_me(None);
                }
                items.push((response.id, response.enabled()));
                if enabled && crate::logo_menu::drag::clicked(&response) && value != order {
                    choices.order_change = Some((folders, value));
                }
            };
            for key in keys {
                row(ui, order_label(key), ListingOrder { key, ..order }, true);
            }
            crate::chrome::separator(ui);
            for (direction, label) in directions {
                row(
                    ui,
                    label,
                    ListingOrder { direction, ..order },
                    order.key != OrderKey::Shell,
                );
            }
        });
        keyboard.finish(ui, items);
        (None, back)
    })
    .0
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::{Action, ActionRequest, TreeId};

    #[test]
    fn view_order_submenus_select_fields_and_directions_independently() {
        for (folders, target) in [(false, "Date created"), (true, "Descending")] {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.global_style_mut(crate::chrome::style);
            let shortcuts = crate::shortcuts::defaults();
            let mut data = MenuData::default();
            data.choices.directory_order.key = OrderKey::Name;
            let mut frame = |events| {
                context
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1100.0, 1800.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            ui.menu_button("Menu", |ui| {
                                assert!(
                                    show_items(
                                        ui,
                                        Text::MenuView,
                                        CommandContext::default(),
                                        &shortcuts,
                                        &mut data,
                                        None
                                    )
                                    .0
                                    .is_none()
                                );
                            });
                        },
                    )
                    .platform_output
                    .accesskit_update
                    .expect("menu tree")
            };
            for label in [
                "Menu",
                if folders {
                    "Folder order"
                } else {
                    "Media order"
                },
                target,
            ] {
                for _ in 0..4 {
                    frame(vec![]);
                }
                let tree = frame(vec![]);
                let id = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| {
                        node.label()
                            .is_some_and(|v| v.trim_end_matches('⏵').trim() == label)
                    })
                    .unwrap_or_else(|| panic!("missing {label}"))
                    .0;
                if label == target {
                    let selected = if folders { "Name" } else { "Explorer order" };
                    assert!(
                        tree.nodes
                            .iter()
                            .any(|(_, node)| node.label() == Some(selected)
                                && node.toggled() == Some(egui::accesskit::Toggled::True))
                    );
                    if folders {
                        assert!(
                            !tree
                                .nodes
                                .iter()
                                .any(|(_, node)| node.label() == Some("Extension"))
                        );
                    }
                }
                frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target_tree: TreeId::ROOT,
                    target_node: id,
                    data: None,
                })]);
            }
            let (scope, choice) = data.choices.order_change.expect("menu selection");
            assert_eq!(scope, folders);
            assert_eq!(
                choice,
                if folders {
                    ListingOrder {
                        key: OrderKey::Name,
                        direction: SortDirection::Descending,
                    }
                } else {
                    ListingOrder {
                        key: OrderKey::Created,
                        direction: SortDirection::Ascending,
                    }
                }
            );
        }
    }
}
