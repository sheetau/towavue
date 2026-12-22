//! This selection belongs to one listing, separately from the L-shaped
//! keyboard marker and the current document's image selection.
use super::*;
use crate::thumbnail_menu::{Owner, Scope};

#[derive(Default)]
pub(super) struct Selection {
    source: Option<(Option<Owner>, Scope, u64)>,
    paths: Vec<PathBuf>,
    anchor: Option<(egui::Pos2, Range<usize>)>,
    sweep_frame: Option<u64>,
    dragged: bool,
}

impl Filmstrip {
    pub(crate) fn clear_selection(&mut self) -> bool {
        let active = self.marquee.anchor.is_some() || !self.marquee.paths.is_empty();
        self.marquee = Selection::default();
        active
    }

    pub(crate) fn selected_files(&self, hit: &Path) -> Option<&[PathBuf]> {
        let selection = &self.marquee;
        (selection.paths.len() > 1 && selection.contains(hit)).then_some(&selection.paths)
    }
}

impl Selection {
    pub(super) fn bind(
        &mut self,
        owner: Option<Owner>,
        scope: Scope,
        snapshot: Option<&FolderSnapshot>,
    ) {
        let key = snapshot.map(|s| (owner, scope, s.generation));
        if self.source != key {
            *self = Self {
                source: key,
                ..Default::default()
            };
        }
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
        self.paths.iter().any(|item| item == path)
    }

    pub(super) fn sweeping(&self, context: &Context) -> bool {
        self.sweep_frame == Some(context.cumulative_frame_nr())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn update(
        &mut self,
        ui: &egui::Ui,
        screen: Rect,
        origin: egui::Pos2,
        range: Range<usize>,
        card: &impl Fn(usize) -> Rect,
        snapshot: &FolderSnapshot,
        deleted: Option<&Path>,
    ) -> Option<Rect> {
        let ctx = ui.ctx();
        if !ui.is_enabled()
            || egui::Popup::is_any_open(ctx)
            || crate::cursor::pointer_gestures_cancelled(ctx)
            || !ctx.input(|i| i.focused)
        {
            self.anchor = None;
            return None;
        }
        let threshold = ctx.options(|o| o.input_options.max_click_dist);
        let (press, secondary, down, released, point) = ctx.input(|i| {
            let p = &i.pointer;
            (
                i.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary | egui::PointerButton::Secondary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                }),
                p.secondary_pressed(),
                p.secondary_down(),
                p.secondary_released(),
                p.interact_pos(),
            )
        });
        if let Some(at) = press.filter(|p| screen.contains(*p)) {
            if !range
                .clone()
                .any(|i| card(i).contains(at) && self.contains(&snapshot.items[i].path))
            {
                self.paths.clear();
            }
            self.dragged = false;
            self.anchor = secondary.then(|| ((at - origin).to_pos2(), range.clone()));
        }
        if !down && !released {
            self.anchor = None;
            return None;
        }
        let (offset, initial) = self.anchor.as_ref()?;
        let start = origin + offset.to_vec2();
        let end = screen.clamp(point?);
        let rect = Rect::from_two_pos(start, end);
        let indices = range.start.min(initial.start)..range.end.max(initial.end);
        if released {
            self.anchor = None;
        }
        if start.distance(end) <= threshold && !self.dragged {
            return None;
        }
        self.dragged = true;
        self.sweep_frame = Some(ctx.cumulative_frame_nr());
        // Retain listing order across viewport scrolling. Never include the
        // document-only placeholder left behind by recycling its source.
        self.paths.clear();
        for index in indices {
            let path = &snapshot.items[index].path;
            if deleted != Some(path.as_path()) && card(index).intersects(rect) {
                self.paths.push(path.clone());
            }
        }
        Some(rect)
    }
}
