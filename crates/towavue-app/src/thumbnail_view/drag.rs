use super::*;

#[derive(Clone, PartialEq)]
enum Source {
    ThumbnailView {
        folder: PathBuf,
        generation: u64,
        current: Option<PathBuf>,
    },
    Gallery(u64),
}

#[derive(Clone, PartialEq)]
struct Scope {
    source: Source,
    screen: Rect,
    media: Rect,
    density: f32,
}

struct Drag {
    path: PathBuf,
    widget: egui::Id,
    origin: egui::Pos2,
}

#[derive(Default)]
pub(super) struct State {
    scope: Option<Scope>,
    drag: Option<Drag>,
    last_frame: u64,
    claimed: Option<u64>,
    eligible: bool,
}

impl State {
    pub(super) fn clear(&mut self) {
        self.drag = None;
        self.scope = None;
        self.eligible = false;
    }

    pub(super) fn cancel(&mut self, context: &Context) -> bool {
        let active = self.drag.is_some();
        self.clear();
        self.claimed = Some(context.cumulative_frame_nr());
        if active {
            context.stop_dragging();
        }
        active
    }

    pub(super) fn begin(
        &mut self,
        context: &Context,
        snapshot: Option<&FolderSnapshot>,
        current: Option<&Path>,
        media: Rect,
        enabled: bool,
    ) {
        let scope = snapshot.map(|snapshot| Scope {
            source: Source::ThumbnailView {
                folder: snapshot.folder_path.clone(),
                generation: snapshot.generation,
                current: current.map(Path::to_owned),
            },
            screen: context.content_rect(),
            media,
            density: context.pixels_per_point(),
        });
        self.begin_scope(context, scope, enabled);
    }

    pub(super) fn begin_recent(
        &mut self,
        context: &Context,
        revision: u64,
        media: Rect,
        enabled: bool,
    ) {
        self.begin_scope(
            context,
            Some(Scope {
                source: Source::Gallery(revision),
                screen: context.content_rect(),
                media,
                density: context.pixels_per_point(),
            }),
            enabled,
        );
    }

    fn begin_scope(&mut self, context: &Context, scope: Option<Scope>, enabled: bool) {
        let frame = context.cumulative_frame_nr();
        self.eligible = enabled
            && scope.is_some()
            && !egui::Popup::is_any_open(context)
            && context.input(|input| input.focused && !input.key_pressed(egui::Key::Escape));
        if (!self.eligible
            || (self.scope.is_some() && self.scope != scope)
            || frame > self.last_frame + 1)
            && let Some(drag) = self.drag.take()
        {
            if context.dragged_id() == Some(drag.widget) {
                context.stop_dragging();
            }
            self.claimed = Some(frame);
        }
        self.scope = scope;
        self.last_frame = frame;
    }

    pub(super) fn observe(&mut self, response: &egui::Response, path: &Path) {
        if self.eligible
            && self.drag.is_none()
            && self.claimed != Some(response.ctx.cumulative_frame_nr())
            && let Some(origin) =
                crate::view_drag_button_positions(response, egui::PointerButton::Primary).0
        {
            self.drag = Some(Drag {
                path: path.to_owned(),
                widget: response.id,
                origin,
            });
            self.claimed = Some(response.ctx.cumulative_frame_nr());
        }
    }

    pub(super) fn finish(&mut self, context: &Context) -> Option<UiAction> {
        let (pointer, down, released) = context.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.primary_down(),
                input.pointer.primary_released(),
            )
        });
        // OLE must see a held button. A complete gesture delivered in one batch
        // cannot start a drag and must never turn into a window on release.
        if released || !down {
            self.drag = None;
        }
        if let (Some(drag), Some(scope), Some(point)) = (&self.drag, &self.scope, pointer)
            && point.distance_sq(drag.origin) > 36.0
        {
            context.set_dragged_id(drag.widget);
            let drag = self.drag.take().expect("pending drag");
            self.claimed = Some(context.cumulative_frame_nr());
            return Some(match scope.source {
                Source::ThumbnailView { generation, .. } => {
                    UiAction::DragThumbnailViewFile(drag.path, generation)
                }
                Source::Gallery(revision) => UiAction::DragGalleryFile(drag.path, revision),
            });
        }
        None
    }
}
