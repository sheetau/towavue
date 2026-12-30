//! Fade an edge bar after flattening its overlapping paints. Only animated
//! bars need a strip target. Popups and hover cards stay on their own layers.
use super::*;
use egui::{LayerId, PaintCallback, Rect, Shape, TextureId, epaint::ClippedShape};
use egui_directx11::RendererOutput;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) enum Marker {
    Begin(f32),
    End,
}

/// The optional seek layer is an immediate sublayer of the status bar.
/// Keep its separate input ownership but include its paint in the same fade.
pub fn fade_bar(
    ui: &mut egui::Ui,
    bounds: Rect,
    seek: Option<LayerId>,
    paint: impl FnOnce(&mut egui::Ui),
) {
    let opacity = ui.opacity();
    if opacity >= 1. || !ui.is_visible() || !bounds.is_positive() {
        paint(ui);
        return;
    }
    ui.set_opacity(1.);
    let marker = |value: Marker| {
        Shape::Callback(PaintCallback {
            rect: bounds,
            callback: Arc::new(value),
        })
    };
    ui.painter().add(marker(Marker::Begin(opacity)));
    paint(ui);
    let last = seek
        .filter(|layer| {
            ui.ctx()
                .graphics(|g| g.get(*layer).is_some_and(|list| !list.is_empty()))
        })
        .unwrap_or(ui.layer_id());
    ui.ctx().layer_painter(last).add(marker(Marker::End));
    ui.set_opacity(opacity);
}

pub(super) struct Strip {
    size: [u32; 2],
    target: ID3D11RenderTargetView,
    texture: TextureId,
}

impl FrameRenderer {
    fn fade_strip(&mut self, index: usize, size: [u32; 2]) -> Result<&Strip, RenderError> {
        if self
            .fade_strips
            .get(index)
            .is_none_or(|strip| strip.size != size)
        {
            let device = &self.graphics_device.device;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size[0],
                Height: size[1],
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                ..Default::default()
            };
            let mut texture = None;
            let mut target = None;
            let mut source = None;
            // Both views retain the same single-sample, same-device texture.
            // The renderer owns the RTV and its texture pool owns the SRV.
            unsafe {
                device.CreateTexture2D(&desc, None, Some(&mut texture))?;
                let texture = texture.expect("created bar texture");
                device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
                device.CreateShaderResourceView(&texture, None, Some(&mut source))?;
            }
            let strip = Strip {
                size,
                target: target.expect("bar render target"),
                texture: self
                    .ui_renderer
                    .register_user_texture(source.expect("bar shader view")),
            };
            if let Some(old) = self.fade_strips.get_mut(index) {
                self.ui_renderer.unregister_user_texture(old.texture);
                *old = strip;
            } else {
                self.fade_strips.push(strip);
            }
        }
        Ok(&self.fade_strips[index])
    }

    pub(super) fn flatten_bars(
        &mut self,
        ctx: &egui::Context,
        output: &mut RendererOutput,
    ) -> Result<(), RenderError> {
        let mut offset = 0;
        let mut index = 0;
        while let Some((start, rect, opacity)) = output
            .shapes
            .iter()
            .enumerate()
            .skip(offset)
            .find_map(|(i, s)| {
                if let Shape::Callback(cb) = &s.shape
                    && let Some(Marker::Begin(a)) = cb.callback.downcast_ref()
                {
                    Some((i, cb.rect, *a))
                } else {
                    None
                }
            })
        {
            let Some(end)=output.shapes.iter().enumerate().skip(start+1).find_map(|(i,s)|{
                matches!(&s.shape,Shape::Callback(cb) if matches!(cb.callback.downcast_ref(),Some(Marker::End))).then_some(i)
            }) else {break};
            let ppp = ctx.zoom_factor() * output.pixels_per_point;
            let (width, height) = self.ensure_surface()?;
            let top = (rect.top() * ppp).floor().max(0.) as u32;
            let bottom = ((rect.bottom() * ppp).ceil() as u32).min(height);
            let mut shapes: Vec<_> = output.shapes.drain(start + 1..=end).collect();
            shapes.pop(); // matching end marker
            offset = start + 1;
            output.shapes[start].shape = Shape::Noop;
            if bottom <= top || width == 0 || shapes.is_empty() {
                continue;
            }
            let strip = self.fade_strip(index, [width, bottom - top])?;
            index += 1;
            let (target, texture) = (strip.target.clone(), strip.texture);
            let bounds = Rect::from_min_max(
                egui::pos2(0., top as f32 / ppp),
                egui::pos2(width as f32 / ppp, bottom as f32 / ppp),
            );
            let translate = egui::emath::TSTransform::from_translation(-bounds.min.to_vec2());
            for shape in &mut shapes {
                shape.transform(translate);
            }
            // A preceding frame can still have the strip bound as a shader input.
            // All writes precede sampling on the same serialized immediate context.
            unsafe {
                self.context.PSSetShaderResources(0, Some(&[None]));
                self.context.ClearRenderTargetView(&target, &[0.; 4]);
            }
            // Upload once before the first strip. Defer all frees to the final
            // back-buffer pass, including textures last used in this frame.
            self.ui_renderer.render(
                &self.context,
                &target,
                ctx,
                RendererOutput {
                    textures_delta: egui::TexturesDelta {
                        set: std::mem::take(&mut output.textures_delta.set),
                        free: Vec::new(),
                    },
                    shapes,
                    pixels_per_point: output.pixels_per_point,
                },
            )?;
            let mut mesh = egui::Mesh::with_texture(texture);
            mesh.add_rect_with_uv(
                bounds,
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::from_white_alpha((opacity * 255.).round() as u8),
            );
            output.shapes[start] = ClippedShape {
                clip_rect: bounds,
                shape: Shape::mesh(mesh),
            };
        }
        Ok(())
    }
}
