use super::*;

impl Filmstrip {
    pub(crate) fn seed_grid_preview(
        &mut self,
        context: &Context,
        path: &Path,
        size: [usize; 2],
        duration: Option<Duration>,
    ) {
        let texture = context.load_texture(
            "grid fixture",
            egui::ColorImage::filled(size, Color32::from_rgb(64, 150, 210)),
            Default::default(),
        );
        self.previews
            .insert(path.to_owned(), Ok((texture, duration)));
    }
}

fn frame(
    strip: &mut Filmstrip,
    context: &Context,
    snapshot: &FolderSnapshot,
    time: f64,
    events: Vec<egui::Event>,
) -> (Vec<UiAction>, egui::FullOutput) {
    let mut actions = Vec::new();
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 576.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        },
        |_| {
            strip.show_with_header(
                context,
                context.content_rect(),
                Some(snapshot),
                Some(&snapshot.items[0].path),
                true,
                &mut actions,
                0.0,
                context.content_rect(),
            )
        },
    );
    (actions, output)
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn grid_keeps_filmstrip_spacing_and_keyboard_target_through_scroll_and_tab_restore() {
    let Some(root) = crate::tests::isolated_test_root(
        "filmstrip::grid_tests::grid_keeps_filmstrip_spacing_and_keyboard_target_through_scroll_and_tab_restore",
    ) else {
        return;
    };
    let snapshot = FolderSnapshot {
        folder_identity: towavue_core::ShellIdentity::new(vec![]),
        folder_path: root.clone(),
        items: (0..100)
            .map(|index| towavue_core::FolderMediaItem {
                identity: towavue_core::ShellIdentity::new(vec![]),
                path: root.join(format!("item-{index}.png")),
                kind: MediaKind::Image,
            })
            .collect(),
        sort_columns: vec![],
        source: towavue_core::FolderSnapshotSource::NaturalNameFallback,
        generation: 1,
        captured_at: std::time::SystemTime::now(),
    };
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.set_pixels_per_point(density);
        context.global_style_mut(crate::chrome::style);
        let mut strip = Filmstrip::new(
            PreviewCache::new(root.join(format!("cache-{density}"))).expect("cache"),
            || {},
        )
        .expect("strip");
        let texture = context.load_texture(
            "grid",
            egui::ColorImage::filled([80, 160], Color32::WHITE),
            Default::default(),
        );
        let current_texture = texture.id();
        strip
            .previews
            .insert(snapshot.items[0].path.clone(), Ok((texture, None)));
        for step in 0..3 {
            frame(&mut strip, &context, &snapshot, step as f64 / 60.0, vec![]);
        }
        let geometry = strip.layout.grid.expect("production grid");
        assert_eq!(geometry.columns, 6);
        let card = |strip: &Filmstrip, index| {
            let id = strip
                .card_paths
                .iter()
                .find(|(_, _, i)| *i == index)
                .expect("card")
                .0;
            context.read_response(id).expect("response").rect
        };
        let first = card(&strip, 0);
        assert!((first.size().length() - layout::DIAMETER).abs() < 0.001);
        assert!((first.center().x - 155.0).abs() < 0.001);
        assert!((first.center().y - 152.0).abs() < 0.001);
        frame(
            &mut strip,
            &context,
            &snapshot,
            0.1,
            vec![egui::Event::PointerMoved(first.center())],
        );
        frame(&mut strip, &context, &snapshot, 0.5, vec![]);
        assert_eq!(card(&strip, 0), first, "hover never zooms the frame");
        let (_, moved) = frame(
            &mut strip,
            &context,
            &snapshot,
            0.6,
            vec![key(egui::Key::S)],
        );
        assert_eq!(
            strip.selection.as_ref(),
            Some(&snapshot.items[geometry.columns].path)
        );
        let caption_count = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter()
            .filter(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)).count()
        };
        for label in ["item-0.png", "1 / 100"] {
            assert_eq!(caption_count(&moved, label), 0, "{label}");
        }
        for label in ["item-6.png", "7 / 100"] {
            assert_eq!(caption_count(&moved, label), 1, "{label}");
        }
        // The current file keeps its outline as keyboard focus moves and the grid scrolls.
        let outlines: Vec<_> = moved
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.stroke.color == crate::chrome::FOREGROUND
                        && rect.rect.width() > crate::gallery_rail::WIDTH =>
                {
                    assert_eq!(rect.fill, Color32::TRANSPARENT);
                    assert_eq!(rect.stroke.width, 1.0);
                    assert_eq!(rect.stroke_kind, egui::StrokeKind::Outside);
                    Some(rect.rect)
                }
                _ => None,
            })
            .collect();
        assert!(!moved.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(r) if r.fill == crate::gallery_rail::thumb_color()
                && r.rect.width() > crate::gallery_rail::WIDTH)));
        let current = moved
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == current_texture => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .expect("current thumbnail");
        assert_eq!(outlines, [current.expand(3.0 / density)]);
        let (_, returning) = frame(
            &mut strip,
            &context,
            &snapshot,
            0.61,
            vec![key(egui::Key::W)],
        );
        assert_eq!(caption_count(&returning, "item-0.png"), 1);
        assert_eq!(caption_count(&returning, "1 / 100"), 1);
        assert_eq!(caption_count(&returning, "item-6.png"), 0);
        assert_eq!(strip.selection.as_ref(), Some(&snapshot.items[0].path));
        frame(
            &mut strip,
            &context,
            &snapshot,
            0.615,
            vec![key(egui::Key::ArrowDown)],
        );
        let actions = frame(
            &mut strip,
            &context,
            &snapshot,
            0.62,
            (0..12)
                .map(|_| key(egui::Key::ArrowDown))
                .chain([key(egui::Key::Enter)])
                .collect(),
        );
        assert!(actions.0.iter().any(|action| matches!(action, UiAction::OpenFilmstripMedia(path, false) if path == &snapshot.items[13 * geometry.columns].path)), "rapid navigation opens its offscreen target");
        assert!(strip.card_paths.len() <= VISIBLE_PREVIEW_LIMIT);
        let destination = strip.layout.center_offset(13 * geometry.columns);
        assert!(strip.scroll_offset < destination);
        let view = strip.take_view();
        assert_eq!(
            view.offset, destination,
            "tab handoff stores the pending destination"
        );
        strip.restore_view(view);
        frame(&mut strip, &context, &snapshot, 1.0, vec![]);
        assert!((strip.scroll_offset - destination).abs() < 0.01);
        assert_eq!(
            strip.selection.as_ref(),
            Some(&snapshot.items[13 * geometry.columns].path)
        );
        let before = strip.scroll_offset;
        let mut refreshed = snapshot.clone();
        refreshed.generation += 1;
        let focus_y = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == crate::chrome::FOREGROUND
                            && rect.rect.left() > 900.0
                            && rect.rect.width() == crate::gallery_rail::WIDTH =>
                    {
                        Some(rect.rect.center().y)
                    }
                    _ => None,
                })
                .expect("white focus marker")
        };
        let before_marker = focus_y(&frame(&mut strip, &context, &refreshed, 1.1, vec![]).1);
        assert_eq!(
            strip.scroll_offset, before,
            "folder refresh does not recenter"
        );
        strip.reveal_current();
        let moving_marker = focus_y(&frame(&mut strip, &context, &snapshot, 1.2, vec![]).1);
        assert!(
            moving_marker < before_marker && moving_marker > 8.0 + 1.0 / density,
            "filename reveal animates the focus marker"
        );
        assert!(strip.scroll_offset > 0.0 && strip.scroll_offset < before);
        for step in 0..60 {
            frame(
                &mut strip,
                &context,
                &snapshot,
                1.3 + step as f64 / 60.0,
                vec![],
            );
        }
        assert_eq!(strip.scroll_offset, 0.0);
        // Grid thumbnails start a file drag while the button is still held.
        let start = card(&strip, 0).center();
        let end = start - egui::vec2(0.0, 100.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &mut strip,
            &context,
            &snapshot,
            3.0,
            vec![egui::Event::PointerMoved(start)],
        );
        frame(
            &mut strip,
            &context,
            &snapshot,
            3.02,
            vec![button(start, true)],
        );
        let dragged = frame(
            &mut strip,
            &context,
            &snapshot,
            3.04,
            vec![egui::Event::PointerMoved(end)],
        );
        let released = frame(
            &mut strip,
            &context,
            &snapshot,
            3.06,
            vec![button(end, false)],
        );
        assert!(
            matches!(dragged.0.as_slice(), [UiAction::DragFilmstripFile(path,generation)]
            if path == &snapshot.items[0].path && *generation == snapshot.generation)
        );
        assert!(released.0.is_empty());
        assert_eq!(
            strip.scroll_offset, 0.0,
            "thumbnail drag leaves the grid still"
        );
        let target = card(&strip, 0).center();
        let mut click = vec![egui::Event::PointerMoved(target)];
        for pressed in [true, false] {
            click.push(egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Middle,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let opened = frame(&mut strip, &context, &snapshot, 3.12, click);
        assert!(opened.0.iter().any(|a| matches!(a, UiAction::OpenFilmstripMedia(path, true) if path == &snapshot.items[0].path)), "grid middle-click retains background-tab opening");
        // Both orientations preserve focused identity, and old tab offsets are
        // translated when a global layout change happened while the tab was away.
        frame(
            &mut strip,
            &context,
            &snapshot,
            3.2,
            vec![key(egui::Key::S)],
        );
        let selected = strip.selection.clone();
        let saved = strip.take_view();
        strip.mode = Mode::Row;
        strip.restore_view(saved);
        let (_, horizontal) = frame(&mut strip, &context, &snapshot, 3.3, vec![]);
        assert_eq!(strip.selection, selected);
        assert!(strip.layout.grid.is_none());
        let index = strip
            .layout
            .index(selected.as_deref().expect("selection"))
            .expect("index");
        assert_eq!(strip.scroll_offset, strip.layout.center_offset(index));
        // read_response outside the pass may retain the preceding hit-test rect.
        frame(&mut strip, &context, &snapshot, 3.31, vec![]);
        assert!((card(&strip, index).center().x - 480.0).abs() < 1.0);
        assert!(horizontal.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == crate::chrome::FOREGROUND && r.rect.bottom() > 530.0 && r.rect.height() == crate::gallery_rail::WIDTH && r.rect.width() < 2.0)), "horizontal position rail");
        strip.mode = Mode::Grid;
        frame(&mut strip, &context, &snapshot, 3.4, vec![]);
        assert_eq!(strip.scroll_offset, strip.layout.center_offset(index));
        frame(&mut strip, &context, &snapshot, 3.41, vec![]);
        assert_eq!(strip.selection, selected);
        assert!((card(&strip, index).center().y - 288.0).abs() < 1.0);
        let saved = strip.take_view();
        strip.mode = Mode::Names;
        strip.restore_view(saved);
        frame(&mut strip, &context, &snapshot, 3.5, vec![]);
        assert_eq!(strip.selection, selected);
        assert_eq!(strip.scroll_offset, strip.layout.center_offset(index));
        frame(
            &mut strip,
            &context,
            &snapshot,
            3.51,
            vec![key(egui::Key::W)],
        );
        assert_eq!(
            strip.selection.as_ref(),
            Some(&snapshot.items[index - strip.layout.grid.expect("filename grid").columns].path)
        );
    }
}

