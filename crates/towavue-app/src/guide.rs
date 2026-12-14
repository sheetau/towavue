use super::*;
use crate::localization::{Language, Text};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Guide {
    dismiss: Arc<AtomicBool>,
    marker: Option<PathBuf>,
}

impl Guide {
    pub(super) fn dismiss(&mut self) {
        // An external file launch interrupted the tour. Offer it next time.
        self.marker = None;
        self.dismiss.store(true, Ordering::Release);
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
        "welcome-dev-v1.seen"
    } else {
        "welcome-v1.seen"
    })
}

fn pages(language: Language, bindings: &ShortcutBindings) -> [(String, String); 4] {
    use CommandId::*;
    let t = |text: Text| text.in_language(language);
    let key = |id: CommandId| {
        bindings
            .get(id)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                let menu = match id {
                    OpenFile | GoToFile | OpenGallery => Text::MenuFile,
                    _ => Text::MenuView,
                };
                format!(
                    "{} > {}",
                    t(menu),
                    t(towavue_core::localization::command_text(id))
                )
            })
    };
    let line = |id, label| {
        let shortcut = key(id);
        if bindings.get(id).is_none() && label == towavue_core::localization::command_text(id) {
            shortcut
        } else {
            format!("{shortcut}    {}", t(label))
        }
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
        images.push_str("    A / D");
    }
    let video = if has(TogglePause, "Space") {
        Text::GuideVideo
    } else {
        Text::GuideVideoMouse
    };
    let rows = [
        (
            Text::GuideFind,
            vec![
                key(ToggleCommandPalette),
                t(Text::GuideFindText).into(),
                t(Text::GuideCustomize).into(),
            ],
        ),
        (
            Text::GuideOpen,
            vec![
                line(OpenFile, Text::CommandOpenFile),
                line(GoToFile, Text::GuideRecent),
                t(Text::GuideFilters).into(),
            ],
        ),
        (
            Text::GuideNavigate,
            vec![
                format!(
                    "{}    {}",
                    pair(PreviousMedia, NextMedia),
                    t(Text::GuideAll)
                ),
                format!(
                    "{}    {}",
                    pair(PreviousSameKind, NextSameKind),
                    t(Text::GuideKind)
                ),
                format!("{images}    {}", t(Text::GuideImages)),
                t(Text::GuideDrag).into(),
            ],
        ),
        (
            Text::GuideTools,
            vec![
                line(OpenGallery, Text::GuideGallery),
                line(ToggleFilmstrip, Text::GuideFilmstrip),
                line(ToggleReadingMode, Text::GuideReading),
                line(ToggleTimeline, Text::GuideTimeline),
                t(video).into(),
            ],
        ),
    ];
    let mut page = 0;
    rows.map(|(title, lines)| {
        page += 1;
        (format!("{page} / 4    {}", t(title)), lines.join("\n\n"))
    })
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn open_guide(&mut self, marker: Option<PathBuf>) {
        if self.modal_input_blocked() {
            return;
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        let dismiss = Arc::new(AtomicBool::new(false));
        let notify = Arc::clone(&self.notify);
        match towavue_runtime_windows::show_welcome(
            self.language(),
            window,
            pages(self.language(), &self.shortcuts),
            Arc::clone(&dismiss),
            move |result| notify(AppEvent::GuideClosed(result)),
        ) {
            Ok(()) => {
                // Share About's owner, save-continuation and modal input guards.
                self.about_open = true;
                self.guide = Some(Guide { dismiss, marker });
                self.request_redraw();
            }
            Err(error) => self.set_status(error.message(self.language())),
        }
    }

    pub(super) fn close_guide(&mut self, result: Result<(), DialogError>) {
        let Some(guide) = self.guide.take() else {
            return;
        };
        if let Err(error) = result {
            self.set_status(error.message(self.language()));
        } else if let Some(path) = guide.marker
            && let Some(parent) = path.parent()
            && let Err(error) =
                std::fs::create_dir_all(parent).and_then(|_| std::fs::File::create_new(&path))
            && error.kind() != std::io::ErrorKind::AlreadyExists
        {
            towavue_runtime_windows::diagnostic!("Could not record guide completion: {error}");
        }
        self.handle_about(towavue_runtime_windows::AboutEvent::Closed(Ok(
            towavue_runtime_windows::AboutResponse::Close,
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_follows_language_and_current_shortcuts() {
        let mut bindings = shortcuts::defaults();
        for language in [
            Language::English,
            Language::Japanese,
            Language::Russian,
            Language::Spanish,
        ] {
            let guide = pages(language, &bindings);
            assert!(guide[0].1.contains("Ctrl+Shift+P"));
            for token in ["Ctrl+O", "Ctrl+P", "folder:", "@"] {
                assert!(guide[1].1.contains(token));
            }
            for token in ["Shift+Tab", "Ctrl+Left", "Ctrl+Right", "A / D"] {
                assert!(guide[2].1.contains(token), "{token}: {}", guide[2].1);
            }
            assert!(guide[3].1.contains("Ctrl+E"));
            let speed = if language == Language::Japanese {
                "2倍速"
            } else {
                "2×"
            };
            assert!(guide[3].1.contains(speed));
            for (index, (heading, _)) in guide.iter().enumerate() {
                assert!(heading.starts_with(&format!("{} / 4", index + 1)));
            }
        }
        bindings.set(CommandId::ToggleCommandPalette, "F8".parse().expect("key"));
        bindings.remove(CommandId::TogglePause);
        let guide = pages(Language::Japanese, &bindings);
        assert!(guide[0].1.starts_with("F8"));
        assert!(!guide[3].1.contains("Space"));
        bindings.remove(CommandId::OpenFile);
        bindings.remove(CommandId::ToggleFilmstrip);
        let guide = pages(Language::English, &bindings);
        assert_eq!(guide[1].1.lines().next(), Some("File > Open file"));
        assert!(guide[3].1.contains("View > "));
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
