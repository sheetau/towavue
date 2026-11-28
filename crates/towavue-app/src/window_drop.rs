use super::*;
use towavue_runtime_windows::{DropCursor, TabDragCursor};

#[cfg(test)]
#[path = "window_drop_tests.rs"]
pub(super) mod tests;

#[derive(Clone, Copy, Debug, PartialEq)]
struct DragFeedback {
    source: WindowKey,
    target: Option<(WindowKey, egui::Pos2)>,
    cursor: egui::CursorIcon,
    badge: Option<tab_drag::badge::Kind>,
    native: Option<(DropCursor, Option<WindowKey>)>,
    point: egui::Pos2,
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn accepts_tab_drop(&self) -> bool {
        !self.fullscreen
            && !self.exit_requested
            && !self.modal_input_blocked()
            && !self.palette_open
            && self
                .ui_context
                .as_ref()
                .is_some_and(|context| !egui::Popup::is_any_open(context))
    }

    pub(crate) fn request_tab_drop(&mut self, id: TabId, point: egui::Pos2, anchor: egui::Vec2) {
        if self.tabs.gallery() == Some(id) {
            return;
        }
        let display_language = self.language();
        if !self.hosted_graphics {
            self.request_guarded(GuardedAction::DetachTab(id));
            return;
        }
        if !self.accepts_tab_drop() || !point.is_finite() || !anchor.is_finite() {
            return;
        }
        match self.tab_detach_request(id) {
            Ok(request) => self.pending_tab_drop = Some((request, point, anchor)),
            Err(error) => self.set_status(towavue_core::localization::formatted::tab_move_failed(
                display_language,
                &error.to_string(),
            )),
        }
    }

    pub(super) fn incoming_gap(&self, point: egui::Pos2) -> Option<usize> {
        if !self.accepts_tab_drop() || self.validate_transfer_window().is_err() {
            return None;
        }
        let context = self.ui_context.as_ref()?;
        if let Some(window) = &self.window {
            if (window.scale_factor() as f32 * context.zoom_factor() - context.pixels_per_point())
                .abs()
                > 0.001
            {
                return None;
            }
            let size = window
                .inner_size()
                .to_logical::<f32>(context.pixels_per_point() as f64);
            if (context.viewport_rect().size() - egui::vec2(size.width, size.height)).length_sq()
                > 1.0
            {
                return None;
            }
        }
        tab_drag::incoming_gap(context, &self.tabs.tab_ids().collect::<Vec<_>>(), point)
    }
}

impl WindowHost {
    fn tab_drag_feedback(
        &self,
        pick: impl Fn(&Self, WindowKey, egui::Pos2) -> Option<(WindowKey, egui::Pos2)>,
    ) -> Option<DragFeedback> {
        self.windows.iter().find_map(|(key, app)| {
            if app.exit_requested {
                return None;
            }
            let context = app.ui_context.as_ref()?;
            let tab = tab_drag::active_pointer(
                context,
                (
                    app.tabs.active_id(),
                    app.media_generation,
                    app.graphics_epoch,
                ),
            );
            let (point, local_drop, can_detach, thumbnail) = if let Some((tab, point, local_drop)) =
                tab
            {
                if !app.accepts_tab_drop() {
                    return None;
                }
                (
                    point,
                    local_drop,
                    local_drop
                        || (app.tabs.gallery() != Some(tab) && app.tab_detach_request(tab).is_ok()),
                    false,
                )
            } else {
                let point = if let Some((path, revision, point)) =
                    app.filmstrip.active_recent_drag(context)
                {
                    if !app.can_open_gallery_window(path, revision) {
                        return None;
                    }
                    point
                } else {
                    let (path, generation, point) =
                        app.filmstrip.active_drag(context, app.path.as_deref())?;
                    if !app.can_open_filmstrip_window(path, generation) {
                        return None;
                    }
                    point
                };
                (
                    point,
                    tab_drag::over_incoming_client(context, point),
                    app.validate_transfer_window().is_ok(),
                    true,
                )
            };
            let mut feedback = DragFeedback {
                source: *key,
                target: None,
                cursor: egui::CursorIcon::NoDrop,
                badge: None,
                native: None,
                point,
            };
            let mut destination = None;
            if local_drop {
                if !thumbnail || (can_detach && app.incoming_gap(point).is_some()) {
                    feedback.cursor = egui::CursorIcon::Move;
                    if thumbnail {
                        feedback.target = Some((*key, point));
                    }
                }
            } else if !thumbnail || !context.content_rect().contains(point) {
                if let Some((target, point)) = pick(self, *key, point) {
                    destination = Some(target);
                    if can_detach
                        && self
                            .windows
                            .get(&target)
                            .and_then(|app| app.incoming_gap(point))
                            .is_some()
                    {
                        feedback.target = Some((target, point));
                        feedback.cursor = egui::CursorIcon::Move;
                    }
                } else if can_detach && (thumbnail || app.tabs.tab_ids().count() > 1) {
                    feedback.cursor = egui::CursorIcon::Move;
                }
            }
            if thumbnail {
                feedback.badge = Some(if feedback.cursor == egui::CursorIcon::NoDrop {
                    tab_drag::badge::Kind::Forbidden
                } else if feedback.target.is_some() {
                    tab_drag::badge::Kind::Move
                } else {
                    tab_drag::badge::Kind::New
                });
            } else {
                let effect = if feedback.cursor == egui::CursorIcon::NoDrop {
                    DropCursor::Forbidden
                } else if local_drop || feedback.target.is_some() {
                    DropCursor::Move
                } else {
                    DropCursor::NewWindow
                };
                feedback.native = Some((effect, destination));
            }
            Some(feedback)
        })
    }

