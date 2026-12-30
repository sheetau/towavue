use super::*;

impl ThumbnailView {
    pub(crate) fn seed_outline_fixture(&mut self, context: &Context, path: &Path) {
        let texture = context.load_texture(
            "outline fixture",
            egui::ColorImage::filled([72, 96], Color32::from_rgb(64, 150, 210)),
            Default::default(),
        );
        self.previews.insert(path.to_owned(), Ok((texture, None)));
    }
}

fn frame(
    strip: &mut ThumbnailView,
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
fn card_help_depends_on_the_visible_bracket_caption() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::grid_tests::card_help_depends_on_the_visible_bracket_caption",
    ) else {
        return;
    };
    for (index, name) in [
        "short.png".to_owned(),
        format!("{}.png", "wide-name-".repeat(20)),
    ]
    .into_iter()
    .enumerate()
    {
        let ctx = crate::fonts::test_context();
        ctx.global_style_mut(|style| {
            crate::chrome::style(style);
            style.interaction.tooltip_delay = 0.;
        });
        let path = root.join(&name);
        let snapshot = FolderSnapshot {
            folder_identity: towavue_core::ShellIdentity::new(vec![]),
            folder_path: root.clone(),
            items: vec![towavue_core::FolderMediaItem {
                identity: towavue_core::ShellIdentity::new(vec![]),
                path: path.clone(),
                kind: MediaKind::Image,
            }],
            sort_columns: vec![],
            source: towavue_core::FolderSnapshotSource::NaturalNameFallback,
            generation: 1,
            captured_at: std::time::SystemTime::now(),
        };
        let mut strip = ThumbnailView::new(
            PreviewCache::new(root.join(format!("cache-{index}"))).expect("cache"),
            || {},
        )
        .expect("strip");
        strip.seed_outline_fixture(&ctx, &path);
        for step in 0..3 {
            frame(&mut strip, &ctx, &snapshot, step as f64 * 0.1, vec![]);
        }
        let id = strip.card_paths[0].0;
        let center = ctx.read_response(id).expect("card").rect.center();
        let mut count = 0;
        for step in 3..10 {
            let output = frame(
                &mut strip,
                &ctx,
                &snapshot,
                step as f64 * 0.1,
                vec![egui::Event::PointerMoved(center)],
            )
            .1;
            count = output
                .shapes
                .iter()
                .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == name))
                .count();
        }
        assert_eq!(count, 1 + index, "{name}");
    }
}

#[test]
fn gallery_with_no_current_or_retained_card_marks_the_first_item() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::grid_tests::gallery_with_no_current_or_retained_card_marks_the_first_item",
    ) else {
        return;
    };
    let context = crate::fonts::test_context();
    let path = root.join("first.png");
    let snapshot = FolderSnapshot {
        folder_identity: towavue_core::ShellIdentity::new(vec![]),
        folder_path: root.to_owned(),
        items: vec![towavue_core::FolderMediaItem {
            identity: towavue_core::ShellIdentity::new(vec![]),
            path: path.clone(),
            kind: MediaKind::Image,
        }],
        sort_columns: vec![],
        source: towavue_core::FolderSnapshotSource::NaturalNameFallback,
        generation: 1,
        captured_at: std::time::SystemTime::now(),
    };
    let mut strip =
        ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
            .expect("strip");
    strip.seed_outline_fixture(&context, &path);
    for scope in [
        crate::thumbnail_menu::Scope::Gallery,
        crate::thumbnail_menu::Scope::GalleryFolder,
        crate::thumbnail_menu::Scope::ThumbnailView,
    ] {
        strip.browse_scope = scope;
        strip.selection = Some(root.join("removed.png"));
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960., 576.),
                )),
                ..Default::default()
            },
            |_| {
                strip.show_with_header(
                    &context,
                    context.content_rect(),
                    Some(&snapshot),
                    None,
                    true,
                    &mut Vec::new(),
                    0.,
                    context.content_rect(),
                );
            },
        );
        assert_eq!(strip.selection.as_ref(), Some(&path));
    }
}

