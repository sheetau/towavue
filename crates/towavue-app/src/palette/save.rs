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
        let typed = Path::new(self.query.trim());
        let folder = self
            .selected_path
            .as_deref()
            .filter(|path| path.is_absolute())
            .unwrap_or(typed);
        let (folder, stem, extension) = form.target(folder).ok()?;
        let name = format!("{stem}.{extension}");
        let location = folder.is_absolute().then(|| folder.join(&name));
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
        self.open_destination(Path::new(""));
        self.save = Some(SaveForm {
            name: source
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            extension: source
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            extensions: Vec::new(),
        });
        self.picker = PickerMode::Rename;
    }

    pub(crate) fn open_save(&mut self, name: &str, folder: &Path, formats: SavePickerFormats) {
        self.open_destination(folder);
        let mut leaf = PathBuf::from(name);
        leaf.set_extension(&formats.initial);
        self.save = Some(SaveForm {
            name: leaf
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            extension: formats.initial,
            extensions: formats.extensions,
        });
    }
}

impl SaveForm {
    fn input(&self) -> &Path {
        // Explorer's Copy as path wraps even a single path in quotes.
        let name = self
            .name
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&self.name);
        Path::new(name)
    }

    pub(super) fn absolute_folder(&self) -> Option<&Path> {
        self.input().parent().filter(|p| p.is_absolute())
    }

    fn supported(&self, extension: &str) -> bool {
        self.extensions
            .iter()
            .any(|ext| extension.eq_ignore_ascii_case(ext))
    }

    // Resolve the text again on acceptance. Only the existing worker checks
    // the filesystem, captures overwrite identity and validates the final leaf.
    pub(crate) fn target<'a>(
        &'a self,
        folder: &'a Path,
    ) -> Result<(&'a Path, &'a str, &'a str), Text> {
        if self.extensions.is_empty() {
            // Rename always retains the source folder and extension.
            return Ok((folder, &self.name, &self.extension));
        }
        let path = self.input();
        let raw = path.to_str().ok_or(Text::FileInvalidName)?;
        let leaf = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Text::FileInvalidName)?;
        if !raw.ends_with(leaf) || raw.contains(['"', '\0']) || leaf.ends_with([' ', '.']) {
            return Err(Text::FileInvalidName);
        }
        let folder = if let Some(parent) = self.absolute_folder() {
            parent
        } else if raw == leaf {
            folder
        } else {
            return Err(Text::FileInvalidName);
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or(Text::FileInvalidName)?;
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.extension);
        if !self.supported(extension) {
            return Err(Text::NativeChooseSupportedType);
        }
        Ok((folder, stem, extension))
    }

    fn set_extension(&mut self, extension: &str) {
        self.extension = extension.into();
        let path = self.input();
        if path.file_name().is_some() && !self.name.trim_end_matches('"').ends_with(['/', '\\']) {
            self.name = path
                .with_extension(extension)
                .to_string_lossy()
                .into_owned();
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, opened: bool) {
        let language = localization::language(ui.ctx());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = chrome::ITEM_GAP;
            let width = ui.spacing().combo_width.min(ui.available_width() * 0.4);
            let label = Text::SavePickerName.in_language(language);
            ui.add_space(f32::from(chrome::ITEM_PADDING));
            let caption = egui::RichText::new(format!("{label}:")).color(chrome::FOREGROUND);
            ui.allocate_ui(
                egui::vec2(
                    (ui.available_width() - width).max(0.0) * 0.5,
                    chrome::INPUT_HEIGHT,
                ),
                |ui| ui.add(egui::Label::new(caption).truncate()),
            );

            ui.spacing_mut().text_edit_width =
                (ui.available_width() - width - chrome::ITEM_GAP).max(1.0);
            let name = crate::resize::unframed_text_input_with_id(
                ui,
                ui.make_persistent_id(label),
                label,
                &mut self.name,
            );
            if name.changed()
                && let Some(ext) = self.input().extension().and_then(|s| s.to_str())
                && self.supported(ext)
            {
                self.extension = ext.to_owned();
            }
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
            let mut chosen = None;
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
                                    chosen = Some(extension);
                                    ui.close();
                                }
                            }
                            rows.finish(ui);
                        },
                    )
                })
                .inner;
            if let Some(extension) = chosen {
                self.set_extension(extension);
                name.request_focus();
            }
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
