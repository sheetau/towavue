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
    click: Option<egui::PointerButton>,
    folder: Option<PathBuf>,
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
    // Park only completed membership, never a pointer capture. A restored tab
    // may have a fresh instance/generation and a reordered folder snapshot.
    pub(super) fn park(&mut self) -> Self {
        Self {
            paths: std::mem::take(&mut self.paths),
            source: self.source,
            folder: self.folder.take(),
            ..Default::default()
        }
    }

    pub(super) fn bind(
        &mut self,
        owner: Option<Owner>,
        scope: Scope,
        snapshot: Option<&FolderSnapshot>,
    ) {
        let Some(listing) = snapshot else {
            self.click = None;
            self.anchor = None;
            return;
        };
        let key = (owner, scope, listing.generation);
        if self.source == Some(key) && self.folder.as_ref() == Some(&listing.folder_path) {
            return;
        }
        // Tab activation may first show a cached listing and then publish
        // a refreshed generation. Revalidate paths on either transition.
        let same_listing = self.source.is_some_and(|(old, previous, _)| {
            old.map(|o| o.tab) == owner.map(|o| o.tab) && previous == scope
        }) && self.folder.as_ref() == Some(&listing.folder_path);
        let mut next = Self {
            source: Some(key),
            folder: Some(listing.folder_path.clone()),
            ..Default::default()
        };
        if same_listing && !self.paths.is_empty() {
            let selected: std::collections::HashSet<_> = self.paths.drain(..).collect();
            next.paths = listing
                .items
                .iter()
                .filter(|item| selected.contains(&item.path))
                .map(|item| item.path.clone())
                .collect();
        }
        *self = next;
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
        rail: Rect,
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
            self.click = None;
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
        if let Some(at) = press {
            self.dragged = false;
            let inside = screen.contains(at) && !rail.contains(at);
            self.click = inside.then_some(if secondary {
                egui::PointerButton::Secondary
            } else {
                egui::PointerButton::Primary
            });
            self.anchor = (inside && secondary).then(|| ((at - origin).to_pos2(), range.clone()));
        }
        if let Some(button) = self.click
            && ctx.input(|i| i.pointer.button_released(button))
        {
            self.click = None;
            if !self.dragged
                && ctx.input(|i| i.pointer.button_clicked(button))
                && let Some(at) = point.filter(|p| screen.contains(*p) && !rail.contains(*p))
                && !range
                    .clone()
                    .any(|i| card(i).contains(at) && self.contains(&snapshot.items[i].path))
            {
                self.paths.clear();
            }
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
