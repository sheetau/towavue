use std::mem::ManuallyDrop;

pub(crate) mod preroll_pacing;

pub(crate) mod startup;

mod composition;

#[cfg(feature = "render-verification")]
mod verification;
#[cfg(feature = "render-verification")]
pub use verification::{VerificationMemory, verification_thread_cpu_time};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use thiserror::Error;
use towavue_core::UnitPoint;
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_9_3, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_ALWAYS, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_SAMPLER_DESC,
    D3D11_SDK_VERSION, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VIEWPORT, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11CreateDevice, ID3D11Buffer, ID3D11DepthStencilView,
    ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout, ID3D11Multithread, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11Texture2D, ID3D11VertexShader,
    ID3D11VideoContext, ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor,
    ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorEnumerator1,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
    DXGI_COLOR_SPACE_YCBCR_STUDIO_GHLG_TOPLEFT_P2020, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_RATIONAL,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_RGBA, DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2,
    IDXGISwapChain,
};
use windows::core::{BOOL, Interface, PCSTR, s};

use crate::VideoFrame;
use crate::decode::{HardwareVideoFrame, VideoTransfer};

mod bar_fade;
#[path = "video_raster.rs"]
pub(crate) mod raster;
pub use bar_fade::fade_bar;

#[cfg(test)]
#[path = "shared_renderer_tests.rs"]
mod shared_renderer_tests;

/// Validates ordered video edits without allocating GPU resources or changing playback.
/// Returns final sample dimensions and pixel aspect; the limit is the renderer's device limit.
pub fn video_edit_geometry(
    source: (u32, u32),
    pixel_aspect: f32,
    orientation: crate::VideoOrientation,
    operations: &[towavue_core::EditOperation],
    max_texture_side: usize,
) -> Result<(u32, u32, f32), RenderError> {
    let plan = raster::Plan::new(
        source,
        pixel_aspect,
        orientation,
        operations,
        max_texture_side,
    )?;
    Ok((plan.size.0, plan.size.1, plan.pixel_aspect))
}

/// A failure while creating or using the shared D3D11 renderer.
#[derive(Clone, Debug, Error)]
pub enum RenderError {
    #[error("the window is not backed by a Win32 HWND")]
    UnsupportedWindow,
    #[error("the window handle is unavailable")]
    WindowHandle,
    #[error("D3D11 failed: {0}")]
    D3d11(#[from] windows::core::Error),
    #[error("the D3D11 device was removed: {0}")]
    DeviceRemoved(String),
    #[error("decoded video dimensions are invalid")]
    InvalidFrame,
    #[error("the D3D11 presentation surface has not been sized")]
    SurfaceNotSized,
    #[error("the hardware frame does not contain a D3D11 texture")]
    InvalidHardwareFrame,
    #[error("the D3D11 Video Processor cannot tone-map this HDR frame to SDR")]
    HdrConversionUnsupported,
    #[error("video edit dimensions, pixel aspect, or operation are invalid for this frame")]
    InvalidVideoEdit,
    #[error("video edit exceeds the device texture size or 512 MiB raster and coefficient budget")]
    VideoEditBudget,
}

impl RenderError {
    pub fn message(&self, language: towavue_core::localization::Language) -> String {
        use towavue_core::localization::{Text, formatted};
        let text = match self {
            Self::UnsupportedWindow => Text::RenderUnsupportedWindow,
            Self::WindowHandle => Text::RenderWindowHandle,
            Self::D3d11(error) => return formatted::render_d3d11(language, &error.to_string()),
            Self::DeviceRemoved(reason) => {
                return formatted::render_device_removed(language, reason);
            }
            Self::InvalidFrame => Text::RenderInvalidFrame,
            Self::SurfaceNotSized => Text::RenderSurfaceNotSized,
            Self::InvalidHardwareFrame => Text::RenderInvalidHardwareFrame,
            Self::HdrConversionUnsupported => Text::RenderHdrUnsupported,
            Self::InvalidVideoEdit => Text::RenderInvalidVideoEdit,
            Self::VideoEditBudget => Text::RenderVideoEditBudget,
        };
        text.in_language(language).into()
    }
}

/// Stable identifier of the DXGI adapter selected for the shared device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdapterLuid {
    pub low_part: u32,
    pub high_part: i32,
}

/// Opaque, cloneable reference to the one D3D11 device used by playback.
#[derive(Clone)]
pub struct GraphicsDevice {
    device: ID3D11Device,
    adapter_luid: AdapterLuid,
}