    fn update_tab_cursor_with(
        &mut self,
        feedback: Option<DragFeedback>,
        mut apply: impl FnMut(&WindowApplication, egui::CursorIcon),
    ) {
        let source = feedback.map(|feedback| feedback.source);
        if self.tab_cursor_owner != source
            && let Some(previous) = self.tab_cursor_owner.and_then(|key| self.windows.get(&key))
        {
            apply(previous, previous.platform_cursor);
        }
        self.tab_cursor_owner = source;
        if let Some(feedback) = feedback.filter(|f| f.native.is_none())
            && let Some(app) = self.windows.get(&feedback.source)
        {
            // Reapply after rendering/native mouse messages, even if the effect did not change.
            apply(
                app,
                if feedback.badge.is_some() {
                    egui::CursorIcon::Default
                } else {
                    feedback.cursor
                },
            );
        }
    }

    fn update_drag_badge(
        &mut self,
        event_loop: &ActiveEventLoop,
        mut feedback: Option<DragFeedback>,
        visible: bool,
    ) -> Option<DragFeedback> {
        let display_language = self.language.settings.display;
        let Some(item) = feedback.as_ref().filter(|item| item.badge.is_some()) else {
            self.tab_badge = None;
            self.tab_badge_failed = false;
            return feedback;
        };
        if !self.tab_badge_failed {
            let result = self
                .source_client_position(item.source, item.point)
                .and_then(|point| {
                    if self.tab_badge.is_none() {
                        self.tab_badge = Some(tab_drag::badge::Badge::new().map_err(|error| {
                            towavue_runtime_windows::native_ui_error_message(
                                error.as_ref(),
                                display_language,
                            )
                        })?);
                    }
                    let badge = self.tab_badge.as_mut().expect("created badge");
                    let density = badge.density_at(event_loop, (point.x, point.y));
                    badge
                        .update(
                            item.badge.expect("badge kind"),
                            (point.x, point.y),
                            density,
                            visible,
                        )
                        .map_err(|error| {
                            towavue_runtime_windows::native_ui_error_message(
                                error.as_ref(),
                                display_language,
                            )
                        })
                });
            if let Err(error) = result {
                self.tab_badge = None;
                self.tab_badge_failed = true;
                if let Some(app) = self.windows.get_mut(&item.source) {
                    app.set_status(
                        towavue_core::localization::formatted::tab_drag_feedback_failed(
                            display_language,
                            &error.to_string(),
                        ),
                    );
                }
            }
        }
        if self.tab_badge_failed
            && let Some(item) = &mut feedback
        {
            item.badge = None; // Retain native Move/NoDrop if decoration creation fails.
        }
        feedback
    }

    pub(super) fn source_client_position(
        &self,
        source: WindowKey,
        point: egui::Pos2,
    ) -> Result<winit::dpi::PhysicalPosition<i32>, String> {
        let app = self.windows.get(&source).ok_or(
            localization::Text::TransferSourceClosed.in_language(self.language.settings.display),
        )?;
        let window = app.window.as_ref().ok_or(
            localization::Text::TransferSourceNotReady.in_language(self.language.settings.display),
        )?;
        let origin = window.inner_position().map_err(|error| error.to_string())?;
        let density = app
            .ui_context
            .as_ref()
            .ok_or(
                localization::Text::TransferUiNotReady.in_language(self.language.settings.display),
            )?
            .pixels_per_point();
        Ok(winit::dpi::PhysicalPosition::new(
            origin.x + (point.x * density).round() as i32,
            origin.y + (point.y * density).round() as i32,
        ))
    }

    pub(super) fn window_at_drop(
        &self,
        source: WindowKey,
        point: egui::Pos2,
    ) -> Option<(WindowKey, egui::Pos2)> {
        let app = self.windows.get(&source)?;
        let window = app.window.as_ref()?;
        let density = app.ui_context.as_ref()?.pixels_per_point();
        let physical = (
            (point.x * density).round() as i32,
            (point.y * density).round() as i32,
        );
        self.windows.iter().find_map(|(key, target)| {
            if *key == source || target.exit_requested {
                return None;
            }
            let (x, y) = towavue_runtime_windows::unobscured_window_point(
                window.as_ref(),
                target.window.as_ref()?.as_ref(),
                physical,
            )?;
            let density = target.ui_context.as_ref()?.pixels_per_point();
            Some((*key, egui::pos2(x as f32 / density, y as f32 / density)))
        })
    }