#[test]
fn filename_grid_fits_mixed_aspects_and_keeps_all_captions_on_hover() {
    let Some(root) = crate::tests::isolated_test_root(
        "filmstrip::grid_tests::filename_grid_fits_mixed_aspects_and_keeps_all_captions_on_hover",
    ) else {
        return;
    };
    let names = [
        "縦長の写真と非常に長い日本語のファイル名".repeat(4) + ".png",
        "wide.mp4".into(),
        "square.png".into(),
        "horizontal_unbroken_filename".repeat(4) + ".png",
    ];
    let snapshot = FolderSnapshot {
        folder_identity: towavue_core::ShellIdentity::new(vec![]),
        folder_path: root.clone(),
        items: names
            .iter()
            .map(|name| towavue_core::FolderMediaItem {
                identity: towavue_core::ShellIdentity::new(vec![]),
                path: root.join(name),
                kind: MediaKind::from_path(Path::new(name)).expect("fixture media"),
            })
            .collect(),
        sort_columns: vec![],
        source: towavue_core::FolderSnapshotSource::NaturalNameFallback,
        generation: 1,
        captured_at: std::time::SystemTime::now(),
    };
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.set_pixels_per_point(density);
        let mut strip = Filmstrip::new(
            PreviewCache::new(root.join(format!("cache-{density}"))).expect("cache"),
            || {},
        )
        .expect("strip");
        strip.mode = Mode::Names;
        for (index, size) in [[40, 80], [160, 40], [80, 80], [150, 100]]
            .into_iter()
            .enumerate()
        {
            strip.seed_grid_preview(
                &context,
                &snapshot.items[index].path,
                size,
                (index == 1).then_some(Duration::from_secs(61)),
            );
        }
        for step in 0..3 {
            frame(&mut strip, &context, &snapshot, step as f64 / 60.0, vec![]);
        }
        let grid = strip.layout.grid.expect("filename grid");
        assert_eq!(
            (grid.columns, grid.cell, grid.image_height()),
            (5, 120.0, 80.0)
        );
        assert_eq!(grid.padding(), GALLERY_GAP);
        let cards: Vec<_> = strip
            .card_paths
            .iter()
            .map(|(id, _, _)| context.read_response(*id).expect("card").rect)
            .collect();
        let (_, output) = frame(
            &mut strip,
            &context,
            &snapshot,
            0.2,
            vec![egui::Event::PointerMoved(cards[1].center())],
        );
        assert_eq!(strip.selection.as_ref(), Some(&snapshot.items[1].path));
        let text: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => Some(t),
                _ => None,
            })
            .collect();
        for (index, expected) in [(40.0, 80.0), (120.0, 30.0), (80.0, 80.0), (120.0, 80.0)]
            .into_iter()
            .enumerate()
        {
            let card = cards[index];
            assert!((card.size() - egui::vec2(expected.0, expected.1)).length() < 0.01);
            assert!((card.center().x - 200.0 - 140.0 * index as f32).abs() < 0.01);
            let labels: Vec<_> = text
                .iter()
                .filter(|t| t.galley.text() == names[index])
                .collect();
            assert_eq!(labels.len(), 1);
            let label = labels[0];
            assert!((label.pos.x - card.center().x).abs() < 1.0);
            assert!((label.pos.y - card.bottom() - indicator::GAP).abs() < 1.0);
            assert_eq!(label.galley.job.halign, egui::Align::Center);
            assert!(label.galley.size().x <= grid.cell + 1.0);
            if index == 0 || index == 3 {
                assert_eq!(label.galley.rows.len(), 3);
                assert!(label.galley.elided);
                assert!(label.galley.rows[1].pos.y - label.galley.rows[0].pos.y >= 16.0);
            }
        }
        assert!(text.iter().any(|t| t.galley.text()
            == format_time(media_time(Duration::from_secs(61)))
            && cards[1].contains(t.pos)));
        assert!(!text.iter().any(|t| t.galley.text().contains(" / ")));
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Path(p) if p.points.len() == 3))
        );
        let outlines: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.stroke.color == crate::chrome::FOREGROUND => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(outlines, [cards[0].expand(3.0 / density)]);
    }
}

