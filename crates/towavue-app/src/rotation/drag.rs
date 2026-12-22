use super::*;

pub(crate) struct RotationDrag {
    preview: RotationDialog,
    origin: egui::Pos2,
    rect: egui::Rect,
    tenths: i16,
}

pub(crate) enum RotationResponse {
    Inactive,
    Preview,
    Cancelled,
}

fn modifiers_allow_rotation(modifiers: egui::Modifiers) -> bool {
    modifiers.alt && !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd
}

pub(crate) const SNAP_DEGREES: f32 = 15.;

pub(crate) fn drag_angle(dx: f32, shift: bool, operations: &[EditOperation]) -> i16 {
    let delta = (dx * 5.).round().clamp(-1800., 1800.) as i32;
    if !shift || delta == 0 {
        return delta as i16;
    }
    // Screen-relative rotations add. Either reflection reverses the sign.
    // Quarter turns and the 180 degree reflection offset are whole grid steps.
    let step = SNAP_DEGREES as i32 * 10;
    let base = operations.iter().fold(0i32, |a, op| match op {
        EditOperation::RotateImage(r) => a + i32::from(r.tenths()),
        EditOperation::RotateVideo(r) => a + i32::from(r.tenths()),
        EditOperation::FlipHorizontal | EditOperation::FlipVertical => -a,
        _ => a,
    });
    let snapped = ((base + delta) as f32 / step as f32).round() as i32 * step - base;
    // The edit representation accepts a signed half-turn in either direction.
    if snapped.abs() > 1800 {
        (snapped - snapped.signum() * 3600) as i16
    } else {
        snapped as i16
    }
}

pub(crate) struct RotationInput {
    pub origin: Option<egui::Pos2>,
    pub release: Option<egui::Pos2>,
    pub alt_press: bool,
    pub held: bool,
    pub shift: bool,
    pub released_with_alt: bool,
    pub interrupted: bool,
}

