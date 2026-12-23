//! Original files are independent of image copy/paste and editor history.
use crate::*;
use localization::Text;
use towavue_runtime_windows::file_clipboard::{self, Action, Outcome};

mod background;
#[cfg(test)]
mod tests;

pub(super) enum Phase {
    Preview(u32),
    Validate {
        sequence: u32,
        protected: Vec<PathBuf>,
    },
    Publish,
    Other,
}

pub(super) use background::{Background, FolderAction, Intent, folder_rows, paste_row};

#[derive(Default)]
pub(super) struct State {
    sequence: Option<u32>,
    inspecting: Option<u32>,
    preview: Option<Outcome>,
    pending: Option<Request>,
    prompting: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Request {
    tab: TabId,
    generation: u64,
    origin: PathBuf,
    folder: PathBuf,
    sequence: u32,
}

impl State {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn loading(&self) -> bool {
        self.busy() && !self.prompting
    }
    pub fn set_prompting(&mut self, waiting: bool) {
        self.prompting = self.busy() && waiting;
    }
    fn available(&self) -> bool {
        self.sequence.is_some() && matches!(self.preview, None | Some(Outcome::Count(_)))
    }
}

#[derive(Default, Clone)]
pub(crate) struct Labels {
    file: Option<PathBuf>,
    folder: Option<PathBuf>,
    count: Option<usize>,
    sequence: Option<u32>,
    reason: Option<String>,
}

impl Labels {
    pub fn title(&self, id: CommandId, base: &str) -> String {
        let target = match id {
            CommandId::CopyFile | CommandId::FileProperties => self.file.as_deref(),
            CommandId::PasteFiles => self.folder.as_deref(),
            _ => None,
        };
        let Some(path) = target else {
            return base.to_owned();
        };
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let count = if id == CommandId::PasteFiles {
            self.count.map(|n| format!(" ({n})")).unwrap_or_default()
        } else {
            String::new()
        };
        format!("{base}{count} · {name}")
    }
    pub fn hint(&self, id: CommandId, language: localization::Language) -> Option<String> {
        match id {
            CommandId::CopyFile => Some(format!(
                "{}\n{}",
                self.file.as_ref()?.display(),
                Text::OriginalFileHint.in_language(language)
            )),
            CommandId::FileProperties => Some(self.file.as_ref()?.display().to_string()),
            CommandId::PasteFiles => Some(self.paste_hint(self.folder.as_deref())),
            _ => None,
        }
    }
    fn paste_hint(&self, folder: Option<&Path>) -> String {
        let mut hint = folder
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        if let Some(reason) = &self.reason {
            if !hint.is_empty() {
                hint.push('\n');
            }
            hint.push_str(reason);
        }
        hint
    }
}

fn error(reason: &Outcome, language: localization::Language) -> String {
    match reason {
        Outcome::Cut => Text::PasteCut,
        Outcome::Changed => Text::PasteChanged,
        Outcome::Unsupported(0) => Text::NoPasteFiles,
        Outcome::Unsupported(n) => {
            return format!("{} ({n})", Text::PasteUnsupported.in_language(language));
        }
        _ => Text::ShellFileFailed,
    }
    .in_language(language)
    .into()
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    fn original_path(&self) -> Option<&Path> {
        let tab = self.tabs.active()?;
        if self.current_document_untitled() || self.displayed_tab != Some(tab.id) {
            return None;
        }
        let path = if self.thumbnail_view_open {
            self.thumbnail_view.selected_path()?
        } else {
            tab.target.current_path()?
        };
        (path.is_absolute()
            && !(self.current_source_deleted() && self.path.as_deref() == Some(path)))
        .then_some(path)
    }

    fn paste_folder(&self) -> Option<&Path> {
        if self.gallery_view_active() {
            return None;
        }
        if self.reference_active() && self.thumbnail_view_open && self.pending_folder.is_none() {
            return self.reference_folder().filter(|path| path.is_absolute());
        }
        let tab = self.tabs.active()?;
        if self.displayed_tab != Some(tab.id) || self.current_document_untitled() {
            return None;
        }
        if !matches!(
            self.pending_folder,
            None | Some((_, FolderIntent::Refresh(_)))
        ) {
            return None;
        }
        let snapshot = self.folder_snapshot.as_ref()?;
        let folder = tab.target.current_path()?.parent()?;
        if !folder.is_absolute()
            || self.path.as_deref().and_then(Path::parent) != Some(folder)
            || if snapshot.is_image_selection() {
                snapshot
                    .items
                    .iter()
                    .any(|item| item.path.parent() != Some(folder))
            } else {
                snapshot.folder_path != folder
            }
        {
            return None;
        }
        Some(folder)
    }

    pub(super) fn original_labels(&self) -> Labels {
        let language = self.language();
        let folder = self.paste_folder().map(Path::to_owned);
        let state = &self.original_files;
        let reason = if folder.is_none() {
            Some(Text::NoPasteFolder.in_language(language).into())
        } else if state.sequence.is_none() {
            Some(Text::NoPasteFiles.in_language(language).into())
        } else if !state.available() {
            state.preview.as_ref().map(|e| error(e, language))
        } else {
            None
        };
        Labels {
            file: self.original_path().map(Path::to_owned),
            folder,
            sequence: state.sequence,
            count: match state.preview {
                Some(Outcome::Count(n)) => Some(n),
                _ => None,
            },
            reason,
        }
    }

    pub(super) fn can_paste_files(&self) -> bool {
        self.paste_folder().is_some() && self.original_files.available()
    }
    pub(super) fn has_file_target(&self) -> bool {
        self.original_path().is_some()
    }

    pub(super) fn observe_file_clipboard(&mut self, context: &egui::Context) {
        // A private desktop alone still shares the interactive clipboard.
        if cfg!(test) || self.window.is_none() || self.original_files.busy() {
            return;
        }
        let sequence = file_clipboard::sequence();
        if self.original_files.sequence != sequence {
            self.original_files.sequence = sequence;
            self.original_files.preview = None;
        }
        if !self.palette_open && !egui::Popup::is_any_open(context) {
            return;
        }
        context.request_repaint_after(Duration::from_millis(500));
        if let Some(seq) = sequence
            && self.paste_folder().is_some()
            && self.original_files.preview.is_none()
            && self.original_files.inspecting.is_none()
        {
            self.original_files.inspecting = Some(seq);
            self.start_shell(Action::Inspect(seq));
        }
    }

    fn paste_request(&self, folder: &Path, sequence: u32) -> Option<Request> {
        let origin = self.paste_folder()?;
        if self.modal_input_blocked()
            || self.original_files.busy()
            || !self.original_files.available()
            || self.original_files.sequence != Some(sequence)
            || (folder != origin
                && !(self.thumbnail_view_open
                    && origin.starts_with(folder)
                    && folder.is_absolute()))
        {
            return None;
        }
        Some(Request {
            tab: self.tabs.active_id()?,
            generation: self.media_generation,
            origin: origin.to_owned(),
            folder: folder.to_owned(),
            sequence,
        })
    }

    fn paste_files_into(&mut self, folder: &Path, sequence: u32) {
        if let Some(request) = self.paste_request(folder, sequence) {
            self.original_files.pending = Some(request);
            self.start_shell(Action::Inspect(sequence));
        }
    }

    pub(super) fn original_command(&mut self, command: CommandId) {
        if self.modal_input_blocked() {
            return;
        }
        if command == CommandId::PasteFiles {
            if let (Some(folder), Some(sequence)) = (
                self.paste_folder().map(Path::to_owned),
                self.original_files.sequence,
            ) {
                self.paste_files_into(&folder, sequence);
            }
        } else if let Some(path) = self.original_path().map(Path::to_owned) {
            if self.thumbnail_view_open
                && !self
                    .navigation_snapshot()
                    .is_some_and(|snapshot| snapshot.items.iter().any(|item| item.path == path))
            {
                return;
            }
            self.start_shell(if command == CommandId::CopyFile {
                Action::Copy(path)
            } else {
                Action::Properties(path)
            });
        }
    }

    pub(super) fn start_shell(&mut self, action: Action) {
        let phase = match action {
            Action::Inspect(seq) if self.original_files.busy() => Phase::Validate {
                sequence: seq,
                protected: Vec::new(),
            },
            Action::Inspect(seq) => Phase::Preview(seq),
            Action::Paste { .. } => Phase::Publish,
            _ => Phase::Other,
        };
        let Some(owner) = self.window.clone() else {
            self.shell_finished(phase, Outcome::Failed);
            return;
        };
        let notify = Arc::clone(&self.notify);
        let failure = match &phase {
            Phase::Preview(seq) => Phase::Preview(*seq),
            Phase::Other => Phase::Other,
            _ => Phase::Publish,
        };
        let prompts = Arc::clone(&self.notify);
        if file_clipboard::start(
            owner,
            self.language(),
            action,
            move |visible| prompts(AppEvent::FilePastePrompt(visible)),
            move |outcome| notify(AppEvent::ShellFiles(phase, outcome)),
        )
        .is_err()
        {
            self.shell_finished(failure, Outcome::Failed);
        }
        self.request_redraw();
    }

    pub(super) fn shell_finished(&mut self, phase: Phase, outcome: Outcome) {
        self.request_redraw();
        if let Phase::Preview(seq) = phase {
            self.original_files.inspecting = None;
            if self.original_files.sequence == Some(seq) {
                self.original_files.preview = Some(outcome);
            }
            return;
        }
        let language = self.language();
        if matches!(phase, Phase::Other) {
            if !matches!(outcome, Outcome::Done) {
                self.set_status(error(&outcome, language));
            }
            return;
        }
        self.original_files.set_prompting(false);
        let Some(req) = self.original_files.pending.take() else {
            return;
        };
        if self.tabs.active_id() != Some(req.tab)
            || self.media_generation != req.generation
            || self.paste_folder() != Some(&req.origin)
        {
            return;
        }
        match (phase, outcome) {
            (
                Phase::Validate {
                    sequence,
                    mut protected,
                },
                Outcome::Count(_),
            ) if sequence == req.sequence && !self.modal_input_blocked() => {
                protected.extend(
                    self.tabs
                        .tabs()
                        .iter()
                        .filter_map(|tab| tab.target.current_path().map(Path::to_owned)),
                );
                let action = Action::Paste {
                    sequence: req.sequence,
                    folder: req.folder.clone(),
                    protected,
                };
                self.original_files.pending = Some(req);
                self.start_shell(action);
            }
            (Phase::Publish, Outcome::Pasted(report)) => {
                let count = report.copied.len();
                // A breadcrumb paste does not change the view or use its filters.
                let current = req.folder == req.origin;
                let browser = &self.thumbnail_header;
                let query = towavue_core::FileQuery::new(&browser.query, None);
                let hidden = if current {
                    report
                        .copied
                        .iter()
                        .filter(|file| {
                            self.folder_snapshot
                                .as_ref()
                                .is_some_and(FolderSnapshot::is_image_selection)
                                || self.thumbnail_view_open
                                    && (!query.matches_path(file, false)
                                        || browser.filter.is_some_and(|kind| {
                                            Some(kind) != MediaKind::from_path(file)
                                        }))
                        })
                        .count()
                } else {
                    0
                };
                if current && count > 0 {
                    self.thumbnail_view.preserve_after_file_operation(
                        self.ui_context.as_ref(),
                        &req.folder,
                        None,
                    );
                    if self.reference_active() && self.thumbnail_view_open {
                        self.refresh_reference_folder();
                    } else {
                        self.refresh_folder_snapshot_from_disk();
                    }
                }
                if !current || count != 1 || report.skipped + report.failed + hidden > 0 {
                    let mut summary =
                        format!("{} {count}", Text::PastedFiles.in_language(language));
                    for (label, n) in [
                        (Text::PasteSkipped, report.skipped - report.protected),
                        (Text::PasteProtected, report.protected),
                        (Text::PasteFailed, report.failed),
                        (Text::PasteHidden, hidden),
                    ] {
                        if n > 0 {
                            summary.push_str(&format!(" · {} {n}", label.in_language(language)));
                        }
                    }
                    if !current {
                        summary.push_str(&format!(" · {}", req.folder.display()));
                    }
                    self.set_status(summary);
                }
            }
            (_, reason) => self.set_status(error(&reason, language)),
        }
    }
}
