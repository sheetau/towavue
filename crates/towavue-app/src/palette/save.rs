use super::*;
use crate::chrome;
use towavue_runtime_windows::SavePickerFormats;

pub(crate) struct SaveForm {
    pub name: String,
    pub extension: String,
    extensions: Vec<&'static str>,
}

impl CommandPalette {
    pub(crate) fn native_save_hint(&self) -> Option<(String, Option<PathBuf>)> {
        let form = self.save.as_ref()?;
        let name = format!("{}.{}", form.name, form.extension);
        // A dialog filename is one leaf, even while the user is correcting input.
        if form.name.trim().is_empty() || name.contains(['/', '\\', ':']) {
            return None;
        }
        let typed = Path::new(self.query.trim());
        let folder = self
            .selected_path
            .as_deref()
            .filter(|path| path.is_absolute())
            .or_else(|| typed.is_absolute().then_some(typed));
        let location = folder.map(|path| path.join(&name));
        Some((name, location))
    }

    pub(crate) fn open_subtitles(&mut self) {
        self.open_everything(false);
        self.picker = PickerMode::Subtitle;
    }

    pub(crate) fn open_destination(&mut self, folder: &Path) {
        self.open_everything(false);
        self.picker = PickerMode::Destination;
        self.source_folder = folder.to_owned();
        self.query = folder.to_string_lossy().into_owned();
    }

    pub(crate) fn open_rename(&mut self, source: &Path) {
        let name = source.file_name().unwrap_or_default().to_string_lossy();
        self.open_save(
            &name,
            Path::new(""),
            SavePickerFormats {
                extensions: Vec::new(),
                initial: source
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            },
        );
        self.picker = PickerMode::Rename;
    }

    pub(crate) fn open_save(&mut self, name: &str, folder: &Path, formats: SavePickerFormats) {
        self.open_destination(folder);
        self.save = Some(SaveForm {
            name: Path::new(name)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            extension: formats.initial,
            extensions: formats.extensions,
        });
    }
}

impl SaveForm {
    pub(super) fn show(&mut self, ui: &mut egui::Ui, opened: bool) {
        let language = localization::language(ui.ctx());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = chrome::ITEM_GAP;
            let width = ui.spacing().combo_width.min(ui.available_width() * 0.4);
            ui.spacing_mut().text_edit_width =
                (ui.available_width() - width - chrome::ITEM_GAP).max(1.0);
            let name = crate::resize::text_input(
                ui,
                Text::SavePickerName.in_language(language),
                &mut self.name,
                "",
            );
            if opened {
                name.request_focus();
                if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), name.id) {
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(self.name.chars().count()),
                        )));
                    state.store(ui.ctx(), name.id);
                }
            }
            let enabled = self.extensions.len() > 1;
            ui.visuals_mut().disabled_alpha = ui.ctx().global_style().visuals.disabled_alpha;
            let response = ui
                .add_enabled_ui(enabled, |ui| {
                    chrome::combo_box(
                        ui,
                        chrome::ComboBox::from_id_salt("save-picker-extension")
                            .truncate()
                            .width(width)
                            .selected_text(format!(".{}", self.extension)),
                        |ui| {
                            let mut rows = chrome::Dropdown::new(ui);
                            for &extension in &self.extensions {
                                let selected = self.extension.eq_ignore_ascii_case(extension);
                                if rows
                                    .row(ui, true, selected, &format!(".{extension}"))
                                    .clicked()
                                {
                                    self.extension = extension.into();
                                    ui.close();
                                }
                            }
                            rows.finish(ui);
                        },
                    )
                })
                .inner;
            response.response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::ComboBox,
                    enabled && ui.is_enabled(),
                    Text::SavePickerExtension.in_language(language),
                )
            });
        });
    }
}