    fn merge_tab_drop(
        &mut self,
        source: WindowKey,
        request: &tab_transfer::DetachRequest,
        target: WindowKey,
        point: egui::Pos2,
    ) -> Result<TabId, String> {
        let gap = self
            .windows
            .get(&target)
            .and_then(|app| app.incoming_gap(point))
            .ok_or(
                localization::Text::TransferAvailableWindow
                    .in_language(self.language.settings.display),
            )?;
        self.move_tab(source, target, request, gap)
    }

    pub(super) fn update_tab_drops(&mut self, event_loop: &ActiveEventLoop, visible: bool) {
        self.update_tab_drops_with(event_loop, visible, Self::window_at_drop);
    }

    pub(super) fn update_tab_drops_with(
        &mut self,
        event_loop: &ActiveEventLoop,
        visible: bool,
        pick: impl Fn(&Self, WindowKey, egui::Pos2) -> Option<(WindowKey, egui::Pos2)>,
    ) {
        let display_language = self.language.settings.display;
        let pending: Vec<_> = self
            .windows
            .iter_mut()
            .filter_map(|(key, app)| app.pending_tab_drop.take().map(|request| (*key, request)))
            .collect();
        if !pending.is_empty() {
            self.drag_cursor = None;
            self.tab_badge = None;
        }
        for (source, (request, point, anchor)) in pending {
            if let Some(app) = self.windows.get_mut(&source) {
                app.tab_ghost = None;
            }
            if self
                .windows
                .get(&source)
                .is_none_or(|app| app.tabs.gallery() == Some(request.tab))
            {
                continue;
            }
            // Native picking already excludes obscured client regions and the
            // source window. A picked but unavailable target must reject the drop,
            // not fall through to an unintended new window.
            let result = if let Some((target, point)) = pick(self, source, point) {
                self.merge_tab_drop(source, &request, target, point)
                    .map(|_| {
                        if visible && let Some(window) = &self.windows[&target].window {
                            let _ = towavue_runtime_windows::activate_window(window.as_ref());
                        }
                    })
            } else if self
                .windows
                .get(&source)
                .is_some_and(|app| app.tabs.tab_ids().count() <= 1)
            {
                Err(localization::Text::MoveLastTabHint
                    .in_language(display_language)
                    .into())
            } else {
                self.source_client_position(source, point)
                    .and_then(|position| {
                        self.detach_tab(event_loop, source, &request, visible, position, anchor)
                    })
                    .map(|_| ())
            };
            if let Err(error) = result
                && let Some(app) = self.windows.get_mut(&source)
            {
                app.set_status(towavue_core::localization::formatted::tab_move_failed(
                    display_language,
                    &error.to_string(),
                ));
            }
        }
        let feedback = self.tab_drag_feedback(pick);
        let target = feedback.and_then(|feedback| feedback.target);
        for (key, app) in &mut self.windows {
            let pointer = target
                .filter(|(target, _)| target == key)
                .map(|(_, point)| point);
            if app.incoming_tab_pointer != pointer {
                app.incoming_tab_pointer = pointer;
                app.request_redraw();
            }
        }
        let native = feedback.and_then(|f| f.native.map(|(style, target)| (f, style, target)));
        // Clear stale overrides before restoring the source's ordinary winit cursor.
        if native.is_none() {
            self.drag_cursor = None;
        }
        let screen =
            native.and_then(|(f, _, _)| self.source_client_position(f.source, f.point).ok());
        for (key, app) in &mut self.windows {
            if native.is_some_and(|(f, _, _)| f.source == *key) {
                if let Some(ghost) = &mut app.tab_ghost
                    && let Some(layer) = &mut ghost.layer
                    && let Some(point) = screen
                {
                    let _ = layer.move_to(
                        (
                            point.x.saturating_sub(ghost.offset.0),
                            point.y.saturating_sub(ghost.offset.1),
                        ),
                        visible,
                    );
                }
            } else {
                app.tab_ghost = None;
            }
        }
        let feedback = self.update_drag_badge(event_loop, feedback, visible);
        self.update_tab_cursor_with(feedback, |app, cursor| {
            if visible && let Some(window) = &app.window {
                cursor::set_native(window, cursor, app.media_cursors.as_ref());
            }
        });
        if let Some((f, style, target)) = native
            && visible
            && let Some(source) = self
                .windows
                .get(&f.source)
                .and_then(|app| app.window.as_ref())
        {
            let target = target.and_then(|key| self.windows.get(&key)?.window.as_ref());
            source.set_cursor_visible(true);
            TabDragCursor::show(&mut self.drag_cursor, source, target, style);
        }
    }
}