#[test]
fn history_reorders_keep_the_slot_and_offset_until_explicit_reveal() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::grid_tests::history_reorders_keep_the_slot_and_offset_until_explicit_reveal",
    ) else {
        return;
    };
    let mut snapshot = FolderSnapshot {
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

    for grid in [true, false] {
        let context = crate::fonts::test_context();
        let mut strip = ThumbnailView::new(
            PreviewCache::new(root.join(format!("cache-{grid}"))).expect("cache"),
            || {},
        )
        .expect("strip");
        strip.browse_scope = crate::thumbnail_menu::Scope::Gallery;
        strip.grid_mode = grid;
        let paint = |strip: &mut ThumbnailView, snapshot: &FolderSnapshot, time| {
            strip.timeline = Some(std::sync::Arc::new(crate::gallery::Timeline::new(
                vec![Some((2026, 12, 23)); snapshot.items.len()],
            )));
            frame(strip, &context, snapshot, time, vec![]);
        };
        paint(&mut strip, &snapshot, 0.);
        strip.gallery_index = Some(9);
        strip.scroll_offset = 215.;
        strip.surrender_card_focus(Some(&context));
        paint(&mut strip, &snapshot, 0.1);
        let view = strip.take_view();
        snapshot.items.rotate_left(1);
        snapshot.generation += 1;
        strip.restore_view(view);
        paint(&mut strip, &snapshot, 0.2);
        assert_eq!(
            strip.selected_path(),
            Some(snapshot.items[9].path.as_path())
        );
        assert!((strip.scroll_offset - 215.).abs() < 1.);
        snapshot.items.rotate_left(1);
        snapshot.generation += 1;
        paint(&mut strip, &snapshot, 0.3);
        assert_eq!(
            strip.selected_path(),
            Some(snapshot.items[9].path.as_path())
        );
        assert!((strip.scroll_offset - 215.).abs() < 1.);
        let mut short = snapshot.clone();
        short.items.truncate(9);
        short.generation += 1;
        paint(&mut strip, &short, 0.4);
        assert_eq!(strip.selected_path(), Some(short.items[8].path.as_path()));
        strip.focus_current();
        paint(&mut strip, &short, 0.5);
        assert_eq!(strip.selected_path(), Some(short.items[0].path.as_path()));
    }
}

#[test]
fn grid_keeps_thumbnail_view_spacing_and_keyboard_target_through_scroll_and_tab_restore() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::grid_tests::grid_keeps_thumbnail_view_spacing_and_keyboard_target_through_scroll_and_tab_restore",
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
        let mut strip = ThumbnailView::new(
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
        assert_eq!(geometry.columns, 5);
        let card = |strip: &ThumbnailView, index| {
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
        assert!((first.center().x - 200.0).abs() < 0.001);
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
        for label in ["item-5.png", "6 / 100"] {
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
        assert_eq!(outlines.len(), 1);
        let outline = outlines[0];
        for (painted, frame, direction) in [
            (current.left(), outline.left(), -1.0),
            (current.right(), outline.right(), 1.0),
            (current.top(), outline.top(), -1.0),
            (current.bottom(), outline.bottom(), 1.0),
        ] {
            let covered = (painted * density - 0.5).ceil();
            assert_eq!((frame * density).round() - covered, 3.0 * direction);
        }
        let (_, returning) = frame(
            &mut strip,
            &context,
            &snapshot,
            0.61,
            vec![key(egui::Key::W)],
        );
        assert_eq!(caption_count(&returning, "item-0.png"), 1);
        assert_eq!(caption_count(&returning, "1 / 100"), 1);
        assert_eq!(caption_count(&returning, "item-5.png"), 0);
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
        assert!(actions.0.iter().any(|action| matches!(action, UiAction::OpenThumbnailViewMedia(path, false) if path == &snapshot.items[13 * geometry.columns].path)), "rapid navigation opens its offscreen target");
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
                        if rect.fill == crate::chrome::MUTED
                            && rect.rect.height() < 2.0
                            && rect.rect.left() > 900.0
                            && rect.rect.width() == crate::gallery_rail::WIDTH =>
                    {
                        Some(rect.rect.center().y)
                    }
                    _ => None,
                })
                .expect("gray focus marker")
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
            matches!(dragged.0.as_slice(), [UiAction::DragThumbnailViewFile(path,generation)]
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
        assert!(opened.0.iter().any(|a| matches!(a, UiAction::OpenThumbnailViewMedia(path, true) if path == &snapshot.items[0].path)), "grid middle-click retains background-tab opening");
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
        strip.grid_mode = false;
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
        strip.grid_mode = true;
        frame(&mut strip, &context, &snapshot, 3.4, vec![]);
        assert_eq!(strip.scroll_offset, strip.layout.center_offset(index));
        frame(&mut strip, &context, &snapshot, 3.41, vec![]);
        assert_eq!(strip.selection, selected);
        assert!((card(&strip, index).center().y - 288.0).abs() < 1.0);
    }
}