impl GraphicsDevice {
    pub(crate) fn copy_video_surface(
        &self,
        frame: &HardwareVideoFrame,
    ) -> Result<(ID3D11Texture2D, u64), RenderError> {
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
        let (raw, slice) = frame
            .texture_and_slice()
            .ok_or(RenderError::InvalidHardwareFrame)?;
        // The frame owns the borrowed texture throughout validation and copy submission.
        // This device's immediate context is multithread-protected before any worker uses it.
        unsafe {
            let source = ID3D11Texture2D::from_raw_borrowed(&raw)
                .ok_or(RenderError::InvalidHardwareFrame)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);
            if source.GetDevice()? != self.device
                || slice >= desc.ArraySize
                || desc.MipLevels != 1
                || desc.SampleDesc.Count != 1
            {
                return Err(RenderError::InvalidHardwareFrame);
            }
            desc.ArraySize = 1;
            desc.Usage = D3D11_USAGE_DEFAULT;
            desc.CPUAccessFlags = 0;
            desc.MiscFlags = 0;
            let mut retained = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut retained))?;
            let retained = retained.ok_or(RenderError::InvalidHardwareFrame)?;
            let context = self.device.GetImmediateContext()?;
            // Matching dimensions/format and one mip make the array index a subresource
            // index. A null box copies the entire slice without CPU mapping or conversion.
            context.CopySubresourceRegion(&retained, 0, 0, 0, 0, source, slice, None);
            self.device.GetDeviceRemovedReason()?;
            // Estimate both planes of the copied slice using the padded
            // decoder dimensions. Driver allocation overhead is device-specific.
            let pixels = u64::from(desc.Width) * u64::from(desc.Height);
            let bytes = match desc.Format {
                DXGI_FORMAT_NV12 => pixels * 3 / 2,
                DXGI_FORMAT_P010 => pixels * 3,
                _ => pixels * 4,
            };
            Ok((retained, bytes))
        }
    }

    #[cfg(test)]
    pub(crate) fn hardware_for_test() -> Result<Self, RenderError> {
        Self::hardware_for_startup()
    }

    fn hardware_for_startup() -> Result<Self, RenderError> {
        use windows::Win32::Graphics::Direct3D11::D3D11CreateDevice;
        let mut device = None;
        let mut context = None;
        // This windowless device becomes the host's shared device. Enable context
        // serialization before publishing it to UI and FFmpeg workers.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let multithread: ID3D11Multithread = context.expect("hardware context").cast()?;
            let _ = multithread.SetMultithreadProtected(true);
        }
        let device = device.expect("hardware device");
        let dxgi: IDXGIDevice = device.cast()?;
        // Owned device/adapter references outlive the descriptor query.
        let luid = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
        Ok(Self {
            device,
            adapter_luid: AdapterLuid {
                low_part: luid.LowPart,
                high_part: luid.HighPart,
            },
        })
    }

    #[cfg(test)]
    pub(crate) fn warp_for_test() -> Result<Self, RenderError> {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        use windows::Win32::Graphics::Direct3D11::D3D11CreateDevice;
        let mut device = None;
        let mut context = None;
        // The test owns the returned interfaces, has no HWND, and enables the same
        // immediate-context serialization as production before sharing the device.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let multithread: ID3D11Multithread = context.expect("WARP context").cast()?;
            let _ = multithread.SetMultithreadProtected(true);
        }
        let device = device.expect("WARP device");
        let dxgi: IDXGIDevice = device.cast()?;
        // Borrowed device stays alive; the adapter is an owned temporary and desc is copied.
        let luid = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
        Ok(Self {
            device,
            adapter_luid: AdapterLuid {
                low_part: luid.LowPart,
                high_part: luid.HighPart,
            },
        })
    }

    pub(crate) fn same_device(&self, other: &Self) -> bool {
        self.device == other.device
    }

    pub fn adapter_luid(&self) -> AdapterLuid {
        self.adapter_luid
    }

    pub(crate) fn clone_raw(&self) -> *mut std::ffi::c_void {
        self.device.clone().into_raw()
    }

    pub(crate) fn device_removed_reason(&self) -> Option<String> {
        // The device is retained by this safe handle; the call only reads its
        // terminal removal status and does not retain native state.
        unsafe { self.device.GetDeviceRemovedReason().err() }.map(|error| error.to_string())
    }
}

