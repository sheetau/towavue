#![warn(missing_docs)]

//! `egui-directx11`: a Direct3D11 renderer for [`egui`](https://crates.io/crates/egui).
//!
//! This crate aims to provide a *minimal* set of features and APIs to render
//! outputs from `egui` using Direct3D11. We assume you to be familiar with
//! developing graphics applications using Direct3D11, and if not, this crate is
//! not likely useful for you. Besides, this crate cares only about rendering
//! outputs from `egui`, so it is all *your* responsibility to handle things
//! like setting up the window and event loop, creating the device and swap
//! chain, etc.
//!
//! This crate is built upon the *official* Rust bindings of Direct3D11 and DXGI
//! APIs from the [`windows`](https://crates.io/crates/windows) crate [maintained by
//! Microsoft](https://github.com/microsoft/windows-rs). Using this crate with
//! other Direct3D11 bindings is not recommended and may result in unexpected
//! behavior.
//!
//! To get started, you can check the [`Renderer`] struct provided by this
//! crate. You can also take a look at the [example](https://github.com/Nekomaru-PKU/egui-directx11/blob/main/examples/main.rs), which demonstrates all you need to do to set up a minimal application
//! with Direct3D11 and `egui`. This example uses `winit` for window management
//! and event handling, while native Win32 APIs should also work well.

mod texture;
use texture::TexturePool;

use std::{collections::HashMap, mem};

const fn zeroed<T>() -> T {
    unsafe { mem::zeroed() }
}

use egui::{
    ClippedPrimitive, Pos2,
    epaint::{ClippedShape, Primitive, Vertex, textures::TexturesDelta},
};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*};
use windows::core::BOOL;
use windows::core::{Interface, Result};

/// The core of this crate. You can set up a renderer via [`Renderer::new`]
/// and render the output from `egui` with [`Renderer::render`].
pub struct Renderer {
    device: ID3D11Device,
    input_layout: ID3D11InputLayout,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    minification_shader: ID3D11PixelShader,
    color_shader: ID3D11PixelShader,
    rasterizer_state: ID3D11RasterizerState,
    sampler_state: ID3D11SamplerState,
    texture_samplers: HashMap<egui::TextureOptions, ID3D11SamplerState>,
    blend_state: ID3D11BlendState,
    invert_blend_state: ID3D11BlendState,

    texture_pool: TexturePool,
}

/// A paint-callback payload for premultiplied white geometry that inverts destination RGB.
/// Vertex alpha interpolates between the original and inverted destination.
/// The mesh uses the normal texture pool, clipping and draw order; alpha is preserved.
#[derive(Clone)]
pub struct InvertMesh(pub egui::epaint::Mesh);

/// Draw meshes tagged with the lookup texture ID using the resident source image.
pub fn set_color_preview(ctx: &egui::Context, lookup: egui::TextureId, source: egui::TextureId) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("dx11-color-preview"), (lookup, source)));
}

/// Part of [`egui::FullOutput`] that is consumed by [`Renderer::render`].
///
/// Call to [`egui::Context::run`] or [`egui::Context::end_frame`] yields a
/// [`egui::FullOutput`]. The platform integration (for example `egui_winit`)
/// consumes [`egui::FullOutput::platform_output`] and
/// [`egui::FullOutput::viewport_output`], and the renderer consumes the rest.
///
/// To conveniently split a [`egui::FullOutput`] into a [`RendererOutput`] and
/// outputs for the platform integration, use [`split_output`].
#[allow(missing_docs)]
pub struct RendererOutput {
    pub textures_delta: TexturesDelta,
    pub shapes: Vec<ClippedShape>,
    pub pixels_per_point: f32,
}

/// Convenience method to split a [`egui::FullOutput`] into the
/// [`RendererOutput`] part and other parts for platform integration.
///
/// The returned tuple should be destructured as:
/// ```ignore
/// let (renderer_output, platform_output, viewport_output) =
///     egui_directx11::split_output(full_output);
/// ```
pub fn split_output(
    full_output: egui::FullOutput,
) -> (
    RendererOutput,
    egui::PlatformOutput,
    egui::OrderedViewportIdMap<egui::ViewportOutput>,
) {
    (
        RendererOutput {
            textures_delta: full_output.textures_delta,
            shapes: full_output.shapes,
            pixels_per_point: full_output.pixels_per_point,
        },
        full_output.platform_output,
        full_output.viewport_output,
    )
}

#[repr(C)]
struct VertexData {
    pos: Pos2,
    uv: Pos2,
    color: [f32; 4],
}