#[test]
fn grid_caption_stays_clear_of_the_rail_at_column_thresholds() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.set_pixels_per_point(density);
        let _ = context.run_ui(Default::default(), |ui| {
            for width in [160.0, 279.0, 420.0, 559.0, 560.0, 980.0, 1260.0] {
                let screen = Rect::from_min_size(egui::pos2(35.0, 0.0), egui::vec2(width, 480.0));
                let inset = screen.shrink(8.0);
                let geometry = grid::Grid::new(screen, inset);
                let rail = inset.right() - crate::gallery_rail::WIDTH;
                for aspect in [0.01, 0.75, 1.0, 3.0] {
                    let card =
                        geometry.rect(geometry.columns - 1, inset.min, egui::vec2(aspect, 1.0));
                    let left = card.left() - indicator::GAP;
                    let available = indicator::caption_width(left, rail);
                    assert!(available <= indicator::TEXT_WIDTH);
                    let text = indicator::caption(
                        ui,
                        "An exceptionally wide filename ".repeat(5),
                        available,
                        2,
                    );
                    assert_eq!(text.rows.len(), 2);
                    assert!(text.elided);
                    assert!(
                        left + text.mesh_bounds.right() < rail,
                        "{width} at {density}"
                    );
                }
                if geometry.columns > 1 {
                    let first = geometry.rect(0, inset.min, Vec2::splat(1.0));
                    assert_eq!(
                        indicator::caption_width(first.left() - indicator::GAP, rail),
                        indicator::TEXT_WIDTH
                    );
                }
            }
        });
    }
}

