use super::*;

pub(super) fn assert_drop_client_position(
    window: &Window,
    requested: winit::dpi::PhysicalPosition<i32>,
    release: winit::dpi::PhysicalPosition<i32>,
) {
    let inner = window.inner_position().expect("position");
    let outer = window.outer_position().expect("outer position");
    let size = window.outer_size();
    let inset = (inner.x - outer.x, inner.y - outer.y);
    let area = towavue_runtime_windows::monitor_work_area((release.x, release.y))
        .expect("drop monitor work area");
    // The grab origin is exact only when the new window fits there. Check the
    // edge correction independently, including a portrait/narrow desktop.
    let expected = winit::dpi::PhysicalPosition::new(
        (requested.x - inset.0)
            .max(area.0)
            .min((area.2 - size.width as i32).max(area.0))
            + inset.0,
        (requested.y - inset.1)
            .max(area.1)
            .min((area.3 - size.height as i32).max(area.1))
            + inset.1,
    );
    assert_eq!(
        inner, expected,
        "drop must respect the grab origin and work area: size={size:?}, work={area:?}"
    );
}

#[test]
fn drop_window_clamp_handles_taskbars_negative_desktops_and_oversized_windows() {
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    for (point, size, area, expected) in [
        ((100, 80), (960, 576), (0, 0, 1920, 1032), (100, 80)),
        ((1910, 1022), (960, 576), (0, 0, 1920, 1032), (960, 456)),
        ((178, 138), (960, 576), (0, 0, 1080, 1872), (120, 138)),
        ((-100, -100), (960, 576), (0, 40, 1920, 1080), (0, 40)),
        (
            (-2400, 100),
            (1920, 1152),
            (-2560, -245, 0, 1355),
            (-2400, 100),
        ),
        (
            (-100, 1000),
            (1920, 1152),
            (-2560, -245, 0, 1355),
            (-1920, 203),
        ),
        ((0, 0), (960, 576), (1920, -406, 3000, 1514), (1920, 0)),
        ((500, 500), (960, 576), (0, 0, 480, 300), (0, 0)),
        (
            (i32::MAX, i32::MIN),
            (u32::MAX, u32::MAX),
            (-2560, -245, 0, 1355),
            (-2560, -245),
        ),
    ] {
        let actual = window_open::clamp_window_position(
            PhysicalPosition::new(point.0, point.1),
            PhysicalSize::new(size.0, size.1),
            area,
        );
        assert_eq!((actual.x, actual.y), expected);
    }
}

pub(super) fn finish_child(host: &mut WindowHost, key: WindowKey) -> &mut WindowApplication {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        tests::drain_captured(host);
        let app = host.windows.get_mut(&key).expect("child");
        app.finish_image_load();
        app.poll_audio();
        app.load_next_frame();
        app.render_frame();
        let ready = match app.media_kind.expect("child media") {
            MediaKind::Image => !app.image_loading,
            MediaKind::Video => app
                .session
                .as_ref()
                .is_some_and(|session| session.current_video_time().is_some()),
            MediaKind::Audio => app
                .session
                .as_ref()
                .and_then(PlaybackSession::audio_position)
                .is_some_and(|position| position > MediaTime::ZERO),
        };
        if ready || app.state == PlaybackState::Faulted {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "child loading deadline: {:?} {:?}",
            app.state,
            app.playback_error
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    host.windows.get_mut(&key).expect("child")
}