pub(crate) fn rotation_input(ui: &egui::Ui, response: &egui::Response) -> RotationInput {
    let (origin, release) = view_drag_button_positions(response, egui::PointerButton::Primary);
    // Leaving the client does not end Windows capture. A real loss of the
    // press still invalidates the preview, even without a subsequent release.
    let cancelled = crate::cursor::pointer_gestures_cancelled(ui.ctx());
    ui.input(|input| RotationInput {
        origin,
        release,
        alt_press: origin.is_some()
            && input
                .events
                .iter()
                .find_map(|event| match event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some(modifiers_allow_rotation(*modifiers)),
                    _ => None,
                })
                .unwrap_or(false),
        held: modifiers_allow_rotation(input.modifiers),
        shift: input
            .events
            .iter()
            .find_map(|event| match event {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers,
                    ..
                } => Some(modifiers.shift),
                _ => None,
            })
            .unwrap_or(input.modifiers.shift),
        released_with_alt: input
            .events
            .iter()
            .find_map(|event| match event {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers,
                    ..
                } => Some(modifiers_allow_rotation(*modifiers)),
                _ => None,
            })
            .unwrap_or(false),
        interrupted: cancelled
            || !input.focused
            || input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::WindowFocused(false)
                        | egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed: true,
                            ..
                        }
                        | egui::Event::MouseWheel { .. }
                        | egui::Event::PointerButton {
                            button: egui::PointerButton::Secondary,
                            pressed: true,
                            ..
                        }
                )
            }),
    })
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn cancel_stale_rotation_drag(&mut self) {
        if self
            .rotation_drag
            .as_ref()
            .is_some_and(|drag| !self.rotation_is_current(&drag.preview))
        {
            self.cancel_view_drag();
        }
    }
    pub(crate) fn draw_rotation_drag(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        image_rect: egui::Rect,
    ) -> RotationResponse {
        let RotationInput {
            origin,
            release,
            alt_press,
            held,
            shift,
            released_with_alt,
            interrupted,
        } = rotation_input(ui, response);
        if self.rotation_drag.is_none() && !alt_press {
            return RotationResponse::Inactive;
        }
        let was_active = self.rotation_drag.is_some();
        if interrupted
            || ui.ctx().dragged_id().is_some_and(|id| id != response.id)
            || !(if release.is_some() {
                released_with_alt
            } else {
                held
            })
            || !self.view_drag_allowed(ui.ctx())
        {
            if was_active {
                self.cancel_view_drag();
            }
            return RotationResponse::Cancelled;
        }
        if self.rotation_drag.is_none() {
            let Some(origin) = origin.filter(|pos| image_rect.contains(*pos)) else {
                return RotationResponse::Cancelled;
            };
            if self.view_drag.is_some() {
                return RotationResponse::Inactive;
            }
            let Some(preview) = self.capture_rotation() else {
                return RotationResponse::Cancelled;
            };
            let size = (
                preview.transform.size.0 as u32,
                preview.transform.size.1 as u32,
            );
            let pixels_per_point = ui.ctx().pixels_per_point();
            let viewport = ui.max_rect();
            let scale = self
                .image_view
                .scale(size, (viewport.size() * pixels_per_point).into())
                / pixels_per_point;
            let rect = egui::Rect::from_center_size(
                viewport.center() + egui::vec2(self.image_view.pan.0, self.image_view.pan.1),
                egui::vec2(preview.transform.size.0, preview.transform.size.1) * scale,
            );
            self.rotation_drag = Some(RotationDrag {
                preview,
                origin,
                rect,
                tenths: 0,
            });
        }
        let display_language = self.language();
        let drag = self.rotation_drag.as_mut().expect("rotation drag");
        if let Some(pointer) = release.or_else(|| ui.input(|input| input.pointer.interact_pos())) {
            drag.tenths = drag_angle(pointer.x - drag.origin.x, shift, &drag.preview.operations);
        }
        let value = ImageRotation::new(
            drag.tenths,
            (
                drag.preview.transform.size.0 as u32,
                drag.preview.transform.size.1 as u32,
            ),
        );
        let painter = ui.painter_at(ui.max_rect());
        let mesh = rotated_mesh(
            drag.preview.texture.id(),
            drag.rect,
            drag.preview.transform,
            drag.tenths,
        );
        paint_checkerboard(&painter, mesh.calc_bounds());
        painter.add(mesh);
        response
            .clone()
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        ui.put(
            egui::Rect::from_min_size(
                ui.max_rect().min + egui::vec2(8.0, 8.0),
                egui::vec2((ui.max_rect().width() - 16.0).max(1.0), 48.0),
            ),
            egui::Label::new(formatted::rotation_drag(
                display_language,
                f32::from(drag.tenths) / 10.0,
                if value.is_some() {
                    Text::RotationDragApplyHelp.in_language(display_language)
                } else {
                    Text::RotationDragCanvasLimit.in_language(display_language)
                },
            ))
            .wrap(),
        );
        if release.is_some() {
            let drag = self.rotation_drag.take().expect("released rotation");
            if released_with_alt {
                if value.is_none() {
                    self.set_status(
                        Text::RotationCancelledCanvasLimit
                            .in_language(display_language)
                            .into(),
                    );
                }
                self.commit_rotation(drag.preview, value);
                if self.image_edit_pending
                    && let Some(held) = self
                        .image
                        .as_mut()
                        .and_then(|image| image.held_edit_view.as_mut())
                {
                    // Keep the released live preview until its resampled pixels arrive.
                    held.rotation_tenths = drag.tenths;
                }
            } else {
                self.request_redraw();
            }
        }
        RotationResponse::Preview
    }

    pub(crate) fn rotation_modifiers_changed(&mut self) {
        if (self.rotation_drag.is_none() && self.video_rotation_drag.is_none())
            || (self.modifiers.alt_key()
                && !self.modifiers.control_key()
                && !self.modifiers.super_key())
        {
            return;
        }
        // A release already queued with Alt ends the gesture before this modifier change.
        let released = self.ui_state.as_mut().is_some_and(|state| state.egui_input_mut().events.iter().any(|event| matches!(event,
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, modifiers, .. }
            if modifiers_allow_rotation(*modifiers))));
        if !released {
            self.cancel_view_drag();
        }
    }
}

#[cfg(test)]
mod tests;
