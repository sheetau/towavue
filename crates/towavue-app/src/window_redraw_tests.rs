use super::*;

#[test]
#[ignore = "requires a hidden native window and D3D11; no physical input"]
fn continuous_native_pointer_input_does_not_starve_coalesced_redraws() {
    continuous_input_trial(false);
}

#[test]
#[ignore = "requires a hidden native window and D3D11; controlled move notifications"]
fn continuous_move_notifications_keep_due_animation_rendering_without_idle_paint() {
    continuous_input_trial(true);
}

fn continuous_input_trial(native_move: bool) {
    let name = if native_move {
        "window_host::redraw_tests::continuous_move_notifications_keep_due_animation_rendering_without_idle_paint"
    } else {
        "window_host::redraw_tests::continuous_native_pointer_input_does_not_starve_coalesced_redraws"
    };
    let Some(_root) = crate::tests::isolated_test_root(name) else {
        return;
    };
    use towavue_runtime_windows::post_verification_cursor_move;
    use winit::platform::windows::EventLoopBuilderExtWindows;

    struct Trial {
        host: WindowHost,
        native_move: bool,
        moves: usize,
        redraws: usize,
        first_frame: Option<u64>,
        completed: bool,
        deadline: Instant,
    }
    impl ApplicationHandler<Event> for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            self.host.start_pending(event_loop, false);
            let app = self.host.windows.values_mut().next().expect("owner");
            assert_eq!(
                app.window.as_ref().expect("window").is_visible(),
                Some(false)
            );
            app.render_frame();
            if self.native_move {
                let caption = app.native_caption.as_ref().expect("caption");
                caption.verification_size_move(true);
                caption.set_move_redraw_deadline(Some(Instant::now()));
            }
            post_verification_cursor_move(app.window.as_ref().expect("window"), 20, 100);
        }

        fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
            if let Event::Window(_, AppEvent::Redraw) = &event {
                self.redraws += 1;
                if self.native_move {
                    // Maintain a real egui animation deadline on each rendered frame.
                    self.host
                        .windows
                        .values()
                        .next()
                        .expect("owner")
                        .ui_context
                        .as_ref()
                        .expect("UI")
                        .request_repaint();
                }
            }
            self.host.user_event(event_loop, event);
        }

        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            if matches!(event, WindowEvent::RedrawRequested) {
                // Exclude OS exposure/idle paint: the posted UI event must make progress.
                return;
            }
            let moved = matches!(event, WindowEvent::CursorMoved { .. });
            // Native cursor messages keep the OS queue nonempty. Feed their
            // coordinates through the production Moved handler in this control;
            // no desktop window or real pointer is moved by the test.
            let event = if self.native_move {
                if let WindowEvent::CursorMoved { position, .. } = event {
                    WindowEvent::Moved(position.cast::<i32>())
                } else {
                    event
                }
            } else {
                event
            };
            self.host.window_event(event_loop, id, event);
            if !moved {
                return;
            }
            self.moves += 1;
            let app = self.host.windows.values_mut().next().expect("owner");
            let frame = app.ui_context.as_ref().expect("UI").cumulative_frame_nr();
            let first = *self.first_frame.get_or_insert(frame);
            // Repeated requests in one dispatch must not flood the posted event queue.
            if !self.native_move {
                for _ in 0..100 {
                    app.request_redraw();
                }
            }
            if self.moves == 200 {
                assert!(
                    frame - first >= 50,
                    "paint must progress before input drains"
                );
                assert!(self.redraws <= self.moves + 10, "requests must coalesce");
                // A pending event for a retired window must be harmless.
                app.exit_requested = true;
                self.host.remove_closed();
                self.completed = true;
                event_loop.exit();
                event_loop.set_control_flow(ControlFlow::Poll);
            } else {
                // Keep a posted input message waiting at all times, ahead of idle WM_PAINT.
                post_verification_cursor_move(
                    app.window.as_ref().expect("window"),
                    20 + self.moves as i16,
                    100,
                );
            }
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            assert!(Instant::now() < self.deadline, "native redraw deadline");
            if self.completed {
                event_loop.exit();
                event_loop.set_control_flow(ControlFlow::Poll);
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(self.deadline));
            }
        }
    }
    let mut builder = EventLoop::<Event>::with_user_event();
    builder.with_any_thread(true);
    configure_mouse_input(&mut builder);
    let event_loop = builder.build().expect("native event loop");
    let mut trial = Trial {
        host: WindowHost::new(None, Some(event_loop.create_proxy())).expect("host"),
        native_move,
        moves: 0,
        redraws: 0,
        first_frame: None,
        completed: false,
        deadline: Instant::now() + Duration::from_secs(15),
    };
    event_loop.run_app(&mut trial).expect("native input burst");
    assert!(trial.completed);
}

