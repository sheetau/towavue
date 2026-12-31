use super::*;
use crate::{NativeCaption, PlaybackSession};
use std::sync::Arc;
use std::time::{Duration, Instant};
use towavue_core::{PlaybackRange, UnitPoint};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_USAGE_STAGING,
};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::windows::EventLoopBuilderExtWindows;
use winit::window::{Window, WindowId};

#[path = "renderer/minification_tests.rs"]
mod minification_tests;

// Test-only readback. The local staging resource and row slices remain valid until
// Unmap; no mapped pointer escapes. Production playback never takes this CPU path.
fn pixels(renderer: &FrameRenderer) -> Vec<u8> {
    unsafe {
        let source: ID3D11Texture2D = renderer.swap_chain.GetBuffer(0).expect("back buffer");
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;
        let mut staging = None;
        renderer
            .graphics_device
            .device
            .CreateTexture2D(&desc, None, Some(&mut staging))
            .expect("staging");
        let staging = staging.expect("staging texture");
        renderer.context.CopyResource(&staging, &source);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        renderer
            .context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .expect("readback");
        let row_bytes = desc.Width as usize * 4;
        assert!(row_bytes <= mapped.RowPitch as usize);
        let mut result = Vec::new();
        for row in 0..desc.Height as usize {
            result.extend_from_slice(std::slice::from_raw_parts(
                mapped
                    .pData
                    .cast::<u8>()
                    .add(row * mapped.RowPitch as usize),
                row_bytes,
            ));
        }
        renderer.context.Unmap(&staging, 0);
        result
    }
}

fn draw(renderer: &mut FrameRenderer, session: &mut PlaybackSession) -> Vec<u8> {
    let (width, height) = renderer.buffer_dimensions.expect("sized surface");
    renderer.clear([0.0, 0.0, 0.0, 1.0]).expect("clear");
    let uv = [
        UnitPoint { x: 0.0, y: 0.0 },
        UnitPoint { x: 1.0, y: 0.0 },
        UnitPoint { x: 1.0, y: 1.0 },
        UnitPoint { x: 0.0, y: 1.0 },
    ];
    assert!(
        session
            .draw_current(
                renderer,
                egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width as f32, height as f32)
                ),
                uv,
            )
            .expect("draw shared hardware frame")
    );
    let context = egui::Context::default();
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width as f32, height as f32),
            )),
            ..Default::default()
        },
        |ui| {
            ui.ctx()
                .layer_painter(egui::LayerId::background())
                .rect_filled(
                    egui::Rect::from_min_size(egui::pos2(4.0, 4.0), egui::vec2(8.0, 8.0)),
                    0.0,
                    egui::Color32::MAGENTA,
                );
        },
    );
    renderer
        .render_ui(&context, output)
        .expect("independent UI renderer");
    let result = pixels(renderer);
    assert!(
        result
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3] == 255),
        "hardware media and UI must keep the composition scene opaque"
    );
    let offset = (6 * width as usize + 6) * 4;
    assert_eq!(&result[offset..offset + 4], &[255, 0, 255, 255]);
    renderer.present_surface().expect("present");
    result
}

fn assert_opaque_software_media_and_translucent_ui(renderer: &mut FrameRenderer) {
    renderer
        .resize_surface(16, 8)
        .expect("opacity fixture size");
    renderer.clear([0.0, 0.0, 0.0, 1.0]).expect("opaque clear");
    let source = vec![20, 60, 90, 0, 80, 40, 10, 128];
    let frame = VideoFrame {
        presentation_time: towavue_core::MediaTime::ZERO,
        duration: None,
        width: 2,
        height: 1,
        pixel_aspect: 1.0,
        orientation: Default::default(),
        rgba: source.clone(),
    };
    renderer
        .draw_software(
            &frame,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2.0, 1.0)),
            [
                UnitPoint { x: 0.0, y: 0.0 },
                UnitPoint { x: 1.0, y: 0.0 },
                UnitPoint { x: 1.0, y: 1.0 },
                UnitPoint { x: 0.0, y: 1.0 },
            ],
            None,
        )
        .expect("software frame with transparent source pixels");
    let context = egui::Context::default();
    let texture = context.load_texture(
        "translucent image",
        egui::ColorImage::new(
            [2, 1],
            vec![
                egui::Color32::TRANSPARENT,
                egui::Color32::from_rgba_unmultiplied(40, 120, 200, 128),
            ],
        ),
        egui::TextureOptions::NEAREST,
    );
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(16.0, 8.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui.painter().image(
                texture.id(),
                egui::Rect::from_min_size(egui::pos2(4.0, 2.0), egui::vec2(4.0, 2.0)),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        },
    );
    renderer
        .render_ui(&context, output)
        .expect("translucent image UI");
    let drawn = pixels(renderer);
    assert_eq!(
        &drawn[..8],
        &[20, 60, 90, 255, 80, 40, 10, 255],
        "software display retains the previous RGB even for nonopaque source alpha"
    );
    assert!(
        drawn.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255),
        "transparent image UI must blend over an opaque viewer scene"
    );
    assert_eq!(frame.rgba, source, "display must not rewrite source alpha");
    renderer.present_surface().expect("present opaque scene");
}