#[cfg(test)]
fn compile_shader(entry: windows::core::PCSTR, target: windows::core::PCSTR) -> Result<Vec<u8>> {
    compile_shader_source(include_bytes!("../shaders/egui.hlsl"), entry, target)
}

#[cfg(test)]
fn compile_shader_source(
    source: &[u8],
    entry: windows::core::PCSTR,
    target: windows::core::PCSTR,
) -> Result<Vec<u8>> {
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    let mut bytecode = None;
    // Borrowed source and entry/target strings remain valid during compilation.
    // The owned blob stays alive while its bytes are copied; no pointer escapes.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            windows::core::PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            entry,
            target,
            windows::Win32::Graphics::Direct3D::Fxc::D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut bytecode,
            None,
        )?;
        let bytecode = bytecode.expect("successful shader compilation");
        Ok(std::slice::from_raw_parts(
            bytecode.GetBufferPointer().cast::<u8>(),
            bytecode.GetBufferSize(),
        )
        .to_vec())
    }
}

fn sampler_description(options: egui::TextureOptions) -> D3D11_SAMPLER_DESC {
    use egui::{
        TextureFilter::{Linear, Nearest},
        TextureWrapMode,
    };
    let filter = match (
        options.minification,
        options.magnification,
        options.mipmap_mode == Some(Linear),
    ) {
        (Nearest, Nearest, false) => D3D11_FILTER_MIN_MAG_MIP_POINT,
        (Nearest, Linear, false) => D3D11_FILTER_MIN_POINT_MAG_LINEAR_MIP_POINT,
        (Linear, Nearest, false) => D3D11_FILTER_MIN_LINEAR_MAG_MIP_POINT,
        (Linear, Linear, false) => D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
        (Nearest, Nearest, true) => D3D11_FILTER_MIN_MAG_POINT_MIP_LINEAR,
        (Nearest, Linear, true) => D3D11_FILTER_MIN_POINT_MAG_MIP_LINEAR,
        (Linear, Nearest, true) => D3D11_FILTER_MIN_LINEAR_MAG_POINT_MIP_LINEAR,
        (Linear, Linear, true) => D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    };
    let address = match options.wrap_mode {
        TextureWrapMode::ClampToEdge => D3D11_TEXTURE_ADDRESS_CLAMP,
        TextureWrapMode::Repeat => D3D11_TEXTURE_ADDRESS_WRAP,
        TextureWrapMode::MirroredRepeat => D3D11_TEXTURE_ADDRESS_MIRROR,
    };
    // Unrequested mips and user-owned views remain clamped to their base level.
    D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: address,
        AddressV: address,
        AddressW: address,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        MaxLOD: if options.mipmap_mode.is_some() {
            f32::MAX
        } else {
            0.0
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod resize_tests;

#[cfg(test)]
mod sampling_tests {
    use super::*;

    #[test]
    fn built_egui_shaders_match_runtime_compilation() -> Result<()> {
        for (entry, target, expected) in [
            (
                windows::core::s!("vs_egui"),
                windows::core::s!("vs_5_0"),
                include_bytes!(concat!(env!("OUT_DIR"), "/egui-vertex.cso")).as_slice(),
            ),
            (
                windows::core::s!("ps_egui"),
                windows::core::s!("ps_5_0"),
                include_bytes!(concat!(env!("OUT_DIR"), "/egui-pixel.cso")).as_slice(),
            ),
            (
                windows::core::s!("ps_color_preview"),
                windows::core::s!("ps_5_0"),
                include_bytes!(concat!(env!("OUT_DIR"), "/color-preview.cso")).as_slice(),
            ),
            (
                windows::core::s!("ps_egui_minification"),
                windows::core::s!("ps_5_0"),
                include_bytes!(concat!(env!("OUT_DIR"), "/egui-minification.cso")).as_slice(),
            ),
        ] {
            assert_eq!(compile_shader(entry, target)?, expected);
        }
        Ok(())
    }

    #[test]
    fn warp_draws_per_texture_filters_and_updates_partial_options() -> Result<()> {
        draw_filters_and_inversion(D3D_DRIVER_TYPE_WARP)
    }

    #[test]
    fn hardware_draws_filters_and_inverts_the_existing_target() -> Result<()> {
        draw_filters_and_inversion(D3D_DRIVER_TYPE_HARDWARE)
    }

    fn draw_filters_and_inversion(driver: D3D_DRIVER_TYPE) -> Result<()> {
        let mut device = None;
        let mut immediate = None;
        // Each test owns an offscreen device/context, without an HWND or any
        // references to application or desktop surfaces.
        let created = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut immediate),
            )
        };
        if let Err(error) = created {
            if driver == D3D_DRIVER_TYPE_HARDWARE {
                eprintln!("SKIP hardware UI readback: device unavailable: {error}");
                return Ok(());
            }
            return Err(error);
        }
        let device = device.unwrap();
        let immediate = immediate.unwrap();
        let mut target = None;
        let mut staging = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 16,
            Height: 4,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as _,
            ..Default::default()
        };
        let mut view = None;
        // All returned resources are retained on this thread until readback ends.
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut target))?;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                    ..desc
                },
                None,
                Some(&mut staging),
            )?;
            device.CreateRenderTargetView(target.as_ref().unwrap(), None, Some(&mut view))?;
        }
        let target = target.unwrap();
        let staging = staging.unwrap();
        let view = view.unwrap();
        let mut renderer = Renderer::new(&device)?;
        let context = egui::Context::default();
        let pixels = egui::ColorImage::new([2, 1], vec![egui::Color32::RED, egui::Color32::BLUE]);
        let mut smooth =
            context.load_texture("smooth", pixels.clone(), egui::TextureOptions::NEAREST);
        smooth.set_partial(
            [0, 0],
            egui::ColorImage::new([0, 0], Vec::new()),
            egui::TextureOptions::LINEAR,
        );
        let nearest =
            context.load_texture("nearest", pixels.clone(), egui::TextureOptions::NEAREST);
        let mut original_srv = None;
        let mut linear_row = None;
        for (step, options) in [
            egui::TextureOptions::LINEAR,
            egui::TextureOptions::NEAREST,
            egui::TextureOptions::LINEAR,
            egui::TextureOptions::NEAREST,
        ]
        .into_iter()
        .enumerate()
        {
            if step == 1 {
                smooth.set_partial([0, 0], pixels.clone(), egui::TextureOptions::NEAREST);
            } else if step > 1 {
                smooth.set_partial([0, 0], egui::ColorImage::new([0, 0], Vec::new()), options);
            }
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(16.0, 4.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let painter = ui.ctx().layer_painter(egui::LayerId::background());
                    for (texture, x) in [(smooth.id(), 0.0), (nearest.id(), 8.0)] {
                        painter.image(
                            texture,
                            egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(8.0, 4.0)),
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    }
                },
            );
            // The target and context are exclusively owned for this clear/draw/copy.
            unsafe {
                immediate.ClearRenderTargetView(&view, &[0.0; 4]);
            }
            renderer.render(&immediate, &view, &context, split_output(output).0)?;
            let srv = renderer.texture_pool.get_srv(smooth.id());
            assert!(srv.is_some());
            if step == 0 {
                original_srv = srv;
            } else {
                assert_eq!(
                    srv, original_srv,
                    "sampling changes retain the native resource"
                );
            }
            assert_eq!(smooth.size(), [2, 1]);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            let mut row = [0u8; 64];
            // Map waits for the copy. Read exactly one row using the reported pitch;
            // copy to owned bytes before Unmap, and never expose the mapped pointer.
            unsafe {
                immediate.CopyResource(&staging, &target);
                immediate.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                std::ptr::copy_nonoverlapping(
                    mapped.pData.cast::<u8>().add(mapped.RowPitch as usize * 2),
                    row.as_mut_ptr(),
                    row.len(),
                );
                immediate.Unmap(&staging, 0);
            }
            for x in 8..16 {
                assert_eq!(
                    &row[x * 4..x * 4 + 4],
                    if x < 12 {
                        &[255, 0, 0, 255]
                    } else {
                        &[0, 0, 255, 255]
                    }
                );
            }
            if options == egui::TextureOptions::NEAREST {
                assert_eq!(&row[..32], &row[32..]);
            } else {
                assert!(
                    row[3 * 4] > 0 && row[3 * 4 + 2] > 0,
                    "linear edge must interpolate"
                );
                if let Some(original) = linear_row {
                    assert_eq!(row, original, "returning to linear preserves all pixels");
                } else {
                    linear_row = Some(row);
                }
            }
        }
        assert_eq!(renderer.texture_samplers.len(), 2);
        let mut white = Some(context.load_texture(
            "invert white",
            egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
            egui::TextureOptions::NEAREST,
        ));
        let mut white_id = white.as_ref().unwrap().id();
        let callback = |rect, alpha| {
            let mut mesh = egui::epaint::Mesh::default();
            mesh.add_colored_rect(rect, egui::Color32::from_white_alpha(alpha));
            egui::Shape::Callback(egui::PaintCallback {
                rect,
                callback: std::sync::Arc::new(InvertMesh(mesh)),
            })
        };
        for alpha in [0, 51, 255, 255] {
            let newly_created = white.is_none();
            if newly_created {
                white = Some(context.load_texture(
                    "same-frame white",
                    egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
                    egui::TextureOptions::NEAREST,
                ));
                white_id = white.as_ref().unwrap().id();
            }
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_max(
                        egui::Pos2::ZERO,
                        egui::pos2(16.0, 4.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    // Populate the normal font atlas without painting text; outline
                    // callbacks sample its white texel exactly like runtime geometry.
                    let _ = ui.painter().layout_no_wrap(
                        "atlas".into(),
                        egui::FontId::proportional(12.0),
                        egui::Color32::WHITE,
                    );
                    let painter = ui.painter().with_clip_rect(egui::Rect::from_min_max(
                        egui::pos2(4.0, 0.0),
                        egui::pos2(12.0, 4.0),
                    ));
                    painter.add(callback(
                        egui::Rect::from_min_max(egui::pos2(2.0, 1.0), egui::pos2(14.0, 3.0)),
                        alpha,
                    ));
                    painter.add(callback(
                        egui::Rect::from_min_max(egui::pos2(6.0, 1.0), egui::pos2(8.0, 3.0)),
                        alpha,
                    ));
                    let mut normal = egui::epaint::Mesh::with_texture(white_id);
                    normal.add_rect_with_uv(
                        egui::Rect::from_min_max(egui::pos2(8.0, 1.0), egui::pos2(10.0, 3.0)),
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        egui::Color32::GREEN,
                    );
                    painter.add(normal);
                    if alpha == 255 {
                        // The last handle may disappear after its mesh is queued.
                        // Its free delta applies after this frame's paint, not before.
                        white.take();
                    }
                },
            );
            // The test owns this target and immediate context; no window or shared
            // surface is touched. Copy/Map synchronize GPU completion before reading.
            unsafe {
                immediate.ClearRenderTargetView(
                    &view,
                    &[17.0 / 255.0, 83.0 / 255.0, 149.0 / 255.0, 128.0 / 255.0],
                );
            }
            if alpha == 255 {
                assert!(output.textures_delta.free.contains(&white_id));
                assert_eq!(
                    output
                        .textures_delta
                        .set
                        .iter()
                        .any(|(id, _)| *id == white_id),
                    newly_created,
                );
            }
            renderer.render(&immediate, &view, &context, split_output(output).0)?;
            if alpha == 255 {
                assert!(renderer.texture_pool.get_srv(white_id).is_none());
            }
            let mut pixels = Vec::new();
            // Mapping borrows the staging allocation only until Unmap on this thread;
            // copy each valid row while mapped and retain no pointer afterwards.
            unsafe {
                immediate.CopyResource(&staging, &target);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                immediate.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                for y in 0..4 {
                    pixels.extend_from_slice(std::slice::from_raw_parts(
                        mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                        16 * 4,
                    ));
                }
                immediate.Unmap(&staging, 0);
            }
            for y in 0..4 {
                for x in 0..16 {
                    let blend = |destination: [u8; 4]| {
                        let opacity = f64::from(alpha) / 255.0;
                        let mut result = destination;
                        for channel in &mut result[..3] {
                            *channel = (f64::from(255 - *channel) * opacity
                                + f64::from(*channel) * (1.0 - opacity))
                                .round() as u8;
                        }
                        result
                    };
                    let original = [17, 83, 149, 128];
                    let expected = if (1..3).contains(&y) && (8..10).contains(&x) {
                        [0, 255, 0, 255]
                    } else if (1..3).contains(&y) && ((4..6).contains(&x) || (10..12).contains(&x))
                    {
                        blend(original)
                    } else if (1..3).contains(&y) && (6..8).contains(&x) {
                        blend(blend(original))
                    } else {
                        original
                    };
                    assert_eq!(
                        &pixels[(y * 16 + x) * 4..(y * 16 + x + 1) * 4],
                        &expected,
                        "inversion/clip/order/alpha {alpha} at {x},{y}"
                    );
                }
            }
        }
        for (texture, fail_upload) in [(smooth, false), (nearest, true)] {
            let id = texture.id();
            assert!(renderer.texture_pool.get_srv(id).is_some());
            drop(texture);
            let mut delta = context.tex_manager().write().take_delta();
            assert!(delta.free.contains(&id));
            if fail_upload {
                delta.set.push((
                    egui::TextureId::Managed(u64::MAX),
                    egui::epaint::ImageDelta::full(
                        egui::ColorImage::new([0, 0], Vec::new()),
                        egui::TextureOptions::LINEAR,
                    ),
                ));
            }
            let result = renderer.render(
                &immediate,
                &view,
                &context,
                RendererOutput {
                    textures_delta: delta,
                    shapes: Vec::new(),
                    pixels_per_point: 1.0,
                },
            );
            assert_eq!(result.is_err(), fail_upload);
            assert!(
                renderer.texture_pool.get_srv(id).is_none(),
                "empty/failed paint still retires textures"
            );
        }
        eprintln!(
            "PASS UI readback: driver={driver:?}, atlas-white 0/20/100% inversion, alpha, clip and draw order"
        );
        Ok(())
    }
}

