//! Pinned folder menus share one snapshot and the same open/unpin actions.
use super::*;
use crate::{AppEvent, Application, FolderIntent, hover_help::HoverHelp};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Open(PathBuf, bool),
    Unpin(PathBuf),
    Move(PathBuf, PathBuf),
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn use_pinned_folder(&mut self, action: Action) {
        let path = match &action {
            Action::Open(path, _) | Action::Unpin(path) | Action::Move(path, _) => path,
        };
        if self.modal_input_blocked() || !self.pinned_folders().contains(path) {
            return;
        }
        match action {
            Action::Unpin(path) => self.set_folder_pin(path, false),
            Action::Move(path, target) => self.move_folder_pin(path, target),
            Action::Open(path, background) => {
                if self.reference_active() {
                    self.open_folder_path(path);
                    return;
                }
                let tab = self.tabs.active_id();
                if !background
                    && self.path.as_deref().and_then(std::path::Path::parent) == Some(&path)
                    && self
                        .folder_snapshot
                        .as_ref()
                        .is_some_and(|s| !s.is_image_selection())
                {
                    return;
                }
                self.open_folder_path(path);
                if let Some((_, intent)) = &mut self.pending_folder {
                    *intent = if background && tab.is_some() {
                        FolderIntent::Background(tab, self.media_generation)
                    } else {
                        FolderIntent::OpenReplacing(tab, self.media_generation, false)
                    };
                }
            }
        }
    }
}

pub(crate) fn submenu(
    ui: &mut egui::Ui,
    requested: Option<egui::Id>,
    ancestor: Option<egui::Rect>,
    pins: &[PathBuf],
    selected: &mut Option<Action>,
) -> egui::Response {
    numeric::submenu(
        ui,
        Text::PinnedFolders,
        !pins.is_empty(),
        requested,
        ancestor,
        |ui, available| {
            let (action, back) = rows(ui, pins, available);
            *selected = action;
            (None, back)
        },
    )
    .0
}

pub(crate) fn rows(ui: &mut egui::Ui, paths: &[PathBuf], available: f32) -> (Option<Action>, bool) {
    crate::chrome::menu(ui);
    let keyboard = MenuKeyboard::begin(ui);
    let back = keyboard.left;
    if paths.is_empty() {
        ui.add_enabled(
            false,
            egui::Button::new(text(ui.ctx(), Text::NoPinnedFolders)),
        );
        keyboard.finish(ui, vec![]);
        return (None, back);
    }
    let height = sizing::height(ui);
    let button = ui.spacing().interact_size.y;
    let salt = egui::Id::new("pinned-folders");
    let width = paths
        .iter()
        .map(|path| sizing::text_width(ui, &crate::folder_navigation::folder_name(path)))
        .fold(0., f32::max)
        + 2. * ui.spacing().button_padding.x
        + button
        + 1.;
    ui.set_width(
        crate::logo_menu::drag::scroll_width(ui, salt, width.ceil()).min(available.max(1.)),
    );
    let mut items = Vec::new();
    let mut action = None;
    crate::logo_menu::drag::scroll(ui, salt, height, |ui| {
        let (dragged, cancel) = pin_drag(ui, paths);
        action = cancel;
        for path in paths {
            let (response, choice) = row(ui, path, dragged, None);
            items.push((response.id, response.enabled()));
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
            if choice.is_some() {
                action = choice;
            }
        }
    });
    // These rows paint one highlight spanning both the label and unpin button.
    keyboard.finish_rows(ui, items, false);
    if matches!(action, Some(Action::Open(..) | Action::Unpin(_))) {
        ui.close();
    }
    (action, back)
}

fn drag_id(ui: &egui::Ui, path: &std::path::Path) -> egui::Id {
    ui.id().with(("reorder-pin", path))
}

/// The live order is shared by all windows. Undo only this drag's move
/// so that an unrelated pin or removal is never rolled back with it.
pub(crate) fn pin_drag<'a>(
    ui: &egui::Ui,
    paths: &'a [PathBuf],
) -> (Option<&'a PathBuf>, Option<Action>) {
    let key = ui.id().with("pin-drag-start");
    // egui clears dragged_id before layout on Escape. The stopped ID
    // still identifies the owner, including when button-up follows in
    // this input batch. A release before Escape already committed the move.
    let cancel = ui.input(|i| {
        i.events.iter().find_map(|event| match event {
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } => Some(false),
            egui::Event::Key {
                key: egui::Key::Escape,
                pressed: true,
                modifiers,
                ..
            } if modifiers.is_none() => Some(true),
            _ => None,
        }) == Some(true)
    });
    let owner = if cancel {
        ui.ctx().drag_stopped_id()
    } else {
        ui.ctx()
            .dragged_id()
            .filter(|_| ui.input(|i| i.pointer.primary_down()))
    };
    let Some((index, source)) =
        owner.and_then(|id| paths.iter().enumerate().find(|(_, p)| drag_id(ui, p) == id))
    else {
        ui.data_mut(|data| data.remove::<usize>(key));
        return (None, None);
    };
    let start = ui.data_mut(|data| *data.get_temp_mut_or_insert_with(key, || index));
    if cancel {
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        ui.data_mut(|data| data.remove::<usize>(key));
        let target = &paths[start.min(paths.len() - 1)];
        return (
            None,
            (source != target).then(|| Action::Move(source.clone(), target.clone())),
        );
    }
    (Some(source), None)
}