#[test]
fn window_surfaces_do_not_stretch_old_ui_during_resize() {
    // winit permits only one event loop per process, even after it exits.
    if std::env::var_os("TOWAVUE_RESIZE_TEST_CHILD").is_none() {
        let output = crate::hidden_test_command(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "renderer::shared_renderer_tests::window_surfaces_do_not_stretch_old_ui_during_resize",
                "--nocapture",
            ])
            .env("TOWAVUE_RESIZE_TEST_CHILD", "1")
            .output()
            .expect("isolated resize test");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    struct Trial(bool);
    impl ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let windows: Vec<_> = (0..2)
                .map(|_| {
                    Arc::new(
                        event_loop
                            .create_window(
                                Window::default_attributes()
                                    .with_visible(false)
                                    .with_inner_size(winit::dpi::PhysicalSize::new(640, 128)),
                            )
                            .expect("owned hidden window"),
                    )
                })
                .collect();
            let mut first = match FrameRenderer::new(windows[0].as_ref()) {
                Ok(renderer) => renderer,
                Err(error) => {
                    eprintln!("SKIP native resize contract: D3D11 unavailable: {error}");
                    self.0 = true;
                    event_loop.exit();
                    return;
                }
            };
            let caption = NativeCaption::new(windows[1].clone()).expect("caption");
            let mut second =
                FrameRenderer::with_native_caption_on_device(&caption, first.graphics_device())
                    .expect("shared caption renderer");
            assert_eq!(first.graphics_device.device, second.graphics_device.device);
            for renderer in [&mut first, &mut second] {
                let chain: windows::Win32::Graphics::Dxgi::IDXGISwapChain1 =
                    renderer.swap_chain.cast().expect("swap chain 1");
                // Query the live, owned swap chain; this is a presentation-policy
                // check, not a screenshot or physical interactive-resize claim.
                let desc = unsafe { chain.GetDesc1() }.expect("live descriptor");
                let composited = renderer.caption_surface.is_some();
                assert_eq!(renderer._composition.is_some(), composited);
                assert_eq!(
                    desc.Scaling,
                    if composited {
                        windows::Win32::Graphics::Dxgi::DXGI_SCALING_STRETCH
                    } else {
                        windows::Win32::Graphics::Dxgi::DXGI_SCALING_NONE
                    }
                );
                assert_eq!(
                    desc.SwapEffect,
                    if composited {
                        windows::Win32::Graphics::Dxgi::DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL
                    } else {
                        DXGI_SWAP_EFFECT_FLIP_DISCARD
                    }
                );
                if let Some(surface) = &renderer.caption_surface {
                    use windows::Win32::UI::WindowsAndMessaging::{
                        GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_NOREDIRECTIONBITMAP,
                    };
                    // SAFETY: retained test-owned child, scalar style query.
                    let style = unsafe { GetWindowLongPtrW(surface.handle, GWL_EXSTYLE) } as u32;
                    assert_ne!(style & WS_EX_NOREDIRECTIONBITMAP.0, 0);
                }
                assert_eq!(
                    desc.AlphaMode,
                    if composited {
                        windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED
                    } else {
                        windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_IGNORE
                    }
                );
                assert_eq!(desc.BufferCount, 2);
                let background = unsafe { chain.GetBackgroundColor() }.expect("background");
                assert_eq!(
                    (background.r, background.g, background.b, background.a),
                    (0.0, 0.0, 0.0, 1.0)
                );
                for (width, height) in [(640, 128), (673, 128), (627, 128), (640, 128)] {
                    renderer.resize_surface(width, height).expect("resize");
                    renderer
                        .clear([0.25, 0.5, 0.75, 1.0])
                        .expect("clear sized buffer");
                    assert_eq!(pixels(renderer).len(), width as usize * height as usize * 4);
                    renderer.present_surface().expect("present sized surface");
                    let resized = unsafe { chain.GetDesc1() }.expect("resized descriptor");
                    assert_eq!((resized.Width, resized.Height), (width, height));
                    assert_eq!(resized.Scaling, desc.Scaling);
                    assert_eq!(resized.SwapEffect, desc.SwapEffect);
                    assert_eq!(resized.AlphaMode, desc.AlphaMode);
                }
                minification_tests::fine_lines(renderer);
                assert_opaque_software_media_and_translucent_ui(renderer);
            }
            self.0 = true;
            eprintln!(
                "PASS native resize policy: standalone and shared caption surfaces, four sizes, standalone unscaled HWND and caption pixel-sized composition, opaque black background"
            );
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }
    let mut builder = EventLoop::builder();
    builder.with_any_thread(true);
    let event_loop = builder.build().expect("event loop");
    let mut trial = Trial(false);
    event_loop
        .run_app(&mut trial)
        .expect("native resize contract");
    assert!(trial.0);
}