struct MeshData {
    invert: bool,
    vtx: Vec<VertexData>,
    idx: Vec<u32>,
    tex: egui::TextureId,
    clip_rect: egui::Rect,
}

impl Renderer {
    /// Create a [`Renderer`] using the provided Direct3D11 device. The
    /// [`Renderer`] holds various Direct3D11 resources and states derived
    /// from the device.
    ///
    /// If any Direct3D resource creation fails, this function will return an
    /// error. You can create the Direct3D11 device with debug layer enabled
    /// to find out details on the error.
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_blob = include_bytes!(concat!(env!("OUT_DIR"), "/egui-vertex.cso")).as_slice();
        let ps_blob = include_bytes!(concat!(env!("OUT_DIR"), "/egui-pixel.cso")).as_slice();
        let mut input_layout = None;
        let mut vertex_shader = None;
        let mut pixel_shader = None;
        let mut minification_shader = None;
        let mut color_shader = None;
        let mut rasterizer_state = None;
        let mut sampler_state = None;
        let mut blend_state = None;
        let mut invert_blend_state = None;
        let mut invert_description = Self::BLEND_DESC;
        invert_description.RenderTarget[0].SrcBlend = D3D11_BLEND_INV_DEST_COLOR;
        invert_description.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
        invert_description.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ZERO;
        invert_description.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_ONE;
        // State descriptions remain alive during creation; both blend states are
        // owned by this renderer and only bound on its serialized device context.
        unsafe {
            device.CreateInputLayout(
                &Self::INPUT_ELEMENTS_DESC,
                vs_blob,
                Some(&mut input_layout),
            )?;
            device.CreateVertexShader(vs_blob, None, Some(&mut vertex_shader))?;
            device.CreatePixelShader(ps_blob, None, Some(&mut pixel_shader))?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/egui-minification.cso")),
                None,
                Some(&mut minification_shader),
            )?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/color-preview.cso")),
                None,
                Some(&mut color_shader),
            )?;
            device.CreateRasterizerState(&Self::RASTERIZER_DESC, Some(&mut rasterizer_state))?;
            device.CreateSamplerState(&Self::SAMPLER_DESC, Some(&mut sampler_state))?;
            device.CreateBlendState(&Self::BLEND_DESC, Some(&mut blend_state))?;
            device.CreateBlendState(&invert_description, Some(&mut invert_blend_state))?;
        };
        Ok(Self {
            device: device.clone(),
            input_layout: input_layout.unwrap(),
            vertex_shader: vertex_shader.unwrap(),
            pixel_shader: pixel_shader.unwrap(),
            color_shader: color_shader.expect("successful color shader creation"),
            minification_shader: minification_shader
                .expect("successful minification shader creation"),
            rasterizer_state: rasterizer_state.unwrap(),
            sampler_state: sampler_state.unwrap(),
            texture_samplers: HashMap::new(),
            blend_state: blend_state.unwrap(),
            invert_blend_state: invert_blend_state.expect("successful invert state creation"),
            texture_pool: TexturePool::new(device),
        })
    }

    /// Register a user-provided `ID3D11ShaderResourceView` and get a [`egui::TextureId`] for it.
    ///
    /// This allows you to use your own DirectX11 textures within egui. The returned
    /// [`egui::TextureId`] can be used with [`egui::Image`], [`egui::ImageButton`], or
    /// any other egui widget that accepts a texture ID.
    ///
    /// The texture will remain registered until you call [`Renderer::unregister_user_texture`]
    /// or the [`Renderer`] is dropped.
    ///
    /// # Example
    ///
    /// ```ignore
    /// // Assuming you have a ID3D11ShaderResourceView
    /// let texture_id = renderer.register_user_texture(my_srv);
    ///
    /// // Use it in egui
    /// ui.image(egui::ImageSource::Texture(egui::load::SizedTexture::new(
    ///     texture_id,
    ///     egui::vec2(256.0, 256.0),
    /// )));
    /// ```
    pub fn register_user_texture(&mut self, srv: ID3D11ShaderResourceView) -> egui::TextureId {
        self.texture_pool.register_user_texture(srv)
    }

    /// Unregister a user texture by its [`egui::TextureId`].
    ///
    /// Returns `true` if the texture was found and removed, `false` otherwise.
    /// Note that this only works for user-registered textures, not textures
    /// managed by egui itself.
    pub fn unregister_user_texture(&mut self, tid: egui::TextureId) -> bool {
        self.texture_pool.unregister_user_texture(tid)
    }

    /// Render the output of `egui` to the provided `render_target`.
    ///
    /// As `egui` requires color blending in gamma space, **the provided
    /// `render_target` MUST be in the gamma color space and viewed as
    /// non-sRGB-aware** (i.e. do NOT use `_SRGB` format in the texture and
    /// the view).
    ///
    /// If you have to render to a render target in linear color space or
    /// one that is sRGB-aware, you must create an intermediate render target
    /// in gamma color space and perform a blit operation afterwards.
    ///
    /// The `scale_factor` should be the scale factor of your window and not
    /// confused with [`egui::Context::zoom_factor`]. If you are using `winit`,
    /// the `scale_factor` can be aquired using `Window::scale_factor`.
    ///
    /// ## Error Handling
    ///
    /// If any Direct3D resource creation fails, this function will return an
    /// error. In this case you may have a incomplete or incorrect rendering
    /// result. You can create the Direct3D11 device with debug layer
    /// enabled to find out details on the error.
    /// If the device has been lost, you should drop the [`Renderer`] and create
    /// a new one.
    ///
    /// ## Pipeline State Management
    ///
    /// This function sets up its own Direct3D11 pipeline state for rendering on
    /// the provided device context. It assumes that the hull shader, domain
    /// shader and geometry shader stages are not active on the provided device
    /// context without any further checks. It is all *your* responsibility to
    /// backup the current pipeline state and restore it afterwards if your
    /// rendering pipeline depends on it.
    ///
    /// Particularly, it overrides:
    /// + The input layout, vertex buffer, index buffer and primitive topology
    ///   in the input assembly stage;
    /// + The current shader in the vertex shader stage;
    /// + The viewport and rasterizer state in the rasterizer stage;
    /// + The current shader, shader resource slot 0 and sampler slot 0 in the
    ///   pixel shader stage;
    /// + The render target(s) and blend state in the output merger stage;
    pub fn render(
        &mut self,
        device_context: &ID3D11DeviceContext,
        render_target: &ID3D11RenderTargetView,
        egui_ctx: &egui::Context,
        mut egui_output: RendererOutput,
    ) -> Result<()> {
        // Meshes may still use textures whose last handle was dropped this frame.
        // Honor egui's after-paint free contract, including empty and failed draws.
        let free = std::mem::take(&mut egui_output.textures_delta.free);
        let result = self.render_inner(device_context, render_target, egui_ctx, egui_output);
        self.texture_pool.free_managed_textures(free);
        result
    }

    fn render_inner(
        &mut self,
        device_context: &ID3D11DeviceContext,
        render_target: &ID3D11RenderTargetView,
        egui_ctx: &egui::Context,
        egui_output: RendererOutput,
    ) -> Result<()> {
        self.texture_pool
            .update(device_context, egui_output.textures_delta)?;

        if egui_output.shapes.is_empty() {
            return Ok(());
        }

        let frame_size = Self::get_render_target_size(render_target)?;
        let frame_size_scaled = (
            frame_size.0 as f32 / egui_output.pixels_per_point,
            frame_size.1 as f32 / egui_output.pixels_per_point,
        );
        let zoom_factor = egui_ctx.zoom_factor();

        let primitives = egui_ctx.tessellate(egui_output.shapes, egui_output.pixels_per_point);
        let preview = egui_ctx.data(|data| {
            data.get_temp::<(egui::TextureId, egui::TextureId)>(egui::Id::new("dx11-color-preview"))
        });
        let source_for = |id| {
            preview
                .filter(|(lookup, _)| *lookup == id)
                .map(|(_, source)| source)
        };
        for primitive in &primitives {
            let mesh = match &primitive.primitive {
                Primitive::Mesh(mesh) => Some(mesh),
                Primitive::Callback(callback) => callback
                    .callback
                    .downcast_ref::<InvertMesh>()
                    .map(|payload| &payload.0),
            };
            if let Some(mesh) = mesh.filter(|mesh| !mesh.indices.is_empty()) {
                self.texture_pool.prepare_for_draw(
                    device_context,
                    source_for(mesh.texture_id).unwrap_or(mesh.texture_id),
                )?;
            }
        }
        self.setup(device_context, render_target, frame_size);
        let meshes = primitives
            .into_iter()
            .filter_map(
                |ClippedPrimitive {
                     primitive,
                     clip_rect,
                 }| match primitive {
                    Primitive::Mesh(mesh) => Some((mesh, clip_rect, false)),
                    Primitive::Callback(callback) if callback.callback.is::<InvertMesh>() => {
                        let mesh = &callback
                            .callback
                            .downcast_ref::<InvertMesh>()
                            .expect("invert payload")
                            .0;
                        Some((mesh.clone(), clip_rect, true))
                    }
                    Primitive::Callback(..) => {
                        log::warn!("unrecognized paint callback ignored.");
                        None
                    }
                },
            )
            .filter_map(|(mesh, clip_rect, invert)| {
                if mesh.indices.is_empty() {
                    return None;
                }
                if mesh.indices.len() % 3 != 0 {
                    log::warn!(concat!(
                        "egui wants to draw a incomplete triangle. ",
                        "this request will be ignored."
                    ));
                    return None;
                }
                Some(MeshData {
                    invert,
                    vtx: mesh
                        .vertices
                        .into_iter()
                        .map(|Vertex { pos, uv, color }| VertexData {
                            pos: Pos2::new(
                                pos.x * zoom_factor / frame_size_scaled.0 * 2.0 - 1.0,
                                1.0 - pos.y * zoom_factor / frame_size_scaled.1 * 2.0,
                            ),
                            uv,
                            color: [
                                color[0] as f32 / 255.0,
                                color[1] as f32 / 255.0,
                                color[2] as f32 / 255.0,
                                color[3] as f32 / 255.0,
                            ],
                        })
                        .collect(),
                    idx: mesh.indices,
                    tex: mesh.texture_id,
                    clip_rect: clip_rect * egui_output.pixels_per_point * zoom_factor,
                })
            });
        let mut bound = &self.pixel_shader;
        for mut mesh in meshes {
            let lookup =
                source_for(mesh.tex).map(|source| std::mem::replace(&mut mesh.tex, source));
            let options = self.texture_pool.options(mesh.tex);
            let sampler = match self.texture_samplers.entry(options) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let mut sampler = None;
                    // The description is stack-owned for this call. The returned COM
                    // reference is retained by this renderer on its device thread.
                    unsafe {
                        self.device.CreateSamplerState(
                            &sampler_description(options),
                            Some(&mut sampler),
                        )?;
                    }
                    entry.insert(sampler.expect("successful sampler creation"))
                }
            };
            // The context and sampler belong to the same device; the sampler remains
            // owned throughout this draw, with immediate-context calls serialized.
            unsafe {
                let shader = if let Some(lookup) = lookup {
                    device_context
                        .PSSetShaderResources(1, Some(&[self.texture_pool.get_srv(lookup)]));
                    &self.color_shader
                } else if options.mipmap_mode.is_some() {
                    &self.minification_shader
                } else {
                    &self.pixel_shader
                };
                if shader != bound {
                    if bound == &self.color_shader && lookup.is_none() {
                        device_context.PSSetShaderResources(1, Some(&[None]));
                    }
                    device_context.PSSetShader(shader, None);
                    bound = shader;
                }
                device_context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                device_context.OMSetBlendState(
                    if mesh.invert {
                        &self.invert_blend_state
                    } else {
                        &self.blend_state
                    },
                    None,
                    u32::MAX,
                );
            }
            Self::draw_mesh(&self.device, device_context, &self.texture_pool, mesh)?;
        }
        if bound == &self.color_shader {
            // Release the lookup view even when the adjusted image is the final mesh.
            unsafe { device_context.PSSetShaderResources(1, Some(&[None])) };
        }
        Ok(())
    }

    #[cfg(feature = "render-verification")]
    /// Return managed texture IDs and logical dimensions without retaining native resources.
    pub fn verification_managed_textures(&self) -> Vec<(egui::TextureId, [usize; 2])> {
        self.texture_pool.verification_managed_textures()
    }

    #[cfg(feature = "render-verification")]
    /// Calling-thread cumulative creation/source-release/pool-update wall times; nested, not additive.
    pub fn verification_upload_times(&self) -> [std::time::Duration; 3] {
        self.texture_pool.verification_upload_times()
    }

    /// Logical managed RGBA texel bytes including allocated mip levels, not driver allocation size.
    #[cfg(feature = "render-verification")]
    pub fn verification_managed_texel_bytes(&self) -> u64 {
        self.texture_pool.verification_managed_texel_bytes()
    }

    fn setup(
        &mut self,
        ctx: &ID3D11DeviceContext,
        render_target: &ID3D11RenderTargetView,
        frame_size: (u32, u32),
    ) {
        unsafe {
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(&self.input_layout);
            ctx.VSSetShader(&self.vertex_shader, None);
            ctx.PSSetShader(&self.pixel_shader, None);
            ctx.RSSetState(&self.rasterizer_state);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.,
                TopLeftY: 0.,
                Width: frame_size.0 as _,
                Height: frame_size.1 as _,
                MinDepth: 0.,
                MaxDepth: 1.,
            }]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler_state.clone())]));
            ctx.OMSetRenderTargets(Some(&[Some(render_target.clone())]), None);
            ctx.OMSetBlendState(&self.blend_state, Some(&[0.; 4]), u32::MAX);
        }
    }

    fn draw_mesh(
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
        texture_pool: &TexturePool,
        mesh: MeshData,
    ) -> Result<()> {
        let vb = Self::create_index_buffer(device, &mesh.idx)?;
        let ib = Self::create_vertex_buffer(device, &mesh.vtx)?;
        unsafe {
            device_context.IASetVertexBuffers(
                0,
                1,
                Some(&Some(ib)),
                Some(&(mem::size_of::<VertexData>() as _)),
                Some(&0),
            );
            device_context.IASetIndexBuffer(&vb, DXGI_FORMAT_R32_UINT, 0);
            device_context.RSSetScissorRects(Some(&[RECT {
                left: mesh.clip_rect.left() as _,
                top: mesh.clip_rect.top() as _,
                right: mesh.clip_rect.right() as _,
                bottom: mesh.clip_rect.bottom() as _,
            }]));
        }
        if let Some(srv) = texture_pool.get_srv(mesh.tex) {
            unsafe { device_context.PSSetShaderResources(0, Some(&[Some(srv)])) };
        } else {
            log::warn!(
                concat!(
                    "egui wants to sample a non-existing texture {:?}.",
                    "this request will be ignored."
                ),
                mesh.tex
            );
        };
        unsafe { device_context.DrawIndexed(mesh.idx.len() as _, 0, 0) };
        Ok(())
    }
}