struct VideoProcessorState {
    dimensions: (u32, u32, u32, u32),
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

#[test]
fn built_blit_shaders_match_runtime_compilation() {
    for (source, target, expected) in [
        (
            include_bytes!("../shaders/blit-vertex.hlsl").as_slice(),
            s!("vs_4_0"),
            include_bytes!(concat!(env!("OUT_DIR"), "/blit-vertex.cso")).as_slice(),
        ),
        (
            include_bytes!("../shaders/blit-pixel.hlsl").as_slice(),
            s!("ps_4_0"),
            include_bytes!(concat!(env!("OUT_DIR"), "/blit-pixel.cso")).as_slice(),
        ),
    ] {
        let actual = compile_shader(source, target).expect("historical blit compilation");
        // The blob owns the byte slice until the comparison finishes.
        assert_eq!(unsafe { blob_bytes(&actual) }, expected);
    }
}

// Quantize both edges just as the video processor and the D3D viewport do.
fn video_extent(rect: egui::Rect) -> egui::Vec2 {
    egui::vec2(
        rect.right().round() - rect.left().round(),
        rect.bottom().round() - rect.top().round(),
    )
}

struct SoftwareBlitter {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    uv_constants: ID3D11Buffer,
}

impl SoftwareBlitter {
    fn new(device: &ID3D11Device) -> Result<Self, RenderError> {
        let vertex_bytecode = include_bytes!(concat!(env!("OUT_DIR"), "/blit-vertex.cso"));
        let pixel_bytecode = include_bytes!(concat!(env!("OUT_DIR"), "/blit-pixel.cso"));
        let mut vertex_shader = None;
        let mut pixel_shader = None;
        let mut sampler = None;
        let mut uv_constants = None;
        let sampler_description = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_ALWAYS,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        // Creation consumes the borrowed bytecode/descriptors synchronously. The renderer owns
        // the shaders, sampler and constant buffer; buffer updates stay on its event-loop thread.
        unsafe {
            device.CreateVertexShader(vertex_bytecode, None, Some(&mut vertex_shader))?;
            device.CreatePixelShader(pixel_bytecode, None, Some(&mut pixel_shader))?;
            device.CreateSamplerState(&sampler_description, Some(&mut sampler))?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 48,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut uv_constants),
            )?;
        }
        Ok(Self {
            vertex_shader: vertex_shader.expect("D3D11 returned success without a vertex shader"),
            pixel_shader: pixel_shader.expect("D3D11 returned success without a pixel shader"),
            sampler: sampler.expect("D3D11 returned success without a sampler"),
            uv_constants: uv_constants.expect("D3D11 returned success without a constant buffer"),
        })
    }
}

/// Safe owner of the D3D11 device, immediate context, and window swap chain.
pub struct FrameRenderer {
    graphics_device: GraphicsDevice,
    max_texture_side: usize,
    context: ID3D11DeviceContext,
    // Drop the composition graph before the swap chain and its owned child HWND.
    _composition: Option<composition::Surface>,
    swap_chain: IDXGISwapChain,
    buffer_dimensions: Option<(u32, u32)>,
    #[cfg(feature = "render-verification")]
    transition_background_verification: Option<(u32, bool, std::time::Duration)>,
    video_processor: Option<VideoProcessorState>,
    software_texture: Option<(u32, u32, ID3D11Texture2D)>,
    edit_texture: Option<(u32, u32, ID3D11Texture2D)>,
    video_raster: Option<raster::VideoRaster>,
    software_blitter: SoftwareBlitter,
    ui_renderer: egui_directx11::Renderer,
    fade_strips: Vec<bar_fade::Strip>,
    hdr_tone_mapping_active: bool,
    caption_surface: Option<crate::caption::CaptionSurface>,
}

impl FrameRenderer {
    pub fn new(window: &impl HasWindowHandle) -> Result<Self, RenderError> {
        let raw_handle = window
            .window_handle()
            .map_err(|_| RenderError::WindowHandle)?
            .as_raw();
        let RawWindowHandle::Win32(handle) = raw_handle else {
            return Err(RenderError::UnsupportedWindow);
        };
        let hwnd = HWND(handle.hwnd.get() as *mut _);
        Self::for_handle(hwnd, None, None)
    }

    pub fn with_native_caption(caption: &crate::NativeCaption) -> Result<Self, RenderError> {
        let surface = crate::caption::CaptionSurface::new_composition(caption, true)?;
        Self::for_handle(surface.handle, Some(surface), None)
    }

    /// Creates a separate window surface on the existing playback device.
    /// Renderers sharing this device must be driven by the same event-loop thread.
    pub fn with_graphics_device(
        window: &impl HasWindowHandle,
        graphics_device: GraphicsDevice,
    ) -> Result<Self, RenderError> {
        let raw_handle = window
            .window_handle()
            .map_err(|_| RenderError::WindowHandle)?
            .as_raw();
        let RawWindowHandle::Win32(handle) = raw_handle else {
            return Err(RenderError::UnsupportedWindow);
        };
        Self::for_handle(
            HWND(handle.hwnd.get() as *mut _),
            None,
            Some(graphics_device),
        )
    }

    /// Creates a caption child surface on the existing playback device.
    /// Renderers sharing this device must be driven by the same event-loop thread.
    pub fn with_native_caption_on_device(
        caption: &crate::NativeCaption,
        graphics_device: GraphicsDevice,
    ) -> Result<Self, RenderError> {
        let surface = crate::caption::CaptionSurface::new_composition(caption, true)?;
        Self::for_handle(surface.handle, Some(surface), Some(graphics_device))
    }

    fn for_handle(
        hwnd: HWND,
        caption_surface: Option<crate::caption::CaptionSurface>,
        graphics_device: Option<GraphicsDevice>,
    ) -> Result<Self, RenderError> {
        let mut description = DXGI_SWAP_CHAIN_DESC1 {
            Width: 1,
            Height: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };

        let mut device = None;
        let mut context = None;
        let mut feature_level = D3D_FEATURE_LEVEL::default();
        #[cfg(feature = "presentation-verification")]
        crate::towavue_presentation_stage(20);
        // The returned COM interfaces are owned by this renderer and are used only
        // on the winit event-loop thread where the renderer is constructed.
        unsafe {
            if let Some(shared) = graphics_device {
                context = Some(shared.device.GetImmediateContext()?);
                feature_level = shared.device.GetFeatureLevel();
                device = Some(shared.device);
            } else {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    Some(&mut feature_level),
                    Some(&mut context),
                )?;
            }
        }