#[test]
#[ignore = "requires a hidden native window, D3D11 and the silent m1 derivative"]
fn saturated_playback_yields_to_the_native_queue_between_frames() {
    let Some(root) = crate::tests::isolated_test_root(
        "window_host::redraw_tests::saturated_playback_yields_to_the_native_queue_between_frames",
    ) else {
        return;
    };
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let video = root.join("silent.mp4");
    let ffmpeg =
        PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg")).join("bin/ffmpeg.exe");
    assert!(
        crate::tests::hidden_command(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4")
            )
            .args(["-an", "-c:v", "copy"])
            .arg(&video)
            .status()
            .expect("silent fixture")
            .success()
    );

    struct Trial {
        host: WindowHost,
        frames: usize,
        consecutive: usize,
        longest: usize,
        deadline: Instant,
    }
    impl Trial {
        fn frame(&mut self, event_loop: &ActiveEventLoop) {
            if Instant::now() >= self.deadline {
                event_loop.set_control_flow(ControlFlow::Poll);
                event_loop.exit();
                return;
            }
            // Model a fixed display slower than the 30 fps stream. Every
            // render frees a decoder slot before the next message is pumped.
            std::thread::sleep(Duration::from_millis(36));
            self.frames += 1;
            self.consecutive += 1;
            self.longest = self.longest.max(self.consecutive);
            if self.frames >= 32 {
                event_loop.exit();
                event_loop.set_control_flow(ControlFlow::Poll);
            }
        }
    }
    impl ApplicationHandler<Event> for Trial {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            self.host.start_pending(event_loop, false);
            let app = self.host.windows.values().next().expect("owner");
            assert_eq!(
                app.window.as_ref().expect("hidden window").is_visible(),
                Some(false)
            );
        }
        fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
            let posted = matches!(&event, Event::Window(_, AppEvent::Redraw));
            self.host.user_event(event_loop, event);
            if posted {
                self.frame(event_loop);
            }
        }
        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            let paint = matches!(event, WindowEvent::RedrawRequested);
            self.host.window_event(event_loop, id, event);
            if paint {
                self.frame(event_loop);
            }
        }
        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            self.consecutive = 0;
            if event_loop.exiting() {
                return;
            }
            if Instant::now() >= self.deadline {
                event_loop.set_control_flow(ControlFlow::Poll);
                event_loop.exit();
                return;
            }
            event_loop.set_control_flow(earliest_wait(
                self.host.prepare_wait(),
                ControlFlow::WaitUntil(self.deadline),
            ));
        }
    }
    let mut builder = EventLoop::<Event>::with_user_event();
    builder.with_any_thread(true);
    configure_mouse_input(&mut builder);
    let event_loop = builder.build().expect("native event loop");
    let mut trial = Trial {
        host: WindowHost::new(Some(video), Some(event_loop.create_proxy())).expect("host"),
        frames: 0,
        consecutive: 0,
        longest: 0,
        deadline: Instant::now() + Duration::from_secs(20),
    };
    event_loop.run_app(&mut trial).expect("saturated playback");
    let app = trial.host.windows.values().next().expect("playing window");
    assert_eq!(app.state, PlaybackState::Playing);
    eprintln!(
        "frames={} longest sequence without yielding={}",
        trial.frames, trial.longest
    );
    assert!(
        trial.frames >= 32 && trial.longest < 16,
        "posted renders monopolized the pump"
    );
}
