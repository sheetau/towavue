use super::*;

pub(crate) enum Panel {
    Downloading(ReleaseVersion, u8),
    Message(String, Instant),
}

impl Panel {
    pub(crate) fn message(message: String) -> Self {
        Self::Message(message, Instant::now() + Duration::from_secs(8))
    }
    #[cfg(test)]
    pub(crate) fn text(&self) -> Option<&str> {
        if let Self::Message(text, _) = self {
            Some(text)
        } else {
            None
        }
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn draw_update_panel(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let language = localization::language(ctx);
        let t = |key: Text| key.in_language(language);
        let mut buttons = Vec::new();
        let mut progress = None;
        let mut busy = false;
        let mut ready = false;
        let message = if let Some(close) = &self.update_close {
            if close.purpose != ClosePurpose::Update {
                return;
            }
            busy = true;
            if !close.committing {
                buttons.push(t(Text::Cancel));
            }
            t(Text::UpdateRestarting).to_string()
        } else if let Some(notice) = self.update_notice {
            ready = true;
            buttons.extend([t(Text::NativeRestartNow), t(Text::NativeInstallNext)]);
            if notice.failed {
                t(Text::NativePreviousInstallFailed).trim().to_string()
            } else {
                format!("{}  {}", t(Text::UpdateReadyTitle), notice.version)
            }
        } else {
            match self.update_panel.as_ref() {
                None => return,
                Some(Panel::Downloading(version, percent)) => {
                    progress = Some(f32::from(*percent) / 100.0);
                    if *percent == 100 {
                        t(Text::UpdateVerifying).to_string()
                    } else {
                        format!("{}  {version}  {percent}%", t(Text::UpdateDownloading))
                    }
                }
                Some(Panel::Message(text, until)) => {
                    let remaining = until.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        self.update_panel = None;
                        return;
                    }
                    ctx.request_repaint_after(remaining);
                    buttons.push(t(Text::NativeOk));
                    text.clone()
                }
            }
        };
        let media = chrome::modal_bounds(ctx);
        if media.width() <= 12.0 || media.height() <= 12.0 {
            return;
        }
        let message = message.trim().replace(['\n', '\r'], " ");
        let pad = chrome::PADDING as f32;
        let enabled = if busy {
            self.update_status_enabled()
        } else {
            !self.modal_input_blocked() && !self.palette_open
        };
        // Use the dialog frame and footer without a modal layer or a backdrop.
        // Only the panel's own bounds intercept pointer events.
        let frame = egui::Frame::popup(&ctx.global_style())
            .inner_margin(chrome::PADDING)
            .fill(chrome::BACKGROUND)
            .stroke(egui::Stroke::new(1.0, chrome::BORDER));
        let mut choice = None;
        egui::Area::new("update-status".into())
            .order(egui::Order::Foreground)
            .movable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::Vec2::ZERO)
            .constrain_to(media)
            .enabled(enabled)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_width((media.width() - 2.0 * pad - 2.0).clamp(1.0, 264.0));
                    ui.spacing_mut().item_spacing.y = pad;
                    let (mut header, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), chrome::ROW_HEIGHT),
                        egui::Sense::hover(),
                    );
                    if ready {
                        let close = header
                            .with_min_x((header.right() - chrome::ROW_HEIGHT).max(header.left()));
                        header.max.x = close.left();
                        if ui
                            .put(close, egui::Button::new("×").frame(false))
                            .on_hover_text(t(Text::DismissUpdate))
                            .clicked()
                        {
                            actions.push(UiAction::Update(Action::Dismiss));
                        }
                    }
                    let inset = pad.min(header.width() * 0.5);
                    let title = egui::RichText::new(&message)
                        .size(chrome::TEXT_LG)
                        .color(chrome::FOREGROUND);
                    ui.put(
                        header.shrink2(egui::vec2(inset, 0.0)),
                        egui::Label::new(title).truncate().halign(egui::Align::Min),
                    )
                    .on_hover_text(&message);
                    if progress.is_some() || busy {
                        let pixel = 1.0 / ctx.pixels_per_point();
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), pixel),
                            egui::Sense::hover(),
                        );
                        let top = (rect.top() / pixel).round() * pixel;
                        let track = egui::Rect::from_min_size(
                            egui::pos2(rect.left(), top),
                            egui::vec2(rect.width(), pixel),
                        );
                        crate::export_progress::accessibility(
                            ui,
                            track,
                            "panel-update-progress",
                            t(Text::NativeUpdateTitle),
                            &message,
                            progress,
                        );
                        ui.painter().rect_filled(track, 0.0, chrome::BORDER);
                        let fill = if let Some(fraction) = progress {
                            track.with_max_x(track.left() + track.width() * fraction)
                        } else {
                            ctx.request_repaint_after(Duration::from_millis(33));
                            let phase = ctx.input(|i| (i.time * 0.7).fract() as f32);
                            let start = track.left() + track.width() * (phase * 1.3 - 0.3);
                            track
                                .with_min_x(start)
                                .with_max_x(start + track.width() * 0.3)
                                .intersect(track)
                        };
                        if fill.is_positive() {
                            ui.painter().rect_filled(fill, 0.0, chrome::FOREGROUND);
                        }
                    }
                    if !buttons.is_empty() {
                        let items = buttons.iter().map(|text| (*text, true)).collect::<Vec<_>>();
                        choice = chrome::modal_actions(ui, &items)
                            .iter()
                            .position(egui::Response::clicked);
                    }
                });
            });
        if let Some(index) = choice {
            if ready {
                actions.push(UiAction::Update(
                    [Action::Install, Action::NextLaunch][index],
                ));
            } else if busy {
                actions.push(UiAction::Update(Action::Cancel));
            } else {
                self.update_panel = None;
            }
        }
    }
}
