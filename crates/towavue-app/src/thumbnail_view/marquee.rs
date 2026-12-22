//! This selection belongs to one listing, separately from the L-shaped
//! keyboard marker and the current document's image selection.
use super::*;
use crate::thumbnail_menu::{Owner, Scope};

struct Anchor {
    press: egui::Pos2,
    offset: egui::Pos2,
    initial: Range<usize>,
    // Sorted snapshot indices, captured once on Ctrl-press. Never accumulate
    // hits from intermediate rectangles when the pointer doubles back.
    retained: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Selection {
    source: Option<(Option<Owner>, Scope, u64)>,
    paths: Vec<PathBuf>,
    anchor: Option<Anchor>,
    sweep_frame: Option<u64>,
    dragged: bool,
    click: Option<egui::PointerButton>,
    folder: Option<PathBuf>,
}

impl ThumbnailView {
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
        let (press, down, released, point) = ctx.input(|i| {
            let p = &i.pointer;
            (
                i.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: button @ (egui::PointerButton::Primary | egui::PointerButton::Secondary),
                        pressed: true,
                        modifiers,
                    } => Some((*pos, *button, modifiers.ctrl)),
                    _ => None,
                }),
                p.secondary_down(),
                p.secondary_released(),
                p.interact_pos(),
            )
        });
        if let Some((at, button, ctrl)) = press {
            self.dragged = false;
            let inside = screen.contains(at) && !rail.contains(at);
            self.click = inside.then_some(button);
            self.anchor = (inside && button == egui::PointerButton::Secondary).then(|| {
                let retained = if ctrl && !self.paths.is_empty() {
                    let paths: std::collections::HashSet<_> = self.paths.iter().collect();
                    snapshot
                        .items
                        .iter()
                        .enumerate()
                        .filter_map(|(index, item)| paths.contains(&item.path).then_some(index))
                        .collect()
                } else {
                    Vec::new()
                };
                Anchor {
                    press: at,
                    offset: (at - origin).to_pos2(),
                    initial: range.clone(),
                    retained,
                }
            });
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
        let Anchor {
            press,
            offset,
            initial,
            retained,
        } = self.anchor.as_ref()?;
        let start = origin + offset.to_vec2();
        let end = screen.clamp(point?);
        let rect = Rect::from_two_pos(start, end);
        let indices = range.start.min(initial.start)..range.end.max(initial.end);
        // Scroll and layout changes move the content anchor even when
        // the pointer hasn't moved. Only pointer travel starts a sweep.
        if !self.dragged
            && (press.distance(point?) <= threshold || ctx.input(|i| i.pointer.secondary_clicked()))
        {
            if released {
                self.anchor = None;
            }
            return None;
        }
        self.dragged = true;
        self.sweep_frame = Some(ctx.cumulative_frame_nr());
        // Retain listing order across viewport scrolling. Never include the
        // document-only placeholder left behind by recycling its source.
        self.paths.clear();
        let left = retained.partition_point(|&i| i < indices.start);
        let right = retained.partition_point(|&i| i < indices.end);
        let inside = indices.filter(|&i| {
            card(i).intersects(rect) || retained[left..right].binary_search(&i).is_ok()
        });
        for index in retained[..left]
            .iter()
            .copied()
            .chain(inside)
            .chain(retained[right..].iter().copied())
        {
            let path = &snapshot.items[index].path;
            if deleted != Some(path.as_path()) {
                self.paths.push(path.clone());
            }
        }
        if released {
            self.anchor = None;
        }
        Some(rect)
    }
}
