use super::*;

#[derive(Clone)]
pub(crate) enum Panel {
    Downloading(ReleaseVersion, u8),
    Message(String, Instant),
    RestartResult(String),
}

impl Panel {
    pub(crate) fn message(message: String) -> Self {
        Self::Message(message, Instant::now() + Duration::from_secs(8))
    }
    pub(crate) fn restart_result(message: String) -> Self {
        Self::RestartResult(message)
    }
    #[cfg(test)]
    pub(crate) fn text(&self) -> Option<&str> {
        if let Self::Message(text, _) | Self::RestartResult(text) = self {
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
        let mut primary = None;
        let mut dismiss = None;
        let mut progress = None;
        let busy = self.update_close.is_some();
        let message = if let Some(close) = &self.update_close {
            if close.purpose != ClosePurpose::Update {
                return;
            }
            if !close.committing {
                primary = Some((t(Text::Cancel), Action::Cancel));
            }
            t(Text::UpdateRestarting).to_owned()
        } else if let Some(notice) = self.update_notice {
            match notice {
                Notice::Available(version) => {
                    primary = Some((t(Text::UpdateDownload), Action::Download(version)));
                    dismiss = Some((Text::UpdateRemindLater, Some(Action::RemindLater)));
                    t(Text::UpdateAvailable).to_owned()
                }
                Notice::Ready { failed } => {
                    primary = Some((t(Text::NativeRestartNow), Action::Install));
                    dismiss = Some((Text::NativeInstallNext, Some(Action::NextLaunch)));
                    t(if failed {
                        Text::NativePreviousInstallFailed
                    } else {
                        Text::UpdateReadyTitle
                    })
                    .to_owned()
                }
            }
        } else {
            match self.update_panel.as_ref() {
                None => return,
                Some(Panel::Downloading(version, percent)) => {
                    progress = Some((*version, f32::from(*percent) / 100.0));
                    if *percent == 100 {
                        t(Text::UpdateVerifying).to_string()
                    } else {
                        format!("{}: {percent}%", t(Text::UpdateDownloading))
                    }
                }
                Some(panel @ (Panel::Message(text, _) | Panel::RestartResult(text))) => {
                    if let Panel::Message(_, until) = panel {
                        let remaining = until.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            self.update_panel = None;
                            return;
                        }
                        ctx.request_repaint_after(remaining);
                    }
                    dismiss = Some((Text::UpdateDismiss, None));
                    text.clone()
                }
            }
        };
        let media = chrome::modal_bounds(ctx);
        let message = message.trim().replace(['\n', '\r'], " ");
        let pad = chrome::PADDING as f32;
        let height = chrome::ROW_HEIGHT;
        let available = media.width() - 2.0 * (pad + 1.0);
        if available < height || media.height() < height + 2.0 * (pad + 1.0) {
            return;
        }
        let enabled = if busy {
            self.update_status_enabled()
        } else {
            !self.modal_input_blocked() && !self.palette_open
        };
        // A nonblocking row uses the same frame, title and primary button as
        // dialogs. Reserve the controls before truncating the heading.
        let mut close_panel = false;
        egui::Area::new("update-status".into())
            .order(egui::Order::Foreground)
            .movable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::Vec2::ZERO)
            .constrain_to(media)
            .enabled(enabled)
            .show(ctx, |ui| {
                let frame = chrome::modal_frame(ctx);
                let rect = frame
                    .show(ui, |ui| {
                        chrome::flat_buttons(ui);
                        let close_space = if dismiss.is_some() { height + pad } else { 0.0 };
                        let button_width = primary.map_or(0.0, |(label, _)| {
                            let font = egui::TextStyle::Button.resolve(ui.style());
                            (ui.painter()
                                .layout_no_wrap(label.to_owned(), font, chrome::SURFACE)
                                .size()
                                .x
                                + 14.0)
                                .ceil()
                                .max(60.0)
                                .min((available - close_space - pad).max(0.0))
                        });
                        let controls = close_space
                            + if primary.is_some() {
                                button_width + pad
                            } else {
                                0.0
                            };
                        let title_width = (available - controls).max(0.0);
                        let mut used = 0.0;
                        if title_width > 2.0 * pad {
                            let mut title_ui = ui.new_child(egui::UiBuilder::new().max_rect(
                                egui::Rect::from_min_size(
                                    ui.next_widget_position(),
                                    egui::vec2(title_width, height),
                                ),
                            ));
                            chrome::modal_heading(
                                &mut title_ui,
                                &message,
                                &[],
                                egui::TextWrapMode::Truncate,
                            );
                            used = title_ui.min_rect().width().min(title_width);
                        }
                        let width = (used + controls).min(available);
                        let (row, _) =
                            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                        if let Some((label, action)) = primary {
                            let right = row.right() - close_space;
                            let button = row.with_max_x(right).with_min_x(right - button_width);
                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(button));
                            chrome::emphasize_button(&mut child);
                            child.spacing_mut().button_padding = egui::vec2(7.0, 2.0);
                            if child
                                .put(
                                    button,
                                    egui::Button::new(label).truncate().min_size(button.size()),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::Update(action));
                            }
                        }
                        if let Some((help, action)) = dismiss {
                            // Tab hit testing extends into the title bar. Share only
                            // its artwork here, keeping this target inside the row.
                            let slot = row.with_min_x(row.right() - height);
                            let close = ui.put(
                                slot,
                                egui::Button::new("").frame(false).min_size(slot.size()),
                            );
                            close.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    close.enabled(),
                                    t(help),
                                )
                            });
                            let color = if close.hovered() {
                                chrome::FOREGROUND
                            } else {
                                chrome::MUTED
                            };
                            crate::fluent::paint(ui, slot, crate::fluent::Kind::TabDismiss, color);
                            if close.help_text(t(help)).clicked() {
                                if let Some(action) = action {
                                    actions.push(UiAction::Update(action));
                                } else {
                                    close_panel = true;
                                }
                            }
                        }
                    })
                    .response
                    .rect;
                if !media.expand(1.0).contains_rect(rect) {
                    ctx.request_discard("update notice grew beyond its anchor");
                }
                if progress.is_some() || busy {
                    let density = ctx.pixels_per_point();
                    let bottom = (rect.bottom() * density).round() / density;
                    let track = rect
                        .shrink2(egui::vec2(f32::from(chrome::RADIUS_SM), 0.0))
                        .with_max_y(bottom)
                        .with_min_y(bottom - 1.0 / density);
                    let description = progress.map_or_else(
                        || message.clone(),
                        |(version, _)| format!("{message} ({version})"),
                    );
                    crate::export_progress::accessibility(
                        ui,
                        track,
                        "panel-update-progress",
                        t(Text::NativeUpdateTitle),
                        &description,
                        progress.map(|(_, fraction)| fraction),
                    );
                    let fill = if let Some((_, fraction)) = progress {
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
            });
        if close_panel {
            self.update_panel = None;
        }
    }
}