pub(crate) fn row(
    ui: &mut egui::Ui,
    path: &PathBuf,
    dragged: Option<&PathBuf>,
    checked: Option<bool>,
) -> (egui::Response, Option<Action>) {
    let height = ui.spacing().interact_size.y;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    // The drag owner follows the path across slots. Clicks still belong to
    // the two child controls, including their keyboard and accessibility actions.
    ui.interact(rect, drag_id(ui, path), egui::Sense::drag());
    let split = (rect.right() - height).max(rect.left());
    let background = ui.painter().add(egui::Shape::Noop);
    let mut name = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(path)
            .max_rect(rect.with_max_x(split)),
    );
    let label = crate::folder_navigation::folder_name(path);
    let row = if let Some(mut checked) = checked {
        let mut text = egui::RichText::new(label);
        if let Some(source) = dragged {
            text = text.color(if source == path {
                crate::chrome::FOREGROUND
            } else {
                crate::chrome::MUTED
            });
        }
        crate::chrome::menu_checkbox_with_custom_help(&mut name, &mut checked, text)
    } else {
        name.add_sized(
            name.available_size(),
            egui::Button::new((label, egui::Atom::grow()))
                .gap(0.)
                .fill(egui::Color32::TRANSPARENT)
                .truncate(),
        )
    }
    .help_path(path);
    let pin = crate::browser_controls::folder_pin(ui, rect.with_min_x(split), path);
    let hovered = dragged.map_or_else(
        || {
            row.hovered()
                || pin.hovered()
                || row.has_focus()
                || pin.has_focus()
                || row.is_pointer_button_down_on()
                || pin.is_pointer_button_down_on()
        },
        |source| source == path,
    );
    if checked.is_none() && hovered {
        ui.painter().set(
            background,
            egui::Shape::rect_filled(rect, 3, crate::chrome::HOVER),
        );
    }
    let action = if let Some(source) = dragged {
        (source != path && ui.rect_contains_pointer(rect))
            .then(|| Action::Move(source.clone(), path.clone()))
    } else if crate::logo_menu::drag::clicked(&pin) {
        Some(Action::Unpin(path.clone()))
    } else if row.middle_clicked() || crate::logo_menu::drag::clicked(&row) {
        Some(Action::Open(path.clone(), row.middle_clicked()))
    } else {
        None
    };
    (row, action)
}

#[test]
fn dragging_a_pin_keeps_the_popup_and_one_full_width_highlight() {
    use egui::{Event, Modifiers, PointerButton, accesskit};
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(crate::chrome::style);
    // Compare the row color independently of the popup's opening fade.
    context.global_style_mut(|style| style.animation_time = 0.0);
    let mut pins = ["First", "Second", "Third"].map(|name| PathBuf::from("C:/pins").join(name));
    let mut frame = |events| {
        let mut action = None;
        let out = context.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(720., 500.),
                )),
                ..Default::default()
            },
            |ui| {
                let opener = ui.button("Pins");
                egui::Popup::menu(&opener).show(|ui| {
                    action = rows(ui, &pins, 340.).0;
                });
            },
        );
        if let Some(Action::Move(from, to)) = &action {
            assert!(towavue_runtime_windows::move_pinned_folder(
                &mut pins, from, to
            ));
        }
        (out, action)
    };
    let bounds = |out: &egui::FullOutput, name: &str| {
        let b = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name) && n.role() == accesskit::Role::Button)
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("bounds for {name}"));
        egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32),
            egui::pos2(b.x1 as f32, b.y1 as f32),
        )
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(vec![]);
    let open = bounds(&frame(vec![]).0, "Pins").center();
    frame(vec![Event::PointerMoved(open), button(open, true)]);
    frame(vec![button(open, false)]);
    frame(vec![]);
    let menu = frame(vec![]).0;
    let start = bounds(&menu, "First").center();
    let end = bounds(&menu, "Third").center();
    frame(vec![Event::PointerMoved(start)]);
    frame(vec![button(start, true)]);
    assert!(matches!(
        frame(vec![Event::PointerMoved(end)]).1,
        Some(Action::Move(..))
    ));
    let (held, action) = frame(vec![]);
    assert_eq!(action, None);
    assert!(bounds(&held, "First").contains(end));
    let pin = bounds(&held, "Unpin folder: First");
    let highlights = held
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(r)
                if r.fill == crate::chrome::HOVER
                    && r.rect.min.y >= bounds(&held, "Second").min.y - 1. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(highlights.len(), 1, "{highlights:?}");
    assert!(highlights[0].contains(pin.center()) && highlights[0].contains(end));
    assert_eq!(frame(vec![button(end, false)]).1, None);
    assert!(bounds(&frame(vec![]).0, "First").contains(end));
    frame(vec![button(end, true)]);
    assert!(matches!(
        frame(vec![Event::PointerMoved(start)]).1,
        Some(Action::Move(..))
    ));
    frame(vec![]);
    let (_, cancel) = frame(vec![Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(matches!(cancel, Some(Action::Move(..))));
    assert_eq!(frame(vec![Event::PointerMoved(start)]).1, None);
    assert_eq!(frame(vec![button(start, false)]).1, None);
    assert!(bounds(&frame(vec![]).0, "First").contains(end));
}