        let device = device.expect("D3D11 returned success without a device");
        #[cfg(feature = "presentation-verification")]
        crate::towavue_presentation_stage(21);
        let context = context.expect("D3D11 returned success without a context");
        let multithread: ID3D11Multithread = context.cast()?;
        // FFmpeg decode and presentation issue commands from different threads.
        unsafe {
            let _ = multithread.SetMultithreadProtected(true);
        }
        let dxgi_device: IDXGIDevice = device.cast()?;
        // Caption surfaces bind a pixel-sized visual to the compositor rather
        // than presenting a full-client HWND flip surface. This preserves all
        // custom controls without the former native-caption region cutout.
        // The visual has no scale transform: its old buffer stays anchored while
        // the child resizes, even though composition requires SCALING_STRETCH.
        // The shared device and owned child outlive the graph and swap chain.
        let (swap_chain, composition) = unsafe {
            let factory: IDXGIFactory2 = dxgi_device.GetAdapter()?.GetParent()?;
            let chain = if caption_surface.is_some() {
                // UI composition uses premultiplied alpha. The scene remains
                // opaque: clear, video output and UI blending retain alpha one.
                description.AlphaMode =
                    windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED;
                description.Scaling = windows::Win32::Graphics::Dxgi::DXGI_SCALING_STRETCH;
                description.SwapEffect =
                    windows::Win32::Graphics::Dxgi::DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
                factory.CreateSwapChainForComposition(&device, &description, None)?
            } else {
                factory.CreateSwapChainForHwnd(&device, hwnd, &description, None, None)?
            };
            chain.SetBackgroundColor(&DXGI_RGBA {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            })?;
            let composition = if caption_surface.is_some() {
                Some(composition::Surface::new(&dxgi_device, hwnd, &chain)?)
            } else {
                None
            };
            (chain.cast()?, composition)
        };
        // GetAdapter returns an owned COM reference and GetDesc copies the LUID;
        // both temporary values are released before this constructor returns.
        let adapter_luid = unsafe { dxgi_device.GetAdapter()?.GetDesc()?.AdapterLuid };