#[test]
fn grid_cells_match_gallery_pitch_and_preserve_end_padding() {
    for width in [220.0, 480.0, 960.0, 3840.0, 100_000.0] {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 720.0));
        let grid = grid::Grid::new(screen, screen.shrink(8.0));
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
            assert!((b.center().x - a.center().x - grid.cell - 20.0).abs() < 0.001);
        }
        for offset in [0.0, 500.0, 50_000.0] {
            let viewport = Rect::from_min_size(egui::pos2(0.0, offset), egui::vec2(width, 704.0));
            let visible = grid.visible(viewport, 50_000);
            if visible.start < 50_000 {
                assert!(visible.len() >= (3 * grid.columns).min(50_000 - visible.start));
            }
            assert_eq!(
                grid.columns,
                (((available + 20.0) / (grid.cell + 20.0)).floor() as usize).max(1)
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
                    let text =
                        indicator::caption(ui, name, indicator::TEXT_WIDTH, indicator::MAX_ROWS);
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

#[test]
fn secondary_sweep_survives_drag_and_tab_restore_until_an_outside_click() {
    let Some(root) = crate::tests::isolated_test_root(
        "thumbnail_view::grid_tests::secondary_sweep_survives_drag_and_tab_restore_until_an_outside_click",
    ) else {
        return;
    };
    let context = crate::fonts::test_context();
    let path = root.join("first.png");
    let mut snapshot = FolderSnapshot {
        folder_identity: towavue_core::ShellIdentity::new(vec![]),
        folder_path: root.to_owned(),
        items: vec![towavue_core::FolderMediaItem {
            identity: towavue_core::ShellIdentity::new(vec![]),
            path: path.clone(),
            kind: MediaKind::Image,
        }],
        sort_columns: vec![],
        source: towavue_core::FolderSnapshotSource::NaturalNameFallback,
        generation: 1,
        captured_at: std::time::SystemTime::now(),
    };
    let mut strip =
        ThumbnailView::new(PreviewCache::new(root.join("cache")).expect("cache"), || {})
            .expect("strip");
    strip.seed_outline_fixture(&context, &path);

    for other in ["second.png", "third.png"] {
        let mut item = snapshot.items[0].clone();
        item.path = root.join(other);
        strip.seed_outline_fixture(&context, &item.path);
        snapshot.items.push(item);
    }
    for i in 0..3 {
        frame(&mut strip, &context, &snapshot, i as f64 / 60., vec![]);
    }
    let point = |index| {
        let id = strip
            .card_paths
            .iter()
            .find(|(_, _, i)| *i == index)
            .expect("card")
            .0;
        context.read_response(id).expect("rect").rect.center()
    };
    let (a, b, c) = (point(0), point(1), point(2));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    use egui::Event::PointerMoved;
    frame(
        &mut strip,
        &context,
        &snapshot,
        0.1,
        vec![PointerMoved(b), button(b, true)],
    );
    frame(&mut strip, &context, &snapshot, 0.2, vec![PointerMoved(a)]);
    let (_, output) = frame(&mut strip, &context, &snapshot, 0.3, vec![button(a, false)]);
    for center in [a, b] {
        assert!(output.shapes.iter().any(|s|matches!(&s.shape, egui::Shape::Rect(r) if r.fill == crate::gallery_rail::thumb_color() && r.rect.center().distance(center)<0.1 && (r.rect.size()-Vec2::splat(layout::DIAMETER)).length()<0.1)));
    }
    assert!(!egui::Popup::is_any_open(&context));
    let paths = strip.selected_files(&path).expect("group");
    assert_eq!(paths, [path.clone(), root.join("second.png")]);
    assert_eq!(strip.selected_files(&paths[1]), Some(paths));
    let blank = egui::pos2(20., 20.);
    let end = blank + egui::vec2(60., 0.);
    let primary = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut strip,
        &context,
        &snapshot,
        0.4,
        vec![PointerMoved(blank), primary(blank, true)],
    );
    assert!(strip.selected_files(&path).is_some());
    frame(
        &mut strip,
        &context,
        &snapshot,
        0.45,
        vec![PointerMoved(end)],
    );
    frame(
        &mut strip,
        &context,
        &snapshot,
        0.5,
        vec![primary(end, false)],
    );
    assert!(strip.selected_files(&path).is_some());
    let view = strip.take_view();
    assert!(strip.selected_files(&path).is_none());
    strip.restore_view(view);
    snapshot.generation += 1;
    frame(&mut strip, &context, &snapshot, 0.6, vec![]);
    assert!(strip.selected_files(&path).is_some());
    snapshot.generation += 1;
    snapshot.items.swap(0, 1);
    frame(&mut strip, &context, &snapshot, 0.65, vec![]);
    assert_eq!(
        strip.selected_files(&path).expect("refreshed selection"),
        [root.join("second.png"), path.clone()]
    );
    frame(
        &mut strip,
        &context,
        &snapshot,
        0.7,
        vec![PointerMoved(c), button(c, true)],
    );
    assert!(strip.selected_files(&path).is_some());
    frame(&mut strip, &context, &snapshot, 0.8, vec![button(c, false)]);
    assert!(strip.selected_files(&path).is_none());
    assert!(!strip.clear_selection());
    // Dismiss the context menu opened by the outside click before the
    // next gesture. Ctrl belongs to the press, not movement or release.
    egui::Popup::close_all(&context);
    frame(&mut strip, &context, &snapshot, 0.85, vec![]);
    let sweep = |strip: &mut ThumbnailView, time: f64, start, end, ctrl: bool| {
        let mut press = button(start, true);
        if let egui::Event::PointerButton { modifiers, .. } = &mut press {
            modifiers.ctrl = ctrl;
        }
        frame(
            strip,
            &context,
            &snapshot,
            time,
            vec![PointerMoved(start), press],
        );
        frame(
            strip,
            &context,
            &snapshot,
            time + 0.05,
            vec![PointerMoved(end)],
        );
        frame(
            strip,
            &context,
            &snapshot,
            time + 0.1,
            vec![button(end, false)],
        );
    };
    sweep(&mut strip, 0.9, c, b, false);
    assert_eq!(
        strip.selected_files(&path).expect("last two cards"),
        [path.clone(), root.join("third.png")]
    );
    sweep(&mut strip, 1.1, a, b, true);
    assert_eq!(
        strip.selected_files(&path).expect("combined selection"),
        [
            root.join("second.png"),
            path.clone(),
            root.join("third.png")
        ]
    );
    // A plain sweep replaces the group. Picking up an unselected card
    // clears it immediately, before the OLE loop or any release.
    sweep(&mut strip, 1.3, a, b, false);
    assert_eq!(strip.selected_files(&path).expect("two files").len(), 2);
    frame(&mut strip, &context, &snapshot, 1.5, vec![PointerMoved(c)]);
    frame(&mut strip, &context, &snapshot, 1.6, vec![primary(c, true)]);
    let (actions, _) = frame(
        &mut strip,
        &context,
        &snapshot,
        1.7,
        vec![PointerMoved(c + egui::vec2(12., 0.))],
    );
    assert!(
        matches!(actions.as_slice(), [UiAction::DragThumbnailViewFile(hit, _)] if hit == &root.join("third.png"))
    );
    assert!(!strip.clear_selection());
}
