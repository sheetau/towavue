//! Pinned folder menus share one snapshot and the same open/unpin actions.
use super::*;
use crate::{AppEvent, Application, FolderIntent, hover_help::HoverHelp};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Open(PathBuf, bool),
    Unpin(PathBuf),
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn use_pinned_folder(&mut self, action: Action) {
        let path = match &action {
            Action::Open(path, _) | Action::Unpin(path) => path,
        };
        if self.modal_input_blocked() || !self.pinned_folders().contains(path) {
            return;
        }
        match action {
            Action::Unpin(path) => self.set_folder_pin(path, false),
            Action::Open(path, background) => {
                if self.reference_active() {
                    if !self.filmstrip_open {
                        self.open_reference_strip();
                    }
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

pub(super) fn submenu(
    ui: &mut egui::Ui,
    requested: Option<egui::Id>,
    ancestor: Option<egui::Rect>,
    data: &mut MenuData<'_>,
) -> egui::Response {
    numeric::submenu(
        ui,
        Text::PinnedFolders,
        !data.pins.is_empty(),
        requested,
        ancestor,
        |ui, available| {
            let (action, back) = rows(ui, &data.pins, available);
            data.pin_action = action;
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
        for path in paths {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), button),
                egui::Sense::hover(),
            );
            let split = (rect.right() - button).max(rect.left());
            let background = ui.painter().add(egui::Shape::Noop);
            let mut name = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(path)
                    .max_rect(rect.with_max_x(split)),
            );
            let row = name
                .add_sized(
                    name.available_size(),
                    egui::Button::new((
                        crate::folder_navigation::folder_name(path),
                        egui::Atom::grow(),
                    ))
                    .gap(0.)
                    .fill(egui::Color32::TRANSPARENT)
                    .truncate(),
                )
                .help_path(path);
            let pin = crate::browser_controls::folder_pin(ui, rect.with_min_x(split), path);
            // Paint one menu highlight but keep independent open and unpin hit targets.
            let visuals = ui.style().interact(
                if pin.hovered() || pin.has_focus() || pin.is_pointer_button_down_on() {
                    &pin
                } else {
                    &row
                },
            );
            ui.painter().set(
                background,
                egui::Shape::rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill),
            );
            items.push((row.id, row.enabled()));
            if row.gained_focus() {
                row.scroll_to_me(None);
            }
            if crate::logo_menu::drag::clicked(&pin) {
                action = Some(Action::Unpin(path.clone()));
            } else if row.middle_clicked() || crate::logo_menu::drag::clicked(&row) {
                action = Some(Action::Open(path.clone(), row.middle_clicked()));
            }
        }
    });
    keyboard.finish(ui, items);
    if action.is_some() {
        ui.close();
    }
    (action, back)
}