#[test]
fn grid_cells_match_gallery_pitch_and_preserve_end_padding() {
    for width in [96.0, 220.0, 480.0, 960.0, 3840.0, 100_000.0] {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 720.0));
        let grid = grid::Grid::new(screen, screen.shrink(8.0), false);
        let names = grid::Grid::new(screen, screen.shrink(8.0), true);
        let size = egui::vec2(15.0, 10.0);
        let first = names.rect(0, egui::Pos2::ZERO, size);
        let next = names.rect(names.columns, egui::Pos2::ZERO, size);
        assert!((next.top() - first.bottom() - 90.0).abs() < 0.01);
        if names.columns > 1 {
            let right = names.rect(1, egui::Pos2::ZERO, size);
            assert!((right.left() - first.right() - 20.0).abs() < 0.01);
        }
        let last = names.rect(96, egui::Pos2::ZERO, egui::vec2(15.0, 10.0));
        assert!((last.width() - grid.cell).abs() < 0.01);
        assert!((last.height() - grid.cell * 10.0 / 15.0).abs() < 0.01);
        let caption_bottom = last.bottom() + indicator::GAP + 3.0 * 17.0;
        assert!((names.height(97) - caption_bottom - GALLERY_GAP).abs() < 0.01);
        let count = 97;
        for index in [0, count - 1] {
            let offset = grid.offset(index, count);
            let rect = grid.rect(index, egui::pos2(0.0, -offset), Vec2::splat(1.0));
            let row = index / grid.columns;
            let top = grid.padding() + row as f32 * grid.pitch();
            assert_eq!(grid.padding(), grid::END_PADDING);
            assert!((rect.center().y + offset - top - grid.cell * 0.5).abs() < 0.01);
            if index == count - 1 {
                assert!((grid.height(count) - top - grid.cell - grid::END_PADDING).abs() < 0.01);
            }
        }
        let available = (width - 2.0 * gallery_minimum_inset(width)).max(1.0);
        assert_eq!(grid.cell, layout::DIAMETER.min(available));
        if grid.columns > 1 {
            let a = grid.rect(0, egui::Pos2::ZERO, Vec2::splat(1.0));
            let b = grid.rect(1, egui::Pos2::ZERO, Vec2::splat(1.0));
            assert!((b.center().x - a.center().x - grid.cell - layout::GAP).abs() < 0.001);
        }
        for offset in [0.0, 500.0, 50_000.0] {
            let viewport = Rect::from_min_size(egui::pos2(0.0, offset), egui::vec2(width, 704.0));
            let visible = grid.visible(viewport, 50_000);
            if visible.start < 50_000 {
                assert!(visible.len() >= (3 * grid.columns).min(50_000 - visible.start));
            }
            assert_eq!(
                grid.columns,
                (((available + layout::GAP) / (grid.cell + layout::GAP)).floor() as usize).max(1)
            );
        }
        let a = grid.rect(0, egui::Pos2::ZERO, egui::vec2(1.0, 20.0));
        let b = grid.rect(0, egui::Pos2::ZERO, egui::vec2(20.0, 1.0));
        assert!(a.center().distance(b.center()) < 0.001);
        let next = grid.rect(grid.columns, egui::Pos2::ZERO, egui::vec2(1.0, 20.0));
        assert!((next.center().y - a.center().y - (GALLERY_CELL_SIZE + GALLERY_GAP)).abs() < 0.001);
        for density in [1.0, 1.25, 2.0] {
            let ctx = crate::fonts::test_context();
            ctx.set_pixels_per_point(density);
            let _ = ctx.run_ui(Default::default(), |ui| {
                for name in [
                    "A long file name with several words ".repeat(4),
                    "縦長の写真".repeat(10),
                    "abcdefghij".repeat(10),
                ] {
                    let text = ui
                        .painter()
                        .layout_job(indicator::caption(name, indicator::MAX_ROWS));
                    assert_eq!(text.rows.len(), 2);
                    assert!(text.elided);
                    let bottom = a.bottom()
                        + indicator::GAP
                        + indicator::TEXT_GAP
                        + text.mesh_bounds.bottom();
                    assert!(
                        bottom <= next.top(),
                        "caption bottom {bottom}, next row {next:?} at {density}"
                    );
                }
            });
        }
    }
}