        #[cfg(feature = "presentation-verification")]
        crate::towavue_presentation_stage(22);
        let software_blitter = SoftwareBlitter::new(&device)?;
        let ui_renderer = egui_directx11::Renderer::new(&device)?;
        #[cfg(feature = "presentation-verification")]
        crate::towavue_presentation_stage(23);
        Ok(Self {
            max_texture_side: texture_side_limit(feature_level),
            graphics_device: GraphicsDevice {
                device,
                adapter_luid: AdapterLuid {
                    low_part: adapter_luid.LowPart,
                    high_part: adapter_luid.HighPart,
                },
            },
            context,
            _composition: composition,
            swap_chain,
            buffer_dimensions: None,
            #[cfg(feature = "render-verification")]
            transition_background_verification: None,
            video_processor: None,
            software_texture: None,
            edit_texture: None,
            video_raster: None,
            software_blitter,
            ui_renderer,
            fade_strips: Vec::new(),
            hdr_tone_mapping_active: false,
            caption_surface,
        })
    }

    pub fn graphics_device(&self) -> GraphicsDevice {
        self.graphics_device.clone()
    }

    pub fn max_texture_side(&self) -> usize {
        self.max_texture_side
    }

    pub fn device_removed_reason(&self) -> Option<String> {
        self.graphics_device.device_removed_reason()
    }

    /// Release internal driver caches once all windows using this device are idle.
    pub fn trim_idle_resources(&mut self) -> Result<(), RenderError> {
        let device: windows::Win32::Graphics::Dxgi::IDXGIDevice3 =
            self.graphics_device.device.cast()?;
        // The event-loop owner has finished every window's empty frame and has no active
        // media session. This owned, multithread-protected context outlives the calls;
        // later draws rebind their state. Trim preserves all externally owned resources.
        unsafe {
            self.context.ClearState();
            device.Trim();
        }
        Ok(())
    }

    /// Release the old HWND swap chain before creating its replacement.
    pub fn release_surface(self) {
        let context = self.context.clone();
        drop(self);
        // No other renderer draws concurrently on the owning event-loop thread.
        // This owned, multithread-protected context outlives the dropped renderer;
        // unbind and flush deferred references so the old flip swap chain releases
        // its HWND. Surviving renderers bind their own state on their next draw.
        unsafe {
            context.ClearState();
            context.Flush();
        }
    }

    /// Uploads one tightly packed RGBA frame and draws it to the shared surface.
    pub(crate) fn draw_software(
        &mut self,
        frame: &VideoFrame,
        destination: egui::Rect,
        uv: [UnitPoint; 4],
        plan: Option<&raster::Plan>,
    ) -> Result<(), RenderError> {
        if frame.width == 0 || frame.height == 0 {
            return Err(RenderError::InvalidFrame);
        }
        let row_pitch = frame
            .width
            .checked_mul(4)
            .ok_or(RenderError::InvalidFrame)?;
        let expected_len = (row_pitch as usize)
            .checked_mul(frame.height as usize)
            .ok_or(RenderError::InvalidFrame)?;
        if frame.rgba.len() != expected_len {
            return Err(RenderError::InvalidFrame);
        }

        self.ensure_surface()?;
        if self
            .software_texture
            .as_ref()
            .is_none_or(|(width, height, _)| (*width, *height) != (frame.width, frame.height))
        {
            let description = D3D11_TEXTURE2D_DESC {
                Width: frame.width,
                Height: frame.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let mut texture = None;
            // The texture stays owned by the renderer and is replaced only when dimensions change.
            unsafe {
                self.graphics_device.device.CreateTexture2D(
                    &description,
                    None,
                    Some(&mut texture),
                )?;
            }
            self.software_texture = Some((
                frame.width,
                frame.height,
                texture.expect("D3D11 returned success without a software texture"),
            ));
        }
        let texture = self
            .software_texture
            .as_ref()
            .expect("software texture was prepared")
            .2
            .clone();
        // D3D11 copies the CPU bytes before UpdateSubresource returns.
        unsafe {
            self.context.UpdateSubresource(
                &texture,
                0,
                None,
                frame.rgba.as_ptr().cast(),
                row_pitch,
                0,
            );
        }
        self.draw_video_texture(&texture, destination, uv, plan)
    }

    pub(crate) fn draw_hardware(
        &mut self,
        frame: &HardwareVideoFrame,
        destination: egui::Rect,
        uv: [UnitPoint; 4],
        plan: Option<&raster::Plan>,
    ) -> Result<(), RenderError> {
        if frame.width == 0 || frame.height == 0 {
            return Err(RenderError::InvalidFrame);
        }
        self.ensure_surface()?;
        if plan.is_none() {
            self.video_raster = None;
        }

        let (texture_raw, array_slice) = frame
            .texture_and_slice()
            .ok_or(RenderError::InvalidHardwareFrame)?;
        // The frame's decoded or retained backing owns this COM reference throughout the call.
        let texture = unsafe { ID3D11Texture2D::from_raw_borrowed(&texture_raw) }
            .ok_or(RenderError::InvalidHardwareFrame)?;
        // Let the video processor handle color conversion at source resolution
        // when shrinking. Otherwise its driver-specific scaler and the single
        // bilinear sample used for clipped frames can disagree at the same zoom.
        let extent = video_extent(destination);
        let needs_blit = extent.x < frame.width as f32
            || extent.y < frame.height as f32
            || plan.is_some()
            || uv
                != [
                    UnitPoint { x: 0.0, y: 0.0 },
                    UnitPoint { x: 1.0, y: 0.0 },
                    UnitPoint { x: 1.0, y: 1.0 },
                    UnitPoint { x: 0.0, y: 1.0 },
                ];
        let output = if needs_blit {
            Some(self.prepare_edit_texture(frame.width, frame.height)?)
        } else {
            None
        };
        let processor_destination = if needs_blit {
            egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(frame.width as f32, frame.height as f32),
            )
        } else {
            destination
        };
        self.blit_texture(
            texture,
            array_slice,
            frame,
            processor_destination,
            output.as_ref(),
        )?;
        if let Some(output) = output {
            self.draw_video_texture(&output, destination, uv, plan)?;
        }
        if frame.transfer != VideoTransfer::Sdr && !self.hdr_tone_mapping_active {
            self.hdr_tone_mapping_active = true;
            #[cfg(any(debug_assertions, feature = "presentation-verification"))]
            eprintln!(
                "towavue: HDR source tone-mapped to the SDR swap chain by D3D11 Video Processor"
            );
        }
        Ok(())
    }

    fn draw_video_texture(
        &mut self,
        texture: &ID3D11Texture2D,
        destination: egui::Rect,
        uv: [UnitPoint; 4],
        plan: Option<&raster::Plan>,
    ) -> Result<(), RenderError> {
        if let Some(plan) = plan {
            if self.video_raster.is_none() {
                self.video_raster = Some(raster::VideoRaster::new(&self.graphics_device.device)?);
            }
            let texture = self
                .video_raster
                .as_mut()
                .expect("video raster initialized")
                .draw(
                    &self.graphics_device.device,
                    &self.context,
                    &self.software_blitter,
                    texture,
                    plan,
                )?;
            self.draw_software_texture(&texture, destination, uv)
        } else {
            self.video_raster = None;
            self.draw_software_texture(texture, destination, uv)
        }
    }

    fn prepare_edit_texture(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<ID3D11Texture2D, RenderError> {
        if self
            .edit_texture
            .as_ref()
            .is_none_or(|(w, h, _)| (*w, *h) != (width, height))
        {
            let description = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                ..Default::default()
            };
            let mut texture = None;
            // The renderer owns one same-device GPU-only output texture. It is reused on the
            // event-loop thread, whose immediate context is shared with FFmpeg under protection.
            unsafe {
                self.graphics_device.device.CreateTexture2D(
                    &description,
                    None,
                    Some(&mut texture),
                )?;
            }
            self.edit_texture = Some((
                width,
                height,
                texture.expect("D3D11 returned success without an edit texture"),
            ));
        }
        Ok(self
            .edit_texture
            .as_ref()
            .expect("edit texture was prepared")
            .2
            .clone())
    }

    fn blit_texture(
        &mut self,
        texture: &ID3D11Texture2D,
        array_slice: u32,
        frame: &HardwareVideoFrame,
        destination: egui::Rect,
        output: Option<&ID3D11Texture2D>,
    ) -> Result<(), RenderError> {
        let (output_width, output_height) = if output.is_some() {
            (frame.width, frame.height)
        } else {
            self.ensure_surface()?
        };
        self.prepare_video_processor(frame.width, frame.height, output_width, output_height)?;
        let state = self
            .video_processor
            .as_ref()
            .expect("video processor was prepared");
        let input_description = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: array_slice,
                },
            },
        };
        let output_description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };

        // Views live only through this event-loop blit; the frame and output owners
        // retain their resources for the entire operation.
        unsafe {
            let mut input_view = None;
            state.device.CreateVideoProcessorInputView(
                texture,
                &state.enumerator,
                &input_description,
                Some(&mut input_view),
            )?;
            let back_buffer: ID3D11Texture2D = match output {
                Some(texture) => texture.clone(),
                None => self.swap_chain.GetBuffer(0)?,
            };
            let mut output_view = None;
            state.device.CreateVideoProcessorOutputView(
                &back_buffer,
                &state.enumerator,
                &output_description,
                Some(&mut output_view),
            )?;
            let destination = RECT {
                left: destination.left().round() as i32,
                top: destination.top().round() as i32,
                right: destination.right().round() as i32,
                bottom: destination.bottom().round() as i32,
            };
            state.context.VideoProcessorSetStreamDestRect(
                &state.processor,
                0,
                true,
                Some(&destination),
            );
            state.context.VideoProcessorSetOutputTargetRect(
                &state.processor,
                true,
                Some(&destination),
            );
            configure_hdr_to_sdr(state, texture, frame.transfer)?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: BOOL(1),
                pInputSurface: ManuallyDrop::new(input_view),
                ..Default::default()
            };
            let result = state.context.VideoProcessorBlt(
                &state.processor,
                output_view.as_ref().expect("D3D11 returned an output view"),
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
        }
        Ok(())
    }

    fn draw_software_texture(
        &self,
        texture: &ID3D11Texture2D,
        destination: egui::Rect,
        uv: [UnitPoint; 4],
    ) -> Result<(), RenderError> {
        self.ensure_surface()?;
        let extent = video_extent(destination);
        if extent.min_elem() <= 0.0 {
            return Ok(());
        }
        let render_target = self.render_target()?;
        let mut source_view = None;
        // UV axes may be swapped or reflected. Pass the footprint of one
        // physical output pixel in source UVs, independent of the window size.
        let x = egui::vec2(uv[1].x - uv[0].x, uv[1].y - uv[0].y);
        let y = egui::vec2(uv[3].x - uv[0].x, uv[3].y - uv[0].y);
        let span = x.abs() / extent.x + y.abs() / extent.y;
        let constants = [
            [uv[0].x, uv[0].y, span.x, span.y],
            [x.x, x.y, 0.0, 0.0],
            [y.x, y.y, 0.0, 0.0],
        ];
        // The resource view borrows the renderer-owned texture. All pipeline
        // objects and the immediate context remain on the event-loop thread.
        unsafe {
            // UpdateSubresource copies all 48 stack-owned bytes before returning.
            self.context.UpdateSubresource(
                &self.software_blitter.uv_constants,
                0,
                None,
                constants.as_ptr().cast(),
                0,
                0,
            );
            self.context
                .PSSetConstantBuffers(0, Some(&[Some(self.software_blitter.uv_constants.clone())]));
            self.graphics_device.device.CreateShaderResourceView(
                texture,
                None,
                Some(&mut source_view),
            )?;
            self.context.OMSetRenderTargets(
                Some(&[Some(render_target)]),
                None::<&ID3D11DepthStencilView>,
            );
            // UI rendering leaves scissor and blending enabled; video must not
            // inherit the last UI mesh's clipping rectangle or alpha state.
            self.context.RSSetState(None);
            self.context.OMSetBlendState(None, None, u32::MAX);
            self.context.OMSetDepthStencilState(None, 0);
            self.context.IASetInputLayout(None::<&ID3D11InputLayout>);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context
                .VSSetShader(&self.software_blitter.vertex_shader, None);
            self.context
                .PSSetShader(&self.software_blitter.pixel_shader, None);
            self.context
                .PSSetSamplers(0, Some(&[Some(self.software_blitter.sampler.clone())]));
            self.context.PSSetShaderResources(0, Some(&[source_view]));
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: destination.left().round(),
                TopLeftY: destination.top().round(),
                Width: extent.x,
                Height: extent.y,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            self.context.Draw(3, 0);
            self.context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }

    pub fn resize_surface(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if let Some(surface) = &self.caption_surface {
            surface.resize(width, height)?;
        }
        if width == 0 || height == 0 {
            return Ok(());
        }
        if self.buffer_dimensions != Some((width, height)) {
            // No back-buffer views or references are retained across ResizeBuffers.
            unsafe {
                self.swap_chain.ResizeBuffers(
                    2,
                    width,
                    height,
                    DXGI_FORMAT_R8G8B8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            self.buffer_dimensions = Some((width, height));
            self.video_processor = None;
        }
        Ok(())
    }

    pub fn clear(&mut self, color: [f32; 4]) -> Result<(), RenderError> {
        self.ensure_surface()?;
        let render_target = self.render_target()?;
        // The target is valid until the next ResizeBuffers call.
        unsafe { self.context.ClearRenderTargetView(&render_target, &color) };
        Ok(())
    }

    pub fn render_ui(
        &mut self,
        context: &egui::Context,
        output: egui::FullOutput,
    ) -> Result<egui::PlatformOutput, RenderError> {
        self.ensure_surface()?;
        let render_target = self.render_target()?;
        let (mut renderer_output, platform_output, _) = egui_directx11::split_output(output);
        // Pinned egui-directx11 applies context zoom again to both vertices and clip rectangles.
        renderer_output.pixels_per_point /= context.zoom_factor();
        if let Err(error) = self.flatten_bars(context, &mut renderer_output) {
            // Retire this frame's textures even if a strip could not be drawn.
            renderer_output.shapes.clear();
            let _ =
                self.ui_renderer
                    .render(&self.context, &render_target, context, renderer_output);
            return Err(error);
        }
        self.ui_renderer
            .render(&self.context, &render_target, context, renderer_output)?;
        Ok(platform_output)
    }

    pub fn present_surface(&self) -> Result<(), RenderError> {
        // The swap chain and device stay owned for the duration of presentation.
        #[cfg(not(feature = "presentation-verification"))]
        let sync_interval = 1;
        #[cfg(feature = "presentation-verification")]
        let sync_interval = {
            static INTERVAL: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
            *INTERVAL.get_or_init(
                || match std::env::var("TOWAVUE_PRESENT_INTERVAL").as_deref() {
                    Ok("0") => 0,
                    Ok("1") | Err(std::env::VarError::NotPresent) => 1,
                    _ => panic!("TOWAVUE_PRESENT_INTERVAL must be 0 or 1"),
                },
            )
        };
        #[cfg(feature = "presentation-verification")]
        let probe_nonblocking = {
            static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            *ENABLED.get_or_init(|| std::env::var_os("TOWAVUE_PRESENT_NONBLOCKING_PROBE").is_some())
        };
        #[cfg(feature = "presentation-verification")]
        let flags = if probe_nonblocking {
            windows::Win32::Graphics::Dxgi::DXGI_PRESENT_DO_NOT_WAIT
        } else {
            DXGI_PRESENT(0)
        };
        #[cfg(not(feature = "presentation-verification"))]
        let flags = DXGI_PRESENT(0);
        #[cfg(feature = "presentation-verification")]
        crate::record_burst(
            crate::BurstEvent::SwapChainPresentStarted,
            0,
            None,
            [u64::from(sync_interval), 0, 0],
        );
        let result = unsafe { self.swap_chain.Present(sync_interval, flags) };
        #[cfg(feature = "presentation-verification")]
        let result = if probe_nonblocking {
            crate::record_burst(
                crate::BurstEvent::NonblockingPresentReturned,
                0,
                None,
                [u64::from(result.0 as u32), 0, 0],
            );
            // Diagnostic only: finish every refused submission normally, so the
            // app never reports an unsubmitted frame as successfully presented.
            if result == windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING {
                // SAFETY: the same retained swap chain, device and UI-thread owner.
                unsafe { self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)) }
            } else {
                result
            }
        } else {
            result
        };
        result.ok()?;
        Ok(())
    }

    /// Replace stale window geometry with black before a native placement change.
    /// Use only for explicit visible-window transitions, never steady playback.
    pub fn present_transition_background(&mut self) -> Result<(), RenderError> {
        self.clear([0.0, 0.0, 0.0, 1.0])?;
        #[cfg(feature = "render-verification")]
        let verification = if let Some((count, black, _)) = self.transition_background_verification
        {
            let pixels = self.verification_surface_rgba()?;
            Some((
                count,
                black
                    && pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|pixel| *pixel == [0, 0, 0, 255]),
                std::time::Instant::now(),
            ))
        } else {
            None
        };
        self.present_surface()?;
        // SAFETY: the same UI thread owns this swap chain and its live HWND.
        // Wait until our queued black surface reaches DWM before changing HWND
        // geometry; Present alone can leave the previous picture in composition.
        unsafe { windows::Win32::Graphics::Dwm::DwmFlush()? };
        #[cfg(feature = "render-verification")]
        if let Some((count, black, started)) = verification {
            self.transition_background_verification = Some((count + 1, black, started.elapsed()));
        }
        Ok(())
    }

    fn ensure_surface(&self) -> Result<(u32, u32), RenderError> {
        self.buffer_dimensions.ok_or(RenderError::SurfaceNotSized)
    }

    fn render_target(&self) -> Result<ID3D11RenderTargetView, RenderError> {
        let back_buffer: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0)? };
        let mut render_target = None;
        // The returned view owns its reference to the current back buffer.
        unsafe {
            self.graphics_device.device.CreateRenderTargetView(
                &back_buffer,
                None,
                Some(&mut render_target),
            )?;
        }
        Ok(render_target.expect("D3D11 returned success without a render target view"))
    }

    fn prepare_video_processor(
        &mut self,
        width: u32,
        height: u32,
        output_width: u32,
        output_height: u32,
    ) -> Result<(), RenderError> {
        if self
            .video_processor
            .as_ref()
            .is_some_and(|state| state.dimensions == (width, height, output_width, output_height))
        {
            return Ok(());
        }
        let device: ID3D11VideoDevice = self.graphics_device.device.cast()?;
        let context: ID3D11VideoContext = self.context.cast()?;
        let description = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 1,
                Denominator: 1,
            },
            InputWidth: width,
            InputHeight: height,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 1,
                Denominator: 1,
            },
            OutputWidth: output_width,
            OutputHeight: output_height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        // These COM objects are retained by the renderer and used only on its
        // event-loop thread; the shared immediate context is multithread-protected.
        unsafe {
            let enumerator = device.CreateVideoProcessorEnumerator(&description)?;
            let processor = device.CreateVideoProcessor(&enumerator, 0)?;
            let source = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            let destination = RECT {
                left: 0,
                top: 0,
                right: output_width as i32,
                bottom: output_height as i32,
            };
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&source));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&destination));
            context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&destination));
            context.VideoProcessorSetOutputAlphaFillMode(
                &processor,
                windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE_OPAQUE,
                0,
            );
            self.video_processor = Some(VideoProcessorState {
                dimensions: (width, height, output_width, output_height),
                device,
                context,
                enumerator,
                processor,
            });
        }
        Ok(())
    }
}

