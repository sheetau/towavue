use crate::*;

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn is_icon_document(&self) -> bool {
        self.media_kind == Some(MediaKind::Image)
            && self.image.as_ref().map_or_else(
                || {
                    self.path
                        .as_deref()
                        .and_then(Path::extension)
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("ico"))
                },
                |image| image.decoded.is_icon(),
            )
    }

    pub(super) fn draw_icon_entries(&self, ui: &mut egui::Ui, actions: &mut Vec<UiAction>) {
        let Some(image) = self
            .image
            .as_ref()
            .filter(|i| i.decoded.is_icon() && i.decoded.frames.len() > 1)
        else {
            return;
        };
        if self.image_handoff.is_some()
            || self.image_error.is_some()
            || self.reading_focus_path() != self.path.as_ref()
        {
            return;
        }
        let owner = (self.displayed_tab, self.image_generation);
        let frames = &image.decoded.frames;
        let label = |index: usize| {
            let frame = &frames[index];
            let (w, h) = (frame.width, frame.height);
            if frames
                .iter()
                .enumerate()
                .any(|(i, f)| i != index && (f.width, f.height) == (w, h))
            {
                format!("{w}×{h} #{}", index + 1)
            } else {
                format!("{w}×{h}")
            }
        };
        video_tracks::entry_selector(
            ui,
            ("icon-entry", owner),
            label(image.frame_index),
            Some(image.frame_index),
            || (0..frames.len()).map(|i| (i, label(i))).collect(),
            |index| actions.push(UiAction::IconEntry(owner.0, owner.1, index)),
        );
    }

    pub(super) fn select_icon_entry(&mut self, index: usize) {
        if self.image_handoff.is_some()
            || self.image_error.is_some()
            || self.reading_focus_path() != self.path.as_ref()
        {
            return;
        }
        let Some(image) = self
            .image
            .as_mut()
            .filter(|i| i.decoded.is_icon() && i.frame_index != index)
        else {
            return;
        };
        let Some(frame) = image.decoded.frames.get(index) else {
            return;
        };
        image.texture.set(color_image(frame), image.sampling.get());
        image.frame_index = index;
        self.cancel_view_drag();
        self.image_view.selection = None;
        self.image_view.pan = (0.0, 0.0);
        self.request_redraw();
    }
}
