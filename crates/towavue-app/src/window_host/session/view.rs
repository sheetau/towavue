use super::*;

#[derive(Clone)]
pub(crate) struct View {
    image: ImageViewState,
    reading: bool,
    settings: ReadingSettings,
    focus: Option<PathBuf>,
    selection: Vec<PathBuf>,
}

impl View {
    pub(super) fn capture(app: &WindowApplication, id: TabId) -> Option<Self> {
        if let Some(view) = app.restart_views.get(&id) {
            return Some(view.clone());
        }
        let (image, reading, settings, focus, snapshot) = if Some(id) == app.displayed_tab {
            (
                app.image_view,
                app.reading_mode,
                app.reading_settings,
                &app.reading_focus,
                &app.folder_snapshot,
            )
        } else {
            let saved = app.retained_images.get(&id)?;
            (
                saved.view,
                saved.reading_mode,
                saved.reading_settings,
                &saved.reading_focus,
                &saved.folder_snapshot,
            )
        };
        let selection = snapshot
            .as_ref()
            .filter(|s| s.is_image_selection())
            .map(|s| s.items.iter().map(|i| i.path.clone()).collect())
            .unwrap_or_default();
        Some(Self {
            image,
            reading,
            settings,
            focus: focus.as_ref().map(|item| item.path.clone()),
            selection,
        })
    }

    pub(super) fn encode(self) -> Result<String> {
        let zoom = match self.image.zoom {
            ZoomMode::Fit => 0.,
            ZoomMode::Cover => -1.,
            ZoomMode::Actual => -2.,
            ZoomMode::Custom(z) => z,
        };
        let (x, y) = self.image.pan;
        let s = self.settings;
        let mut values = vec![
            zoom,
            x,
            y,
            self.reading as u8 as f32,
            s.page_count as f32,
            s.first_page_count as f32,
            (s.axis == ReadingAxis::Vertical) as u8 as f32,
            s.reversed as u8 as f32,
        ];
        if let Some(rect) = self.image.selection {
            values.extend([rect.min.x, rect.min.y, rect.max.x, rect.max.y]);
        }
        let mut data = numbers(&values);
        for path in std::iter::once(self.focus.unwrap_or_default()).chain(self.selection) {
            data.push('|');
            data.push_str(
                path.to_str()
                    .filter(|s| !s.contains(['|', '\n', '\r', '\t', '\0']))
                    .ok_or_else(invalid)?,
            );
        }
        Ok(data)
    }

    pub(super) fn decode(data: &str) -> Result<Self> {
        let mut parts = data.split('|');
        let values = parts
            .next()
            .ok_or_else(invalid)?
            .split(',')
            .map(|s| {
                s.parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or_else(invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        let [
            z,
            x,
            y,
            reading,
            count,
            first,
            vertical,
            reversed,
            ref tail @ ..,
        ] = values[..]
        else {
            return Err(invalid());
        };
        let zoom = match z {
            0. => ZoomMode::Fit,
            -1. => ZoomMode::Cover,
            -2. => ZoomMode::Actual,
            n if n > 0. => ZoomMode::Custom(n),
            _ => return Err(invalid()),
        };
        let selection = match *tail {
            [] => None,
            [x, y, u, v] => Some(UnitRect {
                min: UnitPoint { x, y },
                max: UnitPoint { x: u, y: v },
            }),
            _ => return Err(invalid()),
        };
        if !(1.0..=10.).contains(&count) || !(1.0..=count).contains(&first) {
            return Err(invalid());
        }
        Ok(Self {
            image: ImageViewState {
                zoom,
                pan: (x, y),
                selection,
            },
            settings: ReadingSettings {
                page_count: count as usize,
                first_page_count: first as usize,
                axis: if vertical == 1. {
                    ReadingAxis::Vertical
                } else {
                    ReadingAxis::Horizontal
                },
                reversed: reversed == 1.,
            },
            reading: reading == 1.,
            focus: parts.next().filter(|s| !s.is_empty()).map(PathBuf::from),
            selection: parts.map(PathBuf::from).collect(),
        })
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn restore_update_view(&mut self, view: View) {
        self.image_view = view.image;
        if self.media_kind != Some(MediaKind::Image) {
            return;
        }
        self.reading_settings = view.settings;
        self.reading_mode = view.reading;
        let item = |path: PathBuf| towavue_core::FolderMediaItem {
            identity: towavue_core::ShellIdentity::new(
                path.as_os_str().as_encoded_bytes().to_vec(),
            ),
            path,
            kind: MediaKind::Image,
        };
        self.reading_focus = view.focus.map(item);
        if let Some(first) = view.selection.first() {
            self.pending_folder = None;
            self.folder_snapshot = Some(FolderSnapshot {
                folder_identity: towavue_core::ShellIdentity::new(Vec::new()),
                folder_path: first.parent().unwrap_or(Path::new("")).to_owned(),
                items: view.selection.into_iter().map(item).collect(),
                sort_columns: vec![],
                source: FolderSnapshotSource::DroppedImages,
                generation: self.folder_order.request(None),
                captured_at: std::time::SystemTime::now(),
            });
        }
    }
}
