use super::*;

pub(crate) struct Background {
    pub(crate) owner: thumbnail_menu::Owner,
    pins: Arc<Vec<PathBuf>>,
    folder: Option<FolderMenu>,
}

struct FolderMenu {
    labels: Labels,
    pinned: bool,
    order: towavue_core::ListingOrder,
    shortcut: String,
    reload: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Intent {
    owner: thumbnail_menu::Owner,
    folder: Option<PathBuf>,
    action: Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Folder(FolderAction),
    Reload,
    Order(towavue_core::ListingOrder),
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn background_menu(&self) -> Option<Background> {
        Some(Background {
            owner: thumbnail_menu::Owner {
                tab: self.tabs.active_id()?,
                instance: self.media_generation,
            },
            pins: self.pinned_folders(),
            folder: (!self.gallery_view_active() && !self.gallery_active()).then(|| {
                let context = self.command_context();
                FolderMenu {
                    labels: self.original_labels(),
                    pinned: self.current_folder_pinned(),
                    order: self.media_order,
                    shortcut: self.shortcuts.label(CommandId::ReloadFolderOrder, context),
                    reload: command_definitions()
                        .iter()
                        .any(|d| d.id == CommandId::ReloadFolderOrder && d.is_enabled(context)),
                }
            }),
        })
    }

    pub(crate) fn background_action(&mut self, intent: Intent) {
        if !self.thumbnail_view_open
            || self.gallery_view_active()
            || self.palette_open
            || self.modal_input_blocked()
            || self.tabs.active_id() != Some(intent.owner.tab)
            || self.media_generation != intent.owner.instance
            || self.paste_folder() != intent.folder.as_deref()
        {
            return;
        }
        match intent.action {
            Choice::Order(order) => self.handle_ui_action(UiAction::SetListingOrder(false, order)),
            Choice::Reload => self.dispatch_command(CommandId::ReloadFolderOrder, false),
            Choice::Folder(action) => {
                if let Some(folder) = intent.folder {
                    self.folder_action(folder, action);
                }
            }
        }
    }

    pub(crate) fn folder_action(&mut self, folder: PathBuf, action: FolderAction) {
        if !folder.is_absolute() {
            return;
        }
        match action {
            FolderAction::Paste(seq) => self.paste_files_into(&folder, seq),
            FolderAction::Pin(pin) => {
                if self.pinned_folders().contains(&folder) != pin {
                    self.set_folder_pin(folder, pin);
                }
            }
            FolderAction::Path => {
                if let Some(context) = &self.ui_context {
                    context.copy_text(format!("\"{}\"", folder.display()));
                }
            }
            FolderAction::Explore => self.start_shell(Action::Explore(folder)),
            FolderAction::Properties => self.start_shell(Action::Properties(folder)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FolderAction {
    Paste(u32),
    Pin(bool),
    Path,
    Explore,
    Properties,
}

pub(crate) fn paste_row(
    ui: &mut egui::Ui,
    labels: &Labels,
    folder: Option<&Path>,
    items: &mut Vec<(egui::Id, bool)>,
) -> Option<FolderAction> {
    let language = localization::language(ui.ctx());
    let label = Text::CommandPasteFiles.in_language(language);
    let title = labels
        .count
        .map_or_else(|| label.to_owned(), |n| format!("{label} ({n})"));
    let paste = ui.add_enabled(
        folder.is_some() && labels.sequence.is_some() && labels.reason.is_none(),
        egui::Button::new(title),
    );
    items.push((paste.id, paste.enabled()));
    let clicked = paste.clicked();
    let hint = labels.paste_hint(folder);
    paste.on_disabled_hover_text(&hint).on_hover_text(hint);
    labels.sequence.filter(|_| clicked).map(FolderAction::Paste)
}

pub(crate) fn folder_rows(
    ui: &mut egui::Ui,
    folder: Option<&Path>,
    pinned: bool,
    items: &mut Vec<(egui::Id, bool)>,
    mut after_pin: impl FnMut(&mut egui::Ui, &mut Vec<(egui::Id, bool)>),
) -> Option<FolderAction> {
    let language = localization::language(ui.ctx());
    let mut chosen = None;
    let pin = if pinned {
        Text::UnpinFolder
    } else {
        Text::CommandToggleFolderPin
    };
    for (label, choice) in [
        (pin, FolderAction::Pin(!pinned)),
        (Text::CopyFolderLocation, FolderAction::Path),
        (Text::CommandRevealFile, FolderAction::Explore),
        (Text::Properties, FolderAction::Properties),
    ] {
        if choice == FolderAction::Properties {
            chrome::separator(ui);
        }
        let row = ui.add_enabled(
            folder.is_some(),
            egui::Button::new(label.in_language(language)),
        );
        items.push((row.id, row.enabled()));
        if row.clicked() {
            chosen = Some(choice);
        }
        if let Some(folder) = folder {
            row.on_hover_text(folder.display().to_string());
        }
        if matches!(choice, FolderAction::Pin(_)) {
            after_pin(ui, items);
        }
    }
    chosen
}

impl Background {
    pub(crate) fn labels(&self) -> Option<&Labels> {
        self.folder.as_ref().map(|details| &details.labels)
    }

    pub(crate) fn show(
        &self,
        ui: &egui::Ui,
        response: &egui::Response,
        exclusions: &[egui::Rect],
        actions: &mut Vec<UiAction>,
    ) {
        let requested = ui.input(|input| {
            input.pointer.secondary_clicked()
                && input.pointer.interact_pos().is_some_and(|point| {
                    response.interact_rect.contains(point)
                        && !exclusions.iter().any(|rect| rect.contains(point))
                })
        });
        if !requested
            && !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(response))
        {
            return;
        }
        let language = localization::language(ui.ctx());
        let pin_action =
            |action| UiAction::PinnedFolder(Some(self.owner.tab), self.owner.instance, action);
        let Some(details) = &self.folder else {
            // Gallery has no paste target or folder ordering commands.
            if let Some((action, _)) =
                tab_menu::popup_with_pointer(ui, response, response, requested, |ui| {
                    let width = ui.ctx().content_rect().width()
                        - egui::Frame::menu(ui.style()).total_margin().sum().x;
                    menu::pins::rows(ui, &self.pins, width).0
                })
            {
                actions.push(pin_action(action));
            }
            return;
        };
        let folder = details.labels.folder.as_deref();
        let mut pin = None;
        let selected = tab_menu::popup_with_pointer(ui, response, response, requested, |ui| {
            chrome::menu(ui);
            ui.set_min_width(190.);
            let keyboard = menu::MenuKeyboard::begin(ui);
            let mut items = Vec::new();
            let mut chosen = paste_row(ui, &details.labels, folder, &mut items).map(Choice::Folder);
            chrome::separator(ui);
            let mut choices = menu::Choices {
                media_order: details.order,
                ..Default::default()
            };
            let requested = keyboard
                .right
                .then(|| ui.memory(|memory| memory.focused()))
                .flatten();
            let order = menu::order::submenu(ui, false, requested, None, &mut choices);
            items.push((order.id, order.enabled()));
            if let Some((_, order)) = choices.order_change {
                chosen = Some(Choice::Order(order));
            }
            let reload = menu::shortcut_button(
                ui,
                &mut items,
                details.reload,
                egui::Button::new(Text::CommandReloadFolderOrder.in_language(language)),
                details.shortcut.clone(),
            );
            if reload.clicked() {
                chosen = Some(Choice::Reload);
            }
            chrome::separator(ui);
            if let Some(action) =
                folder_rows(ui, folder, details.pinned, &mut items, |ui, items| {
                    let row = menu::pins::submenu(ui, requested, None, &self.pins, &mut pin);
                    items.push((row.id, row.enabled()));
                })
            {
                chosen = Some(Choice::Folder(action));
            }
            keyboard.finish(ui, items);
            if chosen.is_some()
                || matches!(
                    pin,
                    Some(menu::pins::Action::Open(..) | menu::pins::Action::Unpin(_))
                )
            {
                ui.close();
            }
            chosen
        });
        if let Some(action) = pin {
            actions.push(pin_action(action));
        } else if let Some((action, _)) = selected {
            actions.push(UiAction::ThumbnailViewBackground(Intent {
                owner: self.owner,
                folder: folder.map(Path::to_owned),
                action,
            }));
        }
    }
}
