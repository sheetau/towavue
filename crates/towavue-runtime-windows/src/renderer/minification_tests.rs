use super::*;

const FULL: [UnitPoint; 4] = [
    UnitPoint { x: 0., y: 0. },
    UnitPoint { x: 1., y: 0. },
    UnitPoint { x: 1., y: 1. },
    UnitPoint { x: 0., y: 1. },
];

// A one-texel line in each four-texel block vanishes under center-only sampling.
// Exercise the real final blit on both standalone and composition surfaces.
pub(super) fn fine_lines(renderer: &mut FrameRenderer) {
    let mut rgba = Vec::new();
    for y in 0..32 {
        for x in 0..48 {
            rgba.extend_from_slice(&[
                if x % 4 == 0 { 255 } else { 0 },
                if y % 4 == 0 { 255 } else { 0 },
                if x < 24 { 0 } else { 255 },
                0,
            ]);
        }
    }
    let frame = VideoFrame {
        presentation_time: towavue_core::MediaTime::ZERO,
        duration: None,
        width: 48,
        height: 32,
        pixel_aspect: 1.0,
        orientation: Default::default(),
        rgba,
    };
    for (width, height, uv) in [
        (12, 8, FULL),
        (8, 12, [FULL[3], FULL[0], FULL[1], FULL[2]]),
        (
            6,
            8,
            FULL.map(|p| UnitPoint {
                x: 0.75 - p.x * 0.5,
                y: p.y,
            }),
        ),
    ] {
        renderer
            .resize_surface(width + 2, height + 2)
            .expect("surface");
        renderer.clear([0., 0., 0., 1.]).expect("clear");
        let rect =
            egui::Rect::from_min_size(egui::pos2(1., 1.), egui::vec2(width as f32, height as f32));
        renderer
            .draw_software(&frame, rect, uv, None)
            .expect("video");
        let data = pixels(renderer);
        for (i, pixel) in data.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i as u32 % (width + 2), i as u32 / (width + 2));
            if !(1..=width).contains(&x) || !(1..=height).contains(&y) {
                assert_eq!(*pixel, [0, 0, 0, 255]);
                continue;
            }
            let right_half = match width {
                8 => y > height / 2,
                6 => x <= width / 2,
                _ => x > width / 2,
            };
            assert!(
                pixel[0].abs_diff(64) <= 1 && pixel[1].abs_diff(64) <= 1,
                "{x},{y}: {pixel:?}"
            );
            assert_eq!(&pixel[2..], &[if right_half { 255 } else { 0 }, 255]);
        }
    }

    // Odd ratios have partial coverage at the boundary between source texels.
    renderer.resize_surface(7, 5).expect("odd size");
    renderer
        .draw_software(
            &frame,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(7., 5.)),
            FULL,
            None,
        )
        .expect("odd video");
    let data = pixels(renderer);
    for (i, pixel) in data.as_chunks::<4>().0.iter().enumerate() {
        let expected = [0, 0, 0, 128, 255, 255, 255][i % 7];
        assert!(pixel[2].abs_diff(expected) <= 1, "{i}: {pixel:?}");
    }
}

#[test]
#[ignore = "requires TOWAVUE_MINIFY_REFERENCE, a 3840x2160 hardware video at least 5 seconds long"]
fn reference_video_minification() {
    use crate::decode::{ParallelInput, ParallelRuntimeDecodeOutput, RuntimeDecodeOutput};
    struct Trial(bool);
    impl ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let path = std::path::PathBuf::from(
                std::env::var_os("TOWAVUE_MINIFY_REFERENCE").expect("reference"),
            );
            let window = event_loop
                .create_window(Window::default_attributes().with_visible(false))
                .expect("hidden window");
            let mut renderer = FrameRenderer::new(&window).expect("renderer");
            let mut input = ParallelInput::open(&path, &|| false).expect("input");
            let mut video = None;
            let _ = input.decode_hardware(
                &renderer.graphics_device(),
                towavue_core::MediaTime::from_nanoseconds(4_000_000_000),
                None,
                &|| false,
                |item| {
                    if let ParallelRuntimeDecodeOutput::Item(RuntimeDecodeOutput::Video(frame)) =
                        item
                    {
                        video = Some(frame);
                        false
                    } else {
                        true
                    }
                },
            );
            let frame = video.expect("hardware frame");
            assert_eq!((frame.width, frame.height), (3840, 2160));
            let mut draw = |w: u32, h: u32, inset: u32, uv| {
                let stride = w + 2 * inset;
                renderer
                    .resize_surface(stride, h + 2 * inset)
                    .expect("resize");
                renderer.clear([0., 0., 0., 1.]).expect("clear");
                let dest = egui::Rect::from_min_size(
                    egui::pos2(inset as f32, inset as f32),
                    egui::vec2(w as f32, h as f32),
                );
                renderer
                    .draw_hardware(&frame, dest, uv, None)
                    .expect("render frame");
                let data = pixels(&renderer);
                let mut out = Vec::with_capacity((w * h) as usize * 4);
                for row in data
                    .chunks_exact(stride as usize * 4)
                    .skip(inset as usize)
                    .take(h as usize)
                {
                    out.extend_from_slice(&row[inset as usize * 4..(inset + w) as usize * 4]);
                }
                out
            };
            let native = draw(3840, 2160, 0, FULL);
            for factor in [4, 8] {
                let (w, h) = (3840 / factor, 2160 / factor);
                let fit = draw(w, h, 0, FULL);
                let zoom = draw(w, h, 137, FULL);
                let clipped = draw(
                    w,
                    h,
                    1,
                    FULL.map(|p| UnitPoint {
                        x: p.x.max(1e-7),
                        y: p.y,
                    }),
                );
                let mut error = [0u64; 3];
                for (y, rows) in native.chunks_exact(3840 * 4 * factor as usize).enumerate() {
                    for x in 0..w as usize {
                        let mut sum = [0u32; 3];
                        for row in rows.as_chunks::<{ 3840 * 4 }>().0 {
                            let start = x * factor as usize * 4;
                            for p in row[start..start + factor as usize * 4].as_chunks::<4>().0 {
                                for c in 0..3 {
                                    sum[c] += u32::from(p[c]);
                                }
                            }
                        }
                        for (c, total) in sum.into_iter().enumerate() {
                            let expected =
                                ((total + factor * factor / 2) / (factor * factor)) as u8;
                            let index = (y * w as usize + x) * 4 + c;
                            for (i, image) in [&fit, &zoom, &clipped].iter().enumerate() {
                                error[i] += u64::from(expected.abs_diff(image[index]));
                            }
                        }
                    }
                }
                let mae = error.map(|e| e as f64 / f64::from(w * h * 3));
                eprintln!(
                    "VIDEO_MINIFY {w}x{h} mean absolute RGB errors (fit, zoom, clipped) {mae:?}"
                );
                assert!(mae.iter().all(|&e| e < 0.6));
            }
            self.0 = true;
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }
    let mut builder = EventLoop::builder();
    builder.with_any_thread(true);
    let mut trial = Trial(false);
    builder
        .build()
        .expect("event loop")
        .run_app(&mut trial)
        .expect("trial");
    assert!(trial.0);
}
