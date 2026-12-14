use super::*;
use winit::platform::windows::EventLoopBuilderExtWindows;

#[test]
#[ignore = "requires hidden D3D11; optional guide GPU readbacks"]
fn localized_guide_reaches_gpu() {
    let Some(_root) =
        crate::tests::isolated_test_root("guide::tests::visual::localized_guide_reaches_gpu")
    else {
        return;
    };
    struct Trial(bool);
    impl winit::application::ApplicationHandler for Trial {
        fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
            let window = event_loop
                .create_window(winit::window::Window::default_attributes().with_visible(false))
                .expect("hidden window");
            let mut renderer = towavue_runtime_windows::FrameRenderer::new(&window).expect("D3D11");
            let (width, height) = (480, 320);
            renderer.resize_surface(width, height).expect("surface");
            for language in [
                Language::English,
                Language::Japanese,
                Language::Russian,
                Language::Spanish,
            ] {
                let context = crate::fonts::test_context();
                assert!(crate::fonts::install(&context));
                context.global_style_mut(chrome::style);
                context.global_style_mut(|style| style.animation_time = 0.0);
                for page in 0..4 {
                    let guide = sample(language, page);
                    for pass in 0..4 {
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width as f32, height as f32),
                            )),
                            time: Some((page * 4 + pass) as f64 * 0.25),
                            max_texture_side: Some(renderer.max_texture_side()),
                            ..Default::default()
                        };
                        let output = context.run_ui(input, |ui| {
                            ui.painter().rect_filled(
                                ui.max_rect(),
                                0.0,
                                egui::Color32::from_rgb(67, 73, 78),
                            );
                            guide.show(&context);
                        });
                        renderer.clear([0.0, 0.0, 0.0, 1.0]).expect("clear");
                        renderer.render_ui(&context, output).expect("paint");
                        if pass == 3 {
                            let pixels = renderer.verification_surface_rgba().expect("readback");
                            if let Some(dir) = std::env::var_os("TOWAVUE_REFERENCE_RENDER_DIR") {
                                std::fs::write(
                                    PathBuf::from(dir)
                                        .join(format!("guide-{language:?}-{page}.rgba")),
                                    &pixels,
                                )
                                .expect("artifact");
                            }
                            assert!(
                                pixels
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .filter(|p| p[..3] == [0x75; 3])
                                    .count()
                                    > 500
                            );
                        }
                        renderer.present_surface().expect("Present");
                    }
                }
            }
            self.0 = true;
            event_loop.exit();
        }
        fn window_event(
            &mut self,
            _: &winit::event_loop::ActiveEventLoop,
            _: winit::window::WindowId,
            _: winit::event::WindowEvent,
        ) {
        }
    }
    let mut trial = Trial(false);
    let mut builder = winit::event_loop::EventLoop::builder();
    builder.with_any_thread(true);
    builder
        .build()
        .expect("event loop")
        .run_app(&mut trial)
        .expect("trial");
    assert!(trial.0);
}
