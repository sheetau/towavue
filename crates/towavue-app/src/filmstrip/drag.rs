use super::*;

#[derive(Clone, PartialEq)]
enum Source {
    Filmstrip {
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
    offset: Vec2,
    crossed: bool,
    thumbnail: Rect,
    started: u64,
    exclusion: Option<Rect>,
}

#[derive(Default)]
pub(super) struct State {
    scope: Option<Scope>,
    drag: Option<Drag>,
    last_frame: u64,
    claimed: Option<u64>,
    eligible: bool,
    band: Option<Rect>,
}

impl State {
    pub(super) fn clear(&mut self) {
        self.drag = None;
        self.scope = None;
        self.eligible = false;
        self.band = None;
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
            source: Source::Filmstrip {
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
        self.observe_region(response, path, None);
    }

    pub(super) fn observe_recent(
        &mut self,
        response: &egui::Response,
        path: &Path,
        thumbnail: Rect,
    ) {
        self.observe_region(response, path, Some(thumbnail));
    }

    fn observe_region(&mut self, response: &egui::Response, path: &Path, exclusion: Option<Rect>) {
        if self.eligible
            && self.drag.is_none()
            && self.claimed != Some(response.ctx.cumulative_frame_nr())
            && let Some(origin) =
                crate::view_drag_button_positions(response, egui::PointerButton::Primary).0
            && exclusion.is_none_or(|rect| rect.contains(origin))
        {
            self.drag = Some(Drag {
                path: path.to_owned(),
                widget: response.id,
                origin,
                offset: origin - response.rect.min,
                crossed: false,
                thumbnail: exclusion
                    .unwrap_or(response.rect)
                    .intersect(response.interact_rect),
                started: response.ctx.cumulative_frame_nr(),
                exclusion,
            });
            self.claimed = Some(response.ctx.cumulative_frame_nr());
        }
    }

    pub(super) fn thumbnail(&self) -> Option<(u64, Rect, egui::Pos2)> {
        let drag = self.drag.as_ref().filter(|drag| drag.crossed)?;
        Some((drag.started, drag.thumbnail, drag.origin))
    }

    pub(super) fn active_pointer(
        &self,
        context: &Context,
        current: Option<&Path>,
    ) -> Option<(&Path, u64, egui::Pos2)> {
        let Source::Filmstrip {
            generation,
            current: owner,
            ..
        } = &self.scope.as_ref()?.source
        else {
            return None;
        };
        if owner.as_deref() != current {
            return None;
        }
        self.pointer(context)
            .map(|(path, point)| (path, *generation, point))
    }

    pub(super) fn recent_pointer(&self, context: &Context) -> Option<(&Path, u64, egui::Pos2)> {
        let Source::Gallery(revision) = self.scope.as_ref()?.source else {
            return None;
        };
        self.pointer(context)
            .map(|(path, point)| (path, revision, point))
    }

    fn pointer(&self, context: &Context) -> Option<(&Path, egui::Pos2)> {
        let scope = self.scope.as_ref()?;
        let drag = self.drag.as_ref()?;
        if !self.eligible
            || !drag.crossed
            || scope.screen != context.content_rect()
            || scope.density != context.pixels_per_point()
            || context.cumulative_frame_nr() > self.last_frame + 1
        {
            return None;
        }
        context.input(|input| {
            (input.focused && input.pointer.primary_down() && !input.key_pressed(egui::Key::Escape))
                .then(|| {
                    input
                        .pointer
                        .interact_pos()
                        .filter(|point| self.band.is_some_and(|band| !band.contains(*point)))
                        .map(|point| (drag.path.as_path(), point))
                })
                .flatten()
        })
    }

    pub(super) fn finish(
        &mut self,
        context: &Context,
        band: Option<Rect>,
        actions: &mut Vec<UiAction>,
    ) {
        let band = self.drag.as_ref().and_then(|drag| drag.exclusion).or(band);
        self.band = band;
        let (pointer, down, released) = context.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.primary_down(),
                input.pointer.primary_released(),
            )
        });
        if !down && !released {
            self.drag = None;
        }
        if let (Some(drag), Some(scope)) = (&mut self.drag, &self.scope) {
            if let Some(pointer) = pointer {
                drag.crossed |= band.is_some_and(|band| !band.contains(pointer))
                    && pointer.distance_sq(drag.origin) > 36.0;
            }
            if drag.crossed && down {
                context.set_dragged_id(drag.widget);
            }
            if released
                && drag.crossed
                // Leaving the band arms the drag, but returning cancels transfer
                // eligibility at the live/release position, including batched input.
                && pointer.is_some_and(|point| band.is_some_and(|band| !band.contains(point)))
                && pointer.is_some_and(|pointer| {
                    !scope.screen.contains(pointer)
                        || crate::tab_drag::over_incoming_client(context, pointer)
                })
            {
                let point = pointer.expect("drop point");
                actions.push(match &scope.source {
                    Source::Filmstrip { generation, .. } => {
                        UiAction::OpenWindow(drag.path.clone(), *generation, point, drag.offset)
                    }
                    Source::Gallery(revision) => UiAction::OpenGalleryWindow(
                        drag.path.clone(),
                        *revision,
                        point,
                        drag.offset,
                    ),
                });
            }
        }
        if released {
            self.drag = None;
            self.claimed = Some(context.cumulative_frame_nr());
        }
    }
}