impl Renderer {
    const INPUT_ELEMENTS_DESC: [D3D11_INPUT_ELEMENT_DESC; 3] = [
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::s!("POSITION"),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::s!("TEXCOORD"),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: D3D11_APPEND_ALIGNED_ELEMENT,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::s!("COLOR"),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: D3D11_APPEND_ALIGNED_ELEMENT,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];

    const RASTERIZER_DESC: D3D11_RASTERIZER_DESC = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        FrontCounterClockwise: BOOL(0),
        DepthBias: 0,
        DepthBiasClamp: 0.,
        SlopeScaledDepthBias: 0.,
        DepthClipEnable: BOOL(0),
        ScissorEnable: BOOL(1),
        MultisampleEnable: BOOL(0),
        AntialiasedLineEnable: BOOL(0),
    };

    const SAMPLER_DESC: D3D11_SAMPLER_DESC = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_BORDER,
        AddressV: D3D11_TEXTURE_ADDRESS_BORDER,
        AddressW: D3D11_TEXTURE_ADDRESS_BORDER,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        BorderColor: [1., 1., 1., 1.],
        ..zeroed()
    };

    const BLEND_DESC: D3D11_BLEND_DESC = D3D11_BLEND_DESC {
        RenderTarget: [
            D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: BOOL(1),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as _,
            },
            zeroed(),
            zeroed(),
            zeroed(),
            zeroed(),
            zeroed(),
            zeroed(),
            zeroed(),
        ],
        ..zeroed()
    };
}