#[test]
#[ignore = "requires native hidden windows and hardware D3D11VA; generated silent video only"]
fn shared_window_surfaces_preserve_live_hardware_session() {
    struct Trial {
        path: std::path::PathBuf,
        completed: bool,
    }
    impl ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let windows: Vec<_> = (0..2)
                .map(|_| {
                    Arc::new(
                        event_loop
                            .create_window(
                                Window::default_attributes()
                                    .with_visible(false)
                                    .with_inner_size(winit::dpi::PhysicalSize::new(160, 96)),
                            )
                            .expect("owned hidden window"),
                    )
                })
                .collect();
            let mut first = match FrameRenderer::new(&windows[0]) {
                Ok(renderer) => renderer,
                Err(error) => {
                    eprintln!("SKIP shared window surfaces: hardware D3D11 unavailable: {error}");
                    event_loop.exit();
                    return;
                }
            };
            let device = first.graphics_device();
            let caption = NativeCaption::new(windows[1].clone()).expect("caption");
            let mut second = FrameRenderer::with_native_caption_on_device(&caption, device.clone())
                .expect("shared caption surface");
            assert!(first.graphics_device.device == second.graphics_device.device);
            assert!(first.context == second.context);
            assert!(first.swap_chain != second.swap_chain);
            assert_eq!(first.max_texture_side(), second.max_texture_side());
            let mut session = PlaybackSession::open(
                &self.path,
                device.clone(),
                0.0,
                1.0,
                PlaybackRange::default(),
                |_| {},
            )
            .expect("silent session");
            let deadline = Instant::now() + Duration::from_secs(10);
            while session.pending_video_time().is_none() {
                assert!(Instant::now() < deadline, "frame deadline");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(session.advance_pending());
            if session.metrics().hardware_frame_count == 0 {
                eprintln!("SKIP shared window surfaces: decoder selected software, not D3D11VA");
                event_loop.exit();
                return;
            }
            session.set_paused(true).expect("pause silent session");
            let generation = session.generation();
            let time = session.current_video_time();
            for (width, height) in [(160, 96), (93, 61), (240, 144)] {
                first.resize_surface(width, height).expect("first resize");
                second.resize_surface(width, height).expect("second resize");
                let expected = draw(&mut first, &mut session);
                assert!(
                    expected
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[0] < 100 && p[1] > 160 && p[2] < 100),
                    "video contains green distinct from the UI marker"
                );
                for _ in 0..4 {
                    assert_eq!(draw(&mut second, &mut session), expected);
                    assert_eq!(draw(&mut first, &mut session), expected);
                }
            }
            let expected = draw(&mut second, &mut session);
            first.release_surface();
            assert_eq!(draw(&mut second, &mut session), expected);
            let mut first = FrameRenderer::with_graphics_device(&windows[0], device)
                .expect("replacement surface on surviving device");
            assert!(first.graphics_device.device == second.graphics_device.device);
            first.resize_surface(240, 144).expect("replacement resize");
            assert_eq!(draw(&mut first, &mut session), expected);
            second.release_surface();
            assert_eq!(draw(&mut first, &mut session), expected);
            for _ in 0..3 {
                let mut replacement =
                    FrameRenderer::with_native_caption_on_device(&caption, first.graphics_device())
                        .expect("replacement composition graph");
                replacement
                    .resize_surface(240, 144)
                    .expect("replacement size");
                assert_eq!(draw(&mut replacement, &mut session), expected);
                replacement.release_surface();
                assert_eq!(draw(&mut first, &mut session), expected);
            }
            assert_eq!(session.generation(), generation);
            assert_eq!(session.current_video_time(), time);
            assert_eq!(session.metrics().cpu_transfer_count, 0);
            assert_eq!(session.metrics().presented_frame_count, 1);
            let deadline = Instant::now() + Duration::from_secs(5);
            let next = loop {
                if let Some(next) = session.pending_video_time() {
                    break next;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            };
            let source = session.current_source_video_time();
            assert_eq!(session.ready_scrub_time(next), Some(next));
            let uv = [
                UnitPoint { x: 0., y: 0. },
                UnitPoint { x: 1., y: 0. },
                UnitPoint { x: 1., y: 1. },
                UnitPoint { x: 0., y: 1. },
            ];
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240., 144.));
            first.clear([0., 0., 0., 1.]).expect("clear");
            assert!(
                session
                    .draw_scrub_frame(next, &mut first, rect, uv, None)
                    .expect("scrub ready frame")
            );
            let scrubbed = pixels(&first);
            assert_eq!(session.current_video_time(), time);
            assert_eq!(session.current_source_video_time(), source);
            assert_eq!(session.pending_video_time(), Some(next));
            assert_eq!(session.metrics().presented_frame_count, 1);
            assert_eq!(
                session.ready_scrub_time(towavue_core::MediaTime::from_nanoseconds(900_000_000)),
                None
            );
            // Move well beyond the initial FIFO, then reverse and jump.
            // A match must be the requested frame, not just a close timestamp.
            let mut middle = None;
            for index in (9_i64..=24).chain((8..24).rev()).chain([26, 15]) {
                let target = towavue_core::MediaTime::from_nanoseconds(index * 1_000_000_000 / 30);
                let deadline = Instant::now() + Duration::from_secs(4);
                let pts = loop {
                    if let Some(t) = session.scrub_preview_time(target)
                        && t.as_nanoseconds().abs_diff(target.as_nanoseconds()) <= 1000
                    {
                        break t;
                    }
                    assert!(Instant::now() < deadline, "native preview at {index}");
                    std::thread::sleep(Duration::from_millis(2));
                };
                first.clear([0., 0., 0., 1.]).expect("clear");
                assert!(
                    session
                        .draw_scrub_frame(pts, &mut first, rect, uv, None)
                        .expect("native preview")
                );
                if index == 15 {
                    middle = Some(pixels(&first));
                }
                assert_eq!(session.generation(), generation);
                assert_eq!(session.current_video_time(), time);
                assert_eq!(session.pending_video_time(), Some(next));
                assert_eq!(session.metrics().presented_frame_count, 1);
            }
            session.set_paused(false).expect("resume silent session");
            let deadline = Instant::now() + Duration::from_secs(5);
            while session.pending_video_time().is_none() {
                assert!(Instant::now() < deadline, "next frame deadline");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(session.advance_pending());
            assert!(session.current_video_time() > time);
            first.clear([0., 0., 0., 1.]).expect("clear");
            assert!(
                session
                    .draw_current(&mut first, rect, uv)
                    .expect("resumed frame")
            );
            assert!(
                pixels(&first) == scrubbed,
                "preview matches normal presentation"
            );
            draw(&mut first, &mut session);
            assert_eq!(session.generation(), generation);
            assert_eq!(session.metrics().cpu_transfer_count, 0);
            assert_eq!(session.metrics().presented_frame_count, 2);
            for _ in 2..=15 {
                while session.pending_video_time().is_none() {
                    assert!(Instant::now() < deadline, "playback order");
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert!(session.advance_pending());
            }
            first.clear([0., 0., 0., 1.]).expect("clear");
            assert!(
                session
                    .draw_current(&mut first, rect, uv)
                    .expect("middle frame")
            );
            assert!(
                pixels(&first) == middle.expect("native middle preview"),
                "scrubbed pixels equal linear playback"
            );
            // A release jump must keep the last preview, even after resuming
            // audio, until the new generation supplies its first frame.
            session.set_paused(true).expect("pause");
            let original = session.current_video_time();
            let preview = towavue_core::MediaTime::from_nanoseconds(100_000_000);
            let deadline = Instant::now() + Duration::from_secs(5);
            while session.scrub_preview_time(preview) != Some(preview) {
                assert!(Instant::now() < deadline, "reverse preview");
                std::thread::sleep(Duration::from_millis(2));
            }
            first.clear([0., 0., 0., 1.]).expect("clear");
            assert!(
                session
                    .draw_scrub_frame(preview, &mut first, rect, uv, None)
                    .expect("preview")
            );
            let last = pixels(&first);
            session
                .seek(towavue_core::MediaTime::from_nanoseconds(700_000_000))
                .expect("release");
            for paused in [true, false] {
                session.set_paused(paused).expect("resume state");
                assert!(session.video_refresh_pending());
                assert_eq!(session.current_video_time(), original);
                first.clear([0., 0., 0., 1.]).expect("clear");
                assert!(
                    session
                        .draw_scrub_frame(preview, &mut first, rect, uv, None)
                        .expect("held preview")
                );
                assert!(
                    pixels(&first) == last,
                    "release changed the displayed pixels"
                );
            }
            while session.pending_video_time().is_none() {
                assert!(Instant::now() < deadline, "release target");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(session.advance_pending());
            assert!(!session.video_refresh_pending());
            assert!(
                !session
                    .draw_scrub_frame(preview, &mut first, rect, uv, None)
                    .expect("retired preview")
            );
            drop(session);
            first.release_surface();
            self.completed = true;
            eprintln!(
                "PASS shared window surfaces: identical COM device/context, independent swap chains; 3 sizes, alternate video/UI drawing and surface release/recreation; stable frame/generation then next-frame advance, playback CPU transfers 0 (test-only readback excluded)"
            );
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("towavue-shared-windows-{unique}.mp4"));
    let output =
        crate::hidden_test_command(crate::media_tools::tool_path("ffmpeg.exe").expect("FFmpeg"))
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=160x96:rate=30:duration=1",
                "-c:v",
                "h264_mf",
                "-b:v",
                "250k",
                "-an",
            ])
            .arg(&path)
            .output()
            .expect("generate silent video");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut trial = Trial {
        path: path.clone(),
        completed: false,
    };
    let mut builder = EventLoop::builder();
    builder.with_any_thread(true);
    builder
        .build()
        .expect("event loop")
        .run_app(&mut trial)
        .expect("native trial");
    std::fs::remove_file(path).expect("remove owned generated silent video");
    if !trial.completed {
        eprintln!("SKIP shared window surfaces: native hardware trial did not complete");
    }
}
#[test]
fn renderer_errors_translate_owned_explanations_and_preserve_native_diagnostics() {
    use crate::RenderError;
    use towavue_core::localization::Language;
    let detail = "native {detail} 日本語 0x80004005";
    for error in [
        RenderError::UnsupportedWindow,
        RenderError::WindowHandle,
        RenderError::InvalidFrame,
        RenderError::SurfaceNotSized,
        RenderError::InvalidHardwareFrame,
        RenderError::HdrConversionUnsupported,
        RenderError::InvalidVideoEdit,
        RenderError::VideoEditBudget,
        RenderError::DeviceRemoved(detail.into()),
        RenderError::D3d11(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x80004005_u32 as i32,
        ))),
    ] {
        let diagnostic = error.to_string();
        assert_eq!(error.message(Language::English), diagnostic);
        assert_ne!(error.message(Language::Japanese), diagnostic);
        match &error {
            RenderError::DeviceRemoved(reason) => {
                assert!(error.message(Language::Japanese).ends_with(reason))
            }
            RenderError::D3d11(native) => assert!(
                error
                    .message(Language::Japanese)
                    .ends_with(&native.to_string())
            ),
            _ => {}
        }
    }
    assert_eq!(
        RenderError::VideoEditBudget.message(Language::Japanese),
        "動画編集がGPUの画像サイズ上限、または画像と補間係数の512 MiB上限を超えています"
    );
}