fn texture_side_limit(level: D3D_FEATURE_LEVEL) -> usize {
    if level.0 >= D3D_FEATURE_LEVEL_11_0.0 {
        16_384
    } else if level.0 >= D3D_FEATURE_LEVEL_10_0.0 {
        8_192
    } else if level.0 >= D3D_FEATURE_LEVEL_9_3.0 {
        4_096
    } else {
        2_048
    }
}

fn configure_hdr_to_sdr(
    state: &VideoProcessorState,
    texture: &ID3D11Texture2D,
    transfer: VideoTransfer,
) -> Result<(), RenderError> {
    let input_color_space = match transfer {
        VideoTransfer::Sdr => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
        VideoTransfer::Pq => DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
        VideoTransfer::Hlg => DXGI_COLOR_SPACE_YCBCR_STUDIO_GHLG_TOPLEFT_P2020,
    };
    let context: ID3D11VideoContext1 = match state.context.cast() {
        Ok(context) => context,
        Err(_) if transfer == VideoTransfer::Sdr => return Ok(()),
        Err(_) => return Err(RenderError::HdrConversionUnsupported),
    };
    let enumerator: ID3D11VideoProcessorEnumerator1 = state
        .enumerator
        .cast()
        .map_err(|_| RenderError::HdrConversionUnsupported)?;
    let mut description = D3D11_TEXTURE2D_DESC::default();
    // The texture and processor interfaces remain owned by the current frame and
    // renderer for every call; the conversion capability is checked before use.
    unsafe {
        texture.GetDesc(&mut description);
        let supported = enumerator.CheckVideoProcessorFormatConversion(
            description.Format,
            input_color_space,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
        )?;
        if !supported.as_bool() {
            return Err(RenderError::HdrConversionUnsupported);
        }
        context.VideoProcessorSetStreamColorSpace1(&state.processor, 0, input_color_space);
        context.VideoProcessorSetOutputColorSpace1(
            &state.processor,
            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
        );
    }
    Ok(())
}

fn compile_shader(source: &[u8], target: PCSTR) -> Result<ID3DBlob, RenderError> {
    let mut bytecode = None;
    // D3DCompile reads the static source for the duration of this call and
    // returns an owned blob. No include handler or caller-owned pointers escape.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            s!("main"),
            target,
            0,
            0,
            &mut bytecode,
            None,
        )?;
    }
    Ok(bytecode.expect("D3DCompile returned success without bytecode"))
}

unsafe fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    // The returned slice cannot outlive the borrowed COM blob and is consumed
    // synchronously by D3D11 shader creation.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