impl Renderer {
    fn create_vertex_buffer(device: &ID3D11Device, data: &[VertexData]) -> Result<ID3D11Buffer> {
        let mut vertex_buffer = None;
        unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: mem::size_of_val(data) as _,
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as _,
                    ..D3D11_BUFFER_DESC::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: data.as_ptr() as _,
                    ..D3D11_SUBRESOURCE_DATA::default()
                }),
                Some(&mut vertex_buffer),
            )
        }?;
        Ok(vertex_buffer.unwrap())
    }

    fn create_index_buffer(device: &ID3D11Device, data: &[u32]) -> Result<ID3D11Buffer> {
        let mut index_buffer = None;
        unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: mem::size_of_val(data) as _,
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_INDEX_BUFFER.0 as _,
                    ..D3D11_BUFFER_DESC::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: data.as_ptr() as _,
                    ..D3D11_SUBRESOURCE_DATA::default()
                }),
                Some(&mut index_buffer),
            )
        }?;
        Ok(index_buffer.unwrap())
    }

    fn get_render_target_size(rtv: &ID3D11RenderTargetView) -> Result<(u32, u32)> {
        let tex = unsafe { rtv.GetResource() }?.cast::<ID3D11Texture2D>()?;
        let mut desc = zeroed();
        unsafe { tex.GetDesc(&mut desc) };
        Ok((desc.Width, desc.Height))
    }
}
