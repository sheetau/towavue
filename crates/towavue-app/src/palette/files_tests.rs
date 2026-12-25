use super::tests::{key, open_frame_at, picker_text};
use super::*;

#[test]
fn picker_operators_are_editable_and_preserve_file_expressions() {
    use FileSearchScope::*;
    let mut palette = CommandPalette::default();
    palette.open_files(true);
    assert_eq!(palette.query, "folder: ");
    assert_eq!(palette.file_query(), None);
    palette.open_current(true);
    assert_eq!(palette.query, "@ folder: ");
    for (query, scope, terms) in [
        ("", RecursiveEntries, None),
        ("folder:", RecursiveFolders, None),
        ("Folder: Cats", RecursiveFolders, Some("cats")),
        ("@ folder: ", CurrentFolders, Some("")),
        ("folder: @cats", CurrentFolders, Some("cats")),
        ("@folder: cats", CurrentFolders, Some("cats")),
        (":cats", CurrentFolders, Some("cats")),
        ("@cats", CurrentEntries, Some("cats")),
        ("@ folder:cats", CurrentEntries, Some("folder:cats")),
        ("folder:cats", RecursiveEntries, Some("folder:cats")),
        ("C:/media", RecursiveEntries, Some("c:/media")),
        ("\"@cats\"", RecursiveEntries, Some("\"@cats\"")),
        (
            "\"folder: cats\"",
            RecursiveEntries,
            Some("\"folder: cats\""),
        ),
        (">open", RecursiveEntries, None),
    ] {
        palette.query = query.into();
        assert_eq!(palette.search_scope(), scope, "{query}");
        assert_eq!(palette.file_query().as_deref(), terms, "{query}");
    }
    palette.open_everything(false);
    palette.query = "folder: @Cats".into();
    assert_eq!(palette.file_query().as_deref(), Some("folder: @Cats"));
    assert_eq!(palette.search_scope(), Everything);
}

#[test]
fn mixed_results_keep_file_order_then_deduplicate_and_open_folders() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult};
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    let paths = [
        "C:/media/cat.png",
        "C:/media/cat.wav",
        "C:/media/cat-old",
        "C:/media/cat.jpg",
    ]
    .map(PathBuf::from);
    let result = FileSearchResult {
        request: FileSearchRequest {
            root: "C:/media".into(),
            query: "cat".into(),
            scope: FileSearchScope::RecursiveEntries,
        },
        paths: paths.to_vec(),
        folders: paths[2..].iter().cloned().collect(),
        matches: 4,
        skipped: 0,
        error: None,
    };
    let mut palette = CommandPalette::default();
    palette.open_files(false);
    let frame = |palette: &mut CommandPalette, events| {
        open_frame_at(
            &context,
            palette,
            OpenSources {
                files: &paths[..1],
                folders: &paths[2..3],
                search: Some(&result),
                ..Default::default()
            },
            events,
            (egui::vec2(800.0, 600.0), 0.0, 1.0),
        )
    };
    for _ in 0..3 {
        frame(&mut palette, vec![]);
    }
    assert_eq!(palette.selected_path.as_ref(), Some(&paths[0]));
    frame(
        &mut palette,
        vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
    );
    assert_eq!(palette.selected_path.as_ref(), Some(&paths[2]));
    palette.open_files(false);
    palette.query = "cat".into();
    for _ in 0..3 {
        frame(&mut palette, vec![]);
    }
    for (index, path) in paths.iter().enumerate() {
        if index > 0 {
            frame(
                &mut palette,
                vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
            );
        }
        assert_eq!(palette.selected_path.as_ref(), Some(path));
    }
    assert_eq!(
        frame(
            &mut palette,
            vec![key(egui::Key::Enter, egui::Modifiers::ALT)]
        )
        .1,
        [Choice::Open(RecentAction::Open(
            paths[3].clone(),
            RecentKind::Folder,
            OpenTarget::Replace
        ))]
    );
}

#[test]
fn file_expressions_keep_recent_priority_and_enter_uses_the_filtered_path() {
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    let paths = [
        "C:/Media/alpha cat.png",
        "C:/Media/alpha dog.mp4",
        "C:/Media/beta.wav",
    ]
    .map(PathBuf::from);
    let sources = OpenSources {
        files: &paths,
        ..Default::default()
    };
    let mut palette = CommandPalette::default();
    palette.open_files(false);
    for (query, selected) in [
        ("alpha image:|video:", Some(0)),
        ("!<alpha image:>", Some(1)),
        ("folder:C:/Media ext:wav", Some(2)),
        ("\"alpha cat\"", Some(0)),
        ("<image:", None),
    ] {
        palette.query = query.into();
        palette.selected_path = None;
        for _ in 0..3 {
            open_frame_at(
                &context,
                &mut palette,
                sources,
                vec![],
                (egui::vec2(800.0, 500.0), 0.0, 1.0),
            );
        }
        assert_eq!(
            palette.selected_path.as_ref(),
            selected.map(|index| &paths[index]),
            "{query}"
        );
        let choices = open_frame_at(
            &context,
            &mut palette,
            sources,
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
            (egui::vec2(800.0, 500.0), 0.0, 1.0),
        )
        .1;
        let expected: Vec<_> = selected
            .map(|index| {
                Choice::Open(RecentAction::Open(
                    paths[index].clone(),
                    RecentKind::File,
                    OpenTarget::Tab,
                ))
            })
            .into_iter()
            .collect();
        assert_eq!(choices, expected, "{query}");
    }
}

#[test]
fn file_icons_follow_the_setting_and_folder_icons_are_always_visible() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult, FileSearchScope};
    for enabled in [false, true] {
        for (folders, scope) in [
            (false, None),
            (true, None),
            (false, Some(FileSearchScope::RecursiveEntries)),
            (false, Some(FileSearchScope::CurrentEntries)),
            (true, Some(FileSearchScope::CurrentFolders)),
        ] {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.global_style_mut(crate::chrome::style);
            crate::tab_icons::set(&context, enabled);
            let files = [PathBuf::from("C:/media/first.png")];
            let mut palette = CommandPalette::default();
            palette.open_files(folders);
            let search = scope.map(|scope| {
                if scope == FileSearchScope::RecursiveEntries {
                    palette.query = "first".into();
                } else {
                    palette.open_current(folders);
                }
                FileSearchResult {
                    request: FileSearchRequest {
                        root: "C:/media".into(),
                        query: palette.file_query().expect("search"),
                        scope,
                    },
                    paths: files.to_vec(),
                    folders: Default::default(),
                    matches: 1,
                    skipped: 0,
                    error: None,
                }
            });
            let history = if search.is_some() {
                &[][..]
            } else {
                &files[..]
            };
            let sources = OpenSources {
                files: history,
                folders: history,
                search: search.as_ref(),
                ..Default::default()
            };
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                output = open_frame_at(
                    &context,
                    &mut palette,
                    sources,
                    vec![],
                    (egui::vec2(600.0, 400.0), 0.0, 1.0),
                )
                .0;
            }
            let text = picker_text(&output, "first.png").expect("file label").0;
            let icon = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh)
                    if mesh.calc_bounds().right() < text.pos.x
                        && (mesh.calc_bounds().center().y
                            - (text.pos.y + text.galley.size().y * 0.5))
                            .abs()
                            < 2.0 =>
                {
                    Some(mesh)
                }
                _ => None,
            });
            assert_eq!(
                icon.is_some(),
                enabled || folders,
                "folders={folders} scope={scope:?}"
            );
            if let Some(icon) = icon {
                assert!(icon.calc_bounds().right() < text.pos.x);
                let row = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("test fixture")
                    .nodes
                    .iter()
                    .find(|(_, node)| {
                        node.role() == egui::accesskit::Role::Button
                            && node
                                .label()
                                .is_some_and(|label| label.contains("first.png"))
                    })
                    .and_then(|(_, node)| node.bounds())
                    .expect("file row");
                assert!(
                    (icon.calc_bounds().left()
                        - row.x0 as f32
                        - f32::from(crate::chrome::ITEM_PADDING))
                    .abs()
                        < 1.0,
                    "icon shares the ordinary label inset"
                );
                if folders {
                    continue;
                }
                let color = egui::Color32::from_rgb(0x14, 0x7e, 0xff);
                let color = color.gamma_multiply(f32::from(icon.vertices[0].color.a()) / 255.0);
                assert!(
                    icon.vertices.iter().all(|vertex| vertex.color == color),
                    "icon colors: {:?}, expected {color:?}",
                    icon.vertices
                );
            }
        }
    }
}

#[test]
fn only_the_enter_target_has_selected_text_while_another_row_is_hovered() {
    for mode in 0..3 {
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(|style| {
            crate::chrome::style(style);
            style.animation_time = 0.0;
            style.interaction.tooltip_delay = 60.0;
        });
        let paths = vec![
            PathBuf::from("C:/media/first.png"),
            PathBuf::from("C:/media/second.png"),
        ];
        let mut palette = CommandPalette::default();
        if mode != 0 {
            palette.open_files(mode == 2);
        }
        let sources = OpenSources {
            files: &paths,
            folders: &paths,
            ..Default::default()
        };
        let frame = |palette: &mut CommandPalette, events| {
            open_frame_at(
                &context,
                palette,
                sources,
                events,
                (egui::vec2(600.0, 400.0), 0.0, 1.0),
            )
        };
        for _ in 0..20 {
            frame(&mut palette, vec![]);
        }
        let selected = if mode == 0 { "Open file" } else { "first.png" };
        let other = if mode == 0 {
            "Toggle fullscreen"
        } else {
            "second.png"
        };
        let output = frame(&mut palette, vec![]).0;
        let point = picker_text(&output, other).expect("other row").0.pos + egui::vec2(10.0, 5.0);
        for _ in 0..3 {
            frame(&mut palette, vec![egui::Event::PointerMoved(point)]);
        }
        let output = frame(&mut palette, vec![egui::Event::PointerMoved(point)]).0;
        let color = |label| {
            let shape = picker_text(&output, label).expect("row label").0;
            let color = shape.galley.job.sections[0].format.color;
            shape
                .override_text_color
                .unwrap_or(if color == egui::Color32::PLACEHOLDER {
                    shape.fallback_color
                } else {
                    color
                })
        };
        let selected_color = color(selected);
        let hovered_color = color(other);
        assert_eq!(selected_color, crate::chrome::FOREGROUND);
        assert_eq!(hovered_color, crate::chrome::MUTED);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.rect.contains(point) && rect.fill == crate::chrome::FLOATING_BACKGROUND)));
        let expected = if mode == 0 {
            Choice::Command(CommandId::OpenFile)
        } else {
            Choice::Open(RecentAction::Open(
                paths[0].clone(),
                if mode == 2 {
                    RecentKind::Folder
                } else {
                    RecentKind::File
                },
                OpenTarget::Tab,
            ))
        };
        assert_eq!(
            frame(
                &mut palette,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)]
            )
            .1,
            [expected]
        );
    }
}

#[test]
fn current_prefixes_exclude_history_and_stale_scopes_and_keep_open_modifiers() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult, FileSearchScope};
    for (prefix, scope, kind) in [
        ('@', FileSearchScope::CurrentEntries, RecentKind::File),
        (':', FileSearchScope::CurrentFolders, RecentKind::Folder),
    ] {
        let context = crate::fonts::test_context();
        let mut palette = CommandPalette::default();
        palette.open_files(true);
        palette.query = prefix.to_string();
        assert_eq!(palette.file_query(), Some(String::new()));
        let history = vec![PathBuf::from("C:/elsewhere/history.png")];
        let mut result = FileSearchResult {
            folders: Default::default(),
            request: FileSearchRequest {
                root: "C:/media".into(),
                query: String::new(),
                scope: FileSearchScope::RecursiveEntries,
            },
            paths: vec![PathBuf::from("C:/media/current.png")],
            matches: 1,
            skipped: 0,
            error: None,
        };
        let frame = |palette: &mut CommandPalette, result: &FileSearchResult, events| {
            open_frame_at(
                &context,
                palette,
                OpenSources {
                    files: &history,
                    folders: &history,
                    search: Some(result),
                    ..Default::default()
                },
                events,
                (egui::vec2(600.0, 400.0), 0.0, 1.0),
            )
        };
        frame(&mut palette, &result, vec![]);
        assert!(
            palette.selected_path.is_none(),
            "scope transition must not show stale rows"
        );
        result.request.scope = scope;
        for _ in 0..3 {
            frame(&mut palette, &result, vec![]);
        }
        assert_eq!(palette.selected_path.as_ref(), result.paths.first());
        for (modifiers, target) in [
            (egui::Modifiers::NONE, OpenTarget::Tab),
            (egui::Modifiers::CTRL, OpenTarget::Window),
            (egui::Modifiers::ALT, OpenTarget::Replace),
        ] {
            assert_eq!(
                frame(
                    &mut palette,
                    &result,
                    vec![key(egui::Key::Enter, modifiers)]
                )
                .1,
                [Choice::Open(RecentAction::Open(
                    result.paths[0].clone(),
                    kind,
                    target
                ))]
            );
        }
    }
}

#[test]
fn japanese_file_search_preserves_paths_modifiers_and_remove_targets() {
    for density in [1.0, 1.25, 2.0] {
        for folders in [false, true] {
            for size in [egui::vec2(600.0, 400.0), egui::vec2(240.0, 180.0)] {
                let context = crate::localization::test_ui::japanese_context(density);
                let paths = [
                    PathBuf::from("C:/media/日本語{original}.png"),
                    PathBuf::from("C:/media/second.png"),
                ];
                let sources = OpenSources {
                    files: &paths,
                    folders: &paths,
                    ..Default::default()
                };
                let mut palette = CommandPalette::default();
                palette.open_files(folders);
                let frame = |palette: &mut CommandPalette, events| {
                    open_frame_at(&context, palette, sources, events, (size, 0.0, density))
                };
                for _ in 0..4 {
                    assert!(frame(&mut palette, vec![]).1.is_empty());
                }
                let output = frame(&mut palette, vec![]).0;
                let search_label = if folders {
                    "フォルダーを検索"
                } else {
                    "ファイルとフォルダーを検索"
                };
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                let query = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some(search_label))
                    .expect("localized query");
                assert_eq!(
                    query.0,
                    egui::Id::new("command-palette-query").accesskit_id()
                );
                let group = if folders {
                    "フォルダー"
                } else {
                    "最近開いた項目"
                };
                let (text, _) = picker_text(&output, group).expect("translated inline group");
                if size.x >= 600.0 {
                    assert!(
                        !text.galley.elided,
                        "{group} at {size:?}, density {density}"
                    );
                }
                // Compact rows intentionally shorten secondary groups before filenames.
                // The complete target remains available to accessibility and hover help.
                assert!(tree.nodes.iter().any(|(_, node)| {
                    node.label() == Some(paths[0].to_string_lossy().as_ref())
                }));
                let remove_label = format!("最近開いた履歴から削除: {}", paths[0].display());
                let remove = button_rect(&output, &remove_label);
                assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(remove));
                assert!(text.pos.x + text.galley.size().x <= remove.left());
                for (modifiers, target) in [
                    (egui::Modifiers::CTRL, OpenTarget::Window),
                    (egui::Modifiers::ALT, OpenTarget::Replace),
                ] {
                    assert_eq!(
                        frame(&mut palette, vec![key(egui::Key::Enter, modifiers)]).1,
                        [Choice::Open(RecentAction::Open(
                            paths[0].clone(),
                            if folders {
                                RecentKind::Folder
                            } else {
                                RecentKind::File
                            },
                            target,
                        ))]
                    );
                }
                let output = frame(&mut palette, vec![]).0;
                let action = crate::localization::test_ui::action(&output, &remove_label, None);
                assert_eq!(
                    frame(&mut palette, vec![action]).1,
                    [Choice::Open(RecentAction::Remove(
                        paths[0].clone(),
                        if folders {
                            RecentKind::Folder
                        } else {
                            RecentKind::File
                        },
                    ))]
                );
                assert_eq!(palette.selected_path.as_ref(), None);
                assert_eq!(
                    frame(
                        &mut palette,
                        vec![key(egui::Key::Enter, egui::Modifiers::ALT)]
                    )
                    .1,
                    [Choice::Open(RecentAction::Open(
                        paths[1].clone(),
                        if folders {
                            RecentKind::Folder
                        } else {
                            RecentKind::File
                        },
                        OpenTarget::Replace,
                    ))]
                );
            }
        }
    }
}

#[test]
fn japanese_command_search_displays_translated_result_and_executes_original_id() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        if !crate::fonts::install(&context) {
            eprintln!(
                "SKIP Japanese glyph qualification: no installed Japanese UI font; command search remains checked"
            );
        }
        context.enable_accesskit();
        context.global_style_mut(crate::chrome::style);
        crate::localization::set_language(&context, towavue_core::localization::Language::Japanese);
        let mut palette = CommandPalette {
            query: ">ファイルを開く".into(),
            ..Default::default()
        };
        let frame = |palette: &mut CommandPalette, events| {
            open_frame_at(
                &context,
                palette,
                OpenSources::default(),
                events,
                (egui::vec2(600.0, 400.0), 0.0, density),
            )
        };
        for _ in 0..4 {
            assert!(frame(&mut palette, vec![]).1.is_empty());
        }
        let output = frame(&mut palette, vec![]).0;
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text().contains("ファイルを開く") && !text.galley.elided)));
        assert!(button_rect(&output, "ファイルを開く").width() > 0.0);
        assert_eq!(
            frame(
                &mut palette,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)]
            )
            .1,
            [Choice::Command(CommandId::OpenFile)]
        );
    }
}

fn button_rect(output: &egui::FullOutput, label: &str) -> egui::Rect {
    let tree = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree");
    let bounds = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| {
            panic!(
                "missing button {label}: {:?}",
                tree.nodes
                    .iter()
                    .filter_map(|(_, n)| n.label())
                    .collect::<Vec<_>>()
            )
        })
        .1
        .bounds()
        .expect("bounds");
    // The root supplies the pixel-scale transform; node bounds are logical points.
    egui::Rect::from_min_max(
        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
    )
}

fn button_position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
    button_rect(output, label).center()
}

#[test]
fn file_and_folder_rows_remove_without_opening_and_keep_inline_labels_in_bounds() {
    for folders in [false, true] {
        for size in [egui::vec2(600.0, 400.0), egui::vec2(240.0, 180.0)] {
            for density in [1.0, 1.25, 2.0] {
                for batched in [false, true] {
                    let context = crate::fonts::test_context();
                    context.enable_accesskit();
                    context.global_style_mut(|style| {
                        style.animation_time = 0.0;
                        style.interaction.tooltip_delay = 60.0;
                    });
                    let mut palette = CommandPalette::default();
                    palette.open_files(folders);
                    let paths = [
                        PathBuf::from("C:/media/one.png"),
                        PathBuf::from("C:/media/two.png"),
                    ];
                    let sources = OpenSources {
                        files: &paths,
                        folders: &paths,
                        ..Default::default()
                    };
                    let layout = (size, 0.0, density);
                    let frame = |palette: &mut CommandPalette, events| {
                        open_frame_at(&context, palette, sources, events, layout)
                    };
                    let mut output = egui::FullOutput::default();
                    for _ in 0..5 {
                        output = frame(&mut palette, vec![]).0;
                    }
                    let group = if folders {
                        "FOLDERS"
                    } else {
                        "RECENTLY OPENED"
                    };
                    let name = picker_text(&output, "one.png").expect("name").0;
                    let label = picker_text(&output, group).expect("category heading").0;
                    assert!(label.pos.y + label.galley.size().y <= name.pos.y);
                    assert_eq!(
                        label.galley.job.sections[0].format.color,
                        crate::chrome::FAINT
                    );
                    let remove_label =
                        format!("Remove from Recently Opened: {}", paths[0].display());
                    let pos = button_position(&output, &remove_label);
                    assert!(label.pos.x + label.galley.size().x <= pos.x - 10.0);
                    let press = |pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::CTRL,
                    };
                    let choices = if batched {
                        frame(
                            &mut palette,
                            vec![egui::Event::PointerMoved(pos), press(true), press(false)],
                        )
                        .1
                    } else {
                        frame(
                            &mut palette,
                            vec![egui::Event::PointerMoved(pos), press(true)],
                        );
                        frame(&mut palette, vec![press(false)]).1
                    };
                    assert_eq!(
                        choices,
                        [Choice::Open(RecentAction::Remove(
                            paths[0].clone(),
                            if folders {
                                RecentKind::Folder
                            } else {
                                RecentKind::File
                            }
                        ))]
                    );
                    for _ in 0..4 {
                        output = frame(&mut palette, vec![]).0;
                    }
                    assert!(
                        picker_text(&output, "one.png").is_none(),
                        "stale source snapshots cannot restore the row"
                    );
                    assert_eq!(palette.selected_path, Some(paths[1].clone()));
                    assert!(
                        picker_text(&output, group).is_some(),
                        "first remaining row owns its group label"
                    );
                    assert_eq!(
                        frame(
                            &mut palette,
                            vec![key(egui::Key::Enter, egui::Modifiers::ALT)]
                        )
                        .1,
                        [Choice::Open(RecentAction::Open(
                            paths[1].clone(),
                            if folders {
                                RecentKind::Folder
                            } else {
                                RecentKind::File
                            },
                            OpenTarget::Replace
                        ))]
                    );
                }
            }
        }
    }
}

#[test]
fn search_result_dismissal_is_query_local_and_recent_results_stay_deduplicated() {
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(|style| style.interaction.tooltip_delay = 60.0);
    let mut palette = CommandPalette::default();
    palette.open_files(false);
    palette.query = "image".into();
    let recent = vec![PathBuf::from("C:/media/image-old.png")];
    let result = towavue_runtime_windows::FileSearchResult {
        folders: Default::default(),
        request: towavue_runtime_windows::FileSearchRequest {
            scope: towavue_runtime_windows::FileSearchScope::RecursiveEntries,
            root: "C:/media".into(),
            query: "image".into(),
        },
        paths: vec![recent[0].clone(), PathBuf::from("C:/media/image-new.png")],
        matches: 2,
        skipped: 0,
        error: None,
    };
    let sources = OpenSources {
        files: &recent,
        search: Some(&result),
        ..Default::default()
    };
    let frame = |palette: &mut CommandPalette, events| {
        open_frame_at(
            &context,
            palette,
            sources,
            events,
            (egui::vec2(600.0, 400.0), 0.0, 1.0),
        )
    };
    for _ in 0..5 {
        frame(&mut palette, vec![]);
    }
    let output = frame(
        &mut palette,
        vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
    )
    .0;
    assert_eq!(palette.selected_path, Some(result.paths[1].clone()));
    assert!(picker_text(&output, "RECENTLY OPENED").is_some());
    assert!(picker_text(&output, "FILE RESULTS").is_some());
    let label = format!("Dismiss search result: {}", result.paths[1].display());
    let pos = button_position(&output, &label);
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut palette,
        vec![egui::Event::PointerMoved(pos), press(true)],
    );
    assert!(
        frame(&mut palette, vec![press(false)]).1.is_empty(),
        "dismissing a scan hit must not request history removal"
    );
    for _ in 0..4 {
        frame(&mut palette, vec![]);
    }
    assert_eq!(palette.selected_path, Some(recent[0].clone()));
    assert!(picker_text(&frame(&mut palette, vec![]).0, "image-new.png").is_none());
    frame(&mut palette, vec![egui::Event::Text("x".into())]);
    frame(
        &mut palette,
        vec![key(egui::Key::Backspace, egui::Modifiers::NONE)],
    );
    let output = frame(&mut palette, vec![]).0;
    assert!(picker_text(&output, "image-new.png").is_some());
    assert_eq!(output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "image-old.png")).count(), 1);
}

#[test]
fn filename_priority_and_full_row_background_survive_hover_and_selection() {
    for folders in [false, true] {
        for density in [1.0, 1.25, 2.0] {
            for width in [240.0, 600.0] {
                for long in [false, true] {
                    let context = crate::fonts::test_context();
                    context.enable_accesskit();
                    context.global_style_mut(|style| {
                        crate::chrome::style(style);
                        style.animation_time = 0.0;
                        style.interaction.tooltip_delay = 60.0;
                    });
                    let name = if long {
                        "long-filename-".repeat(20) + ".png"
                    } else {
                        "2026-09-18_holiday_photo_0123.png".into()
                    };
                    let parent =
                        "C:/long-parent-directory/".to_owned() + &"nested-directory/".repeat(30);
                    let paths = [
                        PathBuf::from(format!("{parent}{name}")),
                        PathBuf::from(format!("{parent}second.png")),
                    ];
                    let sources = OpenSources {
                        files: &paths,
                        folders: &paths,
                        ..Default::default()
                    };
                    let mut palette = CommandPalette::default();
                    palette.open_files(folders);
                    let render = |palette: &mut CommandPalette, events| {
                        open_frame_at(
                            &context,
                            palette,
                            sources,
                            events,
                            (egui::vec2(width, 400.0), 0.0, density),
                        )
                        .0
                    };
                    let mut output = render(&mut palette, vec![]);
                    for _ in 0..4 {
                        output = render(&mut palette, vec![]);
                    }
                    let rect = |output: &egui::FullOutput, path: &Path| {
                        let tree = output
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .expect("tree");
                        let bounds = tree
                            .nodes
                            .iter()
                            .find(|(_, node)| node.label() == Some(path.to_string_lossy().as_ref()))
                            .expect("path")
                            .1
                            .bounds()
                            .expect("bounds");
                        egui::Rect::from_min_max(
                            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                        )
                    };
                    let body = rect(&output, &paths[0]);
                    let (label, clip) = picker_text(&output, &name).expect("filename");
                    let label_pos = label.pos;
                    assert!(label.galley.size().x <= body.width() * 0.8 + 1.0 / density);
                    if long {
                        assert!(label.galley.elided);
                        // Folder and file rows both reserve the leading icon and inset.
                        let text_width = body.right() - label.pos.x;
                        assert!(
                            label.galley.size().x > text_width * 0.6,
                            "filename receives priority over the long parent: {body:?}, {label_pos:?}, {text_width}, {:?}",
                            label.galley.size()
                        );
                    } else if width == 600.0 {
                        assert!(
                            !label.galley.elided,
                            "fitting filename must remain complete"
                        );
                    }
                    assert!(
                        clip.contains_rect(egui::Rect::from_min_size(
                            label.pos,
                            label.galley.size()
                        ))
                    );
                    let assert_background =
                        |output: &egui::FullOutput, body: egui::Rect, label: &str| {
                            let point = button_position(output, label);
                            let full = egui::Rect::from_min_max(
                                body.min,
                                body.max
                                    + egui::vec2(
                                        crate::chrome::ICON_SIZE
                                            + f32::from(
                                                crate::chrome::ITEM_PADDING
                                                    + crate::chrome::PADDING,
                                            ),
                                        0.0,
                                    ),
                            );
                            assert!(
                                output.shapes.iter().any(|shape| matches!(&shape.shape,
                            egui::Shape::Rect(painted) if (painted.fill == crate::chrome::FLOATING_BACKGROUND || painted.fill == crate::chrome::SURFACE)
                                && painted.rect.min.distance(full.min) < 0.1
                                && painted.rect.max.distance(full.max) < 0.1
                                && painted.rect.contains(point)
                                && painted.stroke == egui::Stroke::NONE)),
                                "background includes the independent removal button"
                            );
                        };
                    assert_background(
                        &output,
                        body,
                        &format!("Remove from Recently Opened: {}", paths[0].display()),
                    );
                    let second = rect(&output, &paths[1]);
                    let before = picker_text(&output, "second.png").expect("second").0.pos;
                    let hovered = egui::Rect::from_min_max(
                        second.min,
                        second.max
                            - egui::vec2(
                                crate::chrome::ICON_SIZE + crate::chrome::PADDING as f32,
                                0.0,
                            ),
                    );
                    let assert_rect = |actual: egui::Rect, expected: egui::Rect| {
                        assert!(
                            actual.min.distance(expected.min) <= 1.0 / density
                                && actual.max.distance(expected.max) <= 1.0 / density,
                            "close-slot geometry within one physical pixel: {actual:?} != {expected:?}"
                        );
                    };
                    for point in [
                        second.center(),
                        second.right_center() - egui::vec2(11.0, 0.0),
                    ] {
                        render(&mut palette, vec![egui::Event::PointerMoved(point)]);
                        output = render(&mut palette, vec![]);
                        assert_rect(rect(&output, &paths[1]), hovered);
                        assert!(
                            picker_text(&output, "second.png")
                                .expect("second")
                                .0
                                .pos
                                .distance(before)
                                <= 1.0 / density
                        );
                        assert!(
                            picker_text(&output, &name)
                                .expect("first")
                                .0
                                .pos
                                .distance(label_pos)
                                <= 1.0 / density
                        );
                        assert_background(
                            &output,
                            rect(&output, &paths[1]),
                            &format!("Remove from Recently Opened: {}", paths[1].display()),
                        );
                    }
                    output = render(
                        &mut palette,
                        vec![
                            egui::Event::PointerGone,
                            key(egui::Key::ArrowDown, egui::Modifiers::NONE),
                        ],
                    );
                    assert_rect(rect(&output, &paths[1]), hovered);
                    assert_background(
                        &output,
                        rect(&output, &paths[1]),
                        &format!("Remove from Recently Opened: {}", paths[1].display()),
                    );
                    output = render(
                        &mut palette,
                        vec![key(egui::Key::ArrowUp, egui::Modifiers::NONE)],
                    );
                    assert_rect(rect(&output, &paths[1]), second);
                }
            }
        }
    }
}

#[test]
fn command_history_returns_hidden_removal_width_and_keeps_removal_independent() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        context.global_style_mut(|style| {
            crate::chrome::style(style);
            style.animation_time = 0.0;
            style.scroll_animation = egui::style::ScrollAnimation::none();
            style.interaction.tooltip_delay = 60.0;
        });
        let mut palette = CommandPalette::default();
        let history = [CommandId::OpenFile, CommandId::OpenFolder];
        let sources = OpenSources {
            commands: &history,
            ..Default::default()
        };
        let render = |palette: &mut CommandPalette, events| {
            open_frame_at(
                &context,
                palette,
                sources,
                events,
                (egui::vec2(600.0, 400.0), 0.0, density),
            )
        };
        let mut output = egui::FullOutput::default();
        for _ in 0..5 {
            output = render(&mut palette, vec![]).0;
        }
        let title = command_definitions()
            .iter()
            .find(|definition| definition.id == CommandId::OpenFolder)
            .expect("folder command")
            .title;
        let bounds = |output: &egui::FullOutput| {
            let tree = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree");
            let bounds = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(title))
                .expect("row")
                .1
                .bounds()
                .expect("bounds");
            egui::Rect::from_min_max(
                egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
            )
        };
        let idle = bounds(&output);
        render(&mut palette, vec![egui::Event::PointerMoved(idle.center())]);
        output = render(&mut palette, vec![]).0;
        let hovered = bounds(&output);
        assert!(
            (idle.width()
                - hovered.width()
                - 2.0 * (crate::chrome::ICON_SIZE + crate::chrome::PADDING as f32))
                .abs()
                <= 1.0 / density
        );
        let gear = button_rect(&output, &format!("Configure keybinding: {title}"));
        let remove = button_rect(&output, &format!("Remove {title} from Recently Used"));
        assert_eq!(gear.size(), egui::Vec2::splat(crate::chrome::ICON_SIZE));
        assert_eq!(remove.size(), egui::Vec2::splat(crate::chrome::ICON_SIZE));
        let tree = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("tree");
        let bar = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == egui::accesskit::Role::ScrollBar)
            .expect("scrollbar")
            .1
            .bounds()
            .expect("scrollbar bounds");
        assert!(
            f64::from(remove.right()) <= bar.x0 + 1.0 / f64::from(density),
            "the scrollbar occupies popup padding beyond actions at {density}: {remove:?}, {bar:?}"
        );
        assert!((gear.left() - hovered.right() - 5.0).abs() < 0.01);
        assert!((remove.left() - gear.right() - 5.0).abs() < 0.01);
        let shortcut =
            crate::shortcuts::defaults().label(CommandId::OpenFolder, CommandContext::default());
        let last_key = shortcut.split(['+', ' ']).next_back().expect("last key");
        // Open file and Open folder can end in the same key. Measure the
        // hovered command's own outline against its gear, not another row.
        let key_center = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == last_key && hovered.contains(t.pos) => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("hovered shortcut keycap");
        let cap = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(cap)
                    if cap.stroke.color == crate::chrome::KEYCAP_BORDER
                        && cap.rect.contains(key_center) =>
                {
                    Some(cap.rect)
                }
                _ => None,
            })
            .expect("shortcut outline");
        assert!((gear.left() - cap.right() - 5.0).abs() <= 1.0 / density);
        // The exposed portion still invokes removal, before the bar scrolls it away.
        let point = egui::pos2(remove.left() + 2.0, remove.center().y);
        render(&mut palette, vec![egui::Event::PointerMoved(point)]);
        let click = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(&mut palette, vec![click(true)]);
        let choices = render(&mut palette, vec![click(false)]).1;
        assert_eq!(
            choices,
            [Choice::RemoveCommand(CommandId::OpenFolder)],
            "exposed action at {density}: {remove:?}, {bar:?}"
        );
        let overlap = egui::pos2((bar.x0 + bar.x1) as f32 * 0.5, remove.center().y);
        render(&mut palette, vec![egui::Event::PointerMoved(overlap)]);
        for pressed in [true, false] {
            let choices = render(
                &mut palette,
                vec![egui::Event::PointerButton {
                    pos: overlap,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            )
            .1;
            assert!(choices.is_empty(), "scrollbar owns clicks over row actions");
        }
    }
}

#[test]
fn palette_gear_configures_available_commands_and_omits_unavailable_commands() {
    for density in [1.0, 1.25, 2.0] {
        for command in [CommandId::OpenFile, CommandId::TogglePause] {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.global_style_mut(|style| {
                crate::chrome::style(style);
                style.animation_time = 0.0;
                style.interaction.tooltip_delay = 60.0;
            });
            let definition = command_definitions()
                .iter()
                .find(|item| item.id == command)
                .expect("command");
            let mut palette = CommandPalette {
                query: format!(">{}", definition.title),
                ..Default::default()
            };
            let frame = |palette: &mut CommandPalette, events| {
                open_frame_at(
                    &context,
                    palette,
                    OpenSources::default(),
                    events,
                    (egui::vec2(600.0, 400.0), 0.0, density),
                )
            };
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                output = frame(&mut palette, vec![]).0;
            }
            if command == CommandId::TogglePause {
                let tree = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree");
                assert!(
                    !tree
                        .nodes
                        .iter()
                        .any(|(_, node)| node.label() == Some(definition.title))
                );
                assert_ne!(palette.selected_command, Some(command));
                continue;
            }
            assert_eq!(
                frame(
                    &mut palette,
                    vec![key(egui::Key::Enter, egui::Modifiers::CTRL)]
                )
                .1,
                [Choice::Configure(command)]
            );
            let body = button_rect(&output, definition.title);
            frame(&mut palette, vec![egui::Event::PointerMoved(body.center())]);
            output = frame(&mut palette, vec![]).0;
            let label = format!("Configure keybinding: {}", definition.title);
            let gear = button_rect(&output, &label);
            assert_eq!(gear.size(), egui::Vec2::splat(crate::chrome::ICON_SIZE));
            assert!(
                (gear.left() - button_rect(&output, definition.title).right() - 5.0).abs() < 0.01
            );
            let tree = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("tree");
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(&label))
                .expect("gear");
            assert!(
                !node.is_disabled(),
                "available commands support editing their binding"
            );
            assert!(!tree.nodes.iter().any(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Remove "))
            }));
            frame(&mut palette, vec![egui::Event::PointerMoved(gear.center())]);
            let click = |pressed| egui::Event::PointerButton {
                pos: gear.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            assert!(frame(&mut palette, vec![click(true)]).1.is_empty());
            assert_eq!(
                frame(&mut palette, vec![click(false)]).1,
                [Choice::Configure(command)]
            );
        }
    }
}

#[test]
fn current_search_status_replaces_one_category_with_shared_heading_style() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult, FileSearchScope};
    for folders in [false, true] {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.global_style_mut(crate::chrome::style);
            let mut palette = CommandPalette::default();
            palette.open_current(folders);
            let mut result = FileSearchResult {
                folders: Default::default(),
                request: FileSearchRequest {
                    root: "C:/media".into(),
                    query: String::new(),
                    scope: if folders {
                        FileSearchScope::CurrentFolders
                    } else {
                        FileSearchScope::CurrentEntries
                    },
                },
                paths: vec![PathBuf::from("C:/media/example.png")],
                matches: 1,
                skipped: 0,
                error: None,
            };
            for state in 0..4 {
                if state == 1 {
                    result.matches = 2000;
                }
                if state == 2 {
                    result.paths.clear();
                    result.matches = 0;
                }
                let sources = OpenSources {
                    search: (state != 3).then_some(&result),
                    can_search: state == 3,
                    ..Default::default()
                };
                let mut output = egui::FullOutput::default();
                for _ in 0..3 {
                    output = open_frame_at(
                        &context,
                        &mut palette,
                        sources,
                        vec![],
                        (egui::vec2(600.0, 400.0), 0.0, density),
                    )
                    .0;
                }
                let headings: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.galley.job.sections.first().is_some_and(|section| {
                                section.format.color == crate::chrome::FAINT
                            }) =>
                        {
                            Some(text)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(headings.len(), 1, "state={state}, folders={folders}");
                assert_eq!(
                    headings[0].galley.job.sections[0].format.font_id.size,
                    crate::chrome::TEXT_SM
                );
                let label = headings[0].galley.text();
                if state == 0 {
                    assert!(label.contains("IN CURRENT FOLDER"));
                } else {
                    assert_ne!(label, label.to_uppercase());
                }
            }
        }
    }
}

#[test]
fn everything_keeps_index_order_and_opens_folders_with_media_extensions_as_folders() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult, FileSearchScope};
    let context = crate::fonts::test_context();
    crate::tab_icons::set(&context, false);
    let mut palette = CommandPalette::default();
    palette.open_everything(false);
    palette.query = "Folder: | ext:PNG".into();
    assert_eq!(palette.file_query().as_deref(), Some("Folder: | ext:PNG"));
    let folder = PathBuf::from("C:/index/album.png");
    let file = PathBuf::from("C:/index/A.png");
    let result = FileSearchResult {
        request: FileSearchRequest {
            root: PathBuf::new(),
            query: palette.query.clone(),
            scope: FileSearchScope::Everything,
        },
        paths: vec![folder.clone(), file.clone()],
        folders: [folder.clone()].into(),
        matches: 2,
        skipped: 0,
        error: None,
    };
    let sources = OpenSources {
        search: Some(&result),
        ..Default::default()
    };
    let mut frame = |events| {
        open_frame_at(
            &context,
            &mut palette,
            sources,
            events,
            (egui::vec2(640.0, 480.0), 0.0, 1.0),
        )
    };
    for _ in 0..4 {
        frame(vec![]);
    }
    assert_eq!(
        frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]).1,
        [Choice::Open(RecentAction::Open(
            folder,
            RecentKind::Folder,
            OpenTarget::Tab
        ))]
    );
    frame(vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)]);
    assert_eq!(
        frame(vec![key(egui::Key::Enter, egui::Modifiers::CTRL)]).1,
        [Choice::Open(RecentAction::Open(
            file,
            RecentKind::File,
            OpenTarget::Window
        ))]
    );
}

#[test]
fn everything_browse_buttons_share_the_input_row_and_pending_search_keeps_height() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult, FileSearchScope};
    let context = crate::fonts::test_context();
    context.enable_accesskit();
    context.global_style_mut(crate::chrome::style);
    let layout = (egui::vec2(640.0, 520.0), 0.0, 1.0);
    for folders in [false, true] {
        let mut palette = CommandPalette::default();
        palette.open_everything(folders);
        let result = FileSearchResult {
            request: FileSearchRequest {
                root: PathBuf::new(),
                query: palette.search_query(),
                scope: FileSearchScope::Everything,
            },
            paths: (0..20)
                .map(|n| PathBuf::from(format!("C:/test/{n}.png")))
                .collect(),
            folders: Default::default(),
            matches: 20,
            skipped: 0,
            error: None,
        };
        let sources = OpenSources {
            search: Some(&result),
            can_search: true,
            ..Default::default()
        };
        let frame = |palette: &mut CommandPalette, sources, events| {
            open_frame_at(&context, palette, sources, events, layout)
        };
        let mut output = frame(&mut palette, sources, vec![]).0;
        for _ in 0..3 {
            output = frame(&mut palette, sources, vec![]).0;
        }
        let bounds = |label: &str| {
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("accessibility tree")
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .and_then(|(_, node)| node.bounds())
                .expect(label)
        };
        let input = bounds(Text::SearchEverything.in_language(localization::language(&context)));
        let file = bounds(Text::CommandOpenFile.in_language(localization::language(&context)));
        let folder = bounds(Text::CommandOpenFolder.in_language(localization::language(&context)));
        assert_eq!(input.height(), f64::from(RESULT_HEIGHT));
        for button in [file, folder] {
            assert_eq!(button.width(), button.height());
            assert_eq!((button.y0, button.y1), (input.y0, input.y1));
        }
        assert!((input.x1 - file.x0).abs() <= 1.0 && (file.x1 - folder.x0).abs() <= 1.0);
        let height = || {
            context.memory(|memory| {
                memory
                    .area_rect("command-palette")
                    .expect("palette window")
                    .height()
            })
        };
        let settled = height();
        let initial = super::tests::panel_rect(&output, &context);
        let (_, clip) = picker_text(&output, "0.png").expect("first result");
        let divider = output
            .shapes
            .iter()
            .find_map(|entry| match &entry.shape {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == crate::chrome::BORDER
                        && points[0].y == points[1].y
                        && points[1].x - points[0].x > 300.0 =>
                {
                    Some(points)
                }
                _ => None,
            })
            .expect("search divider");
        assert!((divider[0].x - initial.left() - 1.0).abs() < 0.1);
        assert!((divider[0].y - input.y1 as f32 - 5.0 - 0.5).abs() < 0.1);
        assert!((clip.top() - divider[0].y - 0.5).abs() < 0.1);
        for events in [
            vec![egui::Event::Text("missing".into())],
            vec![],
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        ] {
            let (pending, choices) = frame(&mut palette, sources, events);
            assert!(choices.is_empty());
            assert_eq!(super::tests::panel_rect(&pending, &context), initial);
            assert!(
                picker_text(&pending, "0.png").is_some(),
                "previous row stays painted"
            );
            assert!(
                !pending
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree")
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label().is_some_and(|label| label.ends_with("0.png"))),
                "previous rows are not actionable"
            );
        }
        let empty = FileSearchResult {
            request: FileSearchRequest {
                query: palette.search_query(),
                ..result.request.clone()
            },
            paths: vec![],
            folders: Default::default(),
            matches: 0,
            skipped: 0,
            error: None,
        };
        let empty_sources = OpenSources {
            search: Some(&empty),
            ..Default::default()
        };
        for _ in 0..3 {
            frame(&mut palette, empty_sources, vec![]);
        }
        assert!(
            height() < settled - 50.0,
            "completed empty search can shrink"
        );
        // Empty results release the preview column. The browse buttons now sit
        // at the right edge of the full-width input row.
        for (command, browse) in [
            (Text::CommandOpenFile, false),
            (Text::CommandOpenFolder, true),
        ] {
            let empty_frame = frame(&mut palette, empty_sources, vec![]).0;
            let pos = button_position(
                &empty_frame,
                command.in_language(localization::language(&context)),
            );
            assert!(pos.x > folder.x1 as f32);
            let events = [true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            });
            let (_, choices) = frame(
                &mut palette,
                Default::default(),
                vec![
                    egui::Event::PointerMoved(pos),
                    events[0].clone(),
                    events[1].clone(),
                ],
            );
            assert_eq!(choices, [Choice::Browse(browse)]);
        }
    }
}

#[test]
fn switches_keep_the_painted_body_and_top_edge_until_current_results_arrive() {
    for (size, density) in [
        (egui::vec2(800.0, 560.0), 1.0),
        (egui::vec2(320.0, 200.0), 1.25),
        (egui::vec2(300.0, 180.0), 2.0),
    ] {
        let context = crate::fonts::test_context();
        context.global_style_mut(crate::chrome::style);
        let layout = (size, 32.0, density);
        let mut palette = CommandPalette::default();
        let frame = |palette: &mut CommandPalette, sources| {
            open_frame_at(&context, palette, sources, vec![], layout).0
        };
        for _ in 0..3 {
            frame(&mut palette, Default::default());
        }
        let previous = frame(&mut palette, Default::default());
        let settled = super::tests::panel_rect(&previous, &context);
        assert!(picker_text(&previous, "Open file").is_some());
        assert!((settled.top() - 38.0).abs() <= 1.0 / density && settled.bottom() <= size.y);
        for mode in 0..4 {
            if mode < 2 {
                palette.open_everything(mode == 1);
            } else {
                palette.open_current(mode == 3);
            }
            for _ in 0..3 {
                let output = frame(
                    &mut palette,
                    OpenSources {
                        can_search: true,
                        ..Default::default()
                    },
                );
                assert_eq!(
                    super::tests::panel_rect(&output, &context),
                    settled,
                    "mode={mode}, density={density}"
                );
                assert!(
                    picker_text(&output, "Open file").is_some(),
                    "no intermediate status-only frame"
                );
            }
        }
    }
}

#[test]
fn save_picker_edits_the_name_and_selects_an_unindexed_destination() {
    let context = crate::fonts::test_context();
    context.global_style_mut(crate::chrome::style);
    context.enable_accesskit();
    let folder = PathBuf::from(r"C:\Media Files");
    let mut palette = CommandPalette::default();
    palette.open_save(
        "sample.v2-export.JPEG",
        &folder,
        towavue_runtime_windows::SavePickerFormats {
            extensions: vec!["jpg", "jpeg", "png"],
            initial: "JPEG".into(),
        },
    );
    let layout = (egui::vec2(640.0, 480.0), 28.0, 1.0);
    let mut output = open_frame_at(
        &context,
        &mut palette,
        OpenSources::default(),
        vec![],
        layout,
    )
    .0;
    for _ in 0..2 {
        output = open_frame_at(
            &context,
            &mut palette,
            OpenSources::default(),
            vec![],
            layout,
        )
        .0;
    }
    assert!(picker_text(&output, "SOURCE FOLDER").is_some());
    let row = button_rect(&output, folder.to_str().expect("path"));
    let label = picker_text(&output, "Media Files").expect("folder name").0;
    assert!(label.pos.x - row.left() < 40.0 && (label.pos.y - row.center().y).abs() < 12.0);
    assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
        if t.galley.text() == folder.to_string_lossy() && t.pos.x > label.pos.x && row.contains(t.pos))));
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree")
        .nodes;
    let bounds = |label: &str| {
        nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .and_then(|(_, node)| node.bounds())
            .expect(label)
    };
    let language = localization::language(&context);
    let name = bounds(Text::SavePickerName.in_language(language));
    let extension = bounds(Text::SavePickerExtension.in_language(language));
    assert_eq!((name.height(), extension.height()), (24.0, 24.0));
    assert_eq!(extension.x0 - name.x1, 2.0);
    let caption = format!("{}:", Text::SavePickerName.in_language(language));
    let caption = picker_text(&output, &caption).expect("name label").0;
    assert!((name.x0 as f32 - caption.pos.x - caption.galley.size().x - 2.0).abs() <= 1.0);
    let value = picker_text(&output, "sample.v2-export.JPEG")
        .expect("name value")
        .0;
    assert!((value.pos.x - name.x0 as f32 - 7.0).abs() <= 1.0);
    let folder_search = bounds(Text::CommandExportAs.in_language(language));
    assert_eq!(folder_search.y0 - name.y1, 5.0);
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.label() == Some(Text::CommandExportAs.in_language(language)))
    );
    assert!(
        !nodes
            .iter()
            .any(|(_, node)| node.label() == Some(Text::CommandOpenFile.in_language(language)))
    );
    assert_eq!(
        palette.save.as_ref().expect("save fields").name,
        "sample.v2-export.JPEG"
    );
    open_frame_at(
        &context,
        &mut palette,
        OpenSources::default(),
        vec![egui::Event::Text("copy.v2.png".into())],
        layout,
    );
    assert_eq!(
        palette.save.as_ref().expect("edited name").name,
        "copy.v2.png"
    );
    assert_eq!(palette.save.as_ref().expect("save form").extension, "png");
    assert_eq!(palette.selected_path.as_ref(), Some(&folder));
    let (_, choices) = open_frame_at(
        &context,
        &mut palette,
        OpenSources::default(),
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        layout,
    );
    assert!(
        matches!(choices.as_slice(), [Choice::Open(RecentAction::Open(path, RecentKind::Folder, _))] if *path == folder)
    );
    palette.open_everything(false);
    assert!(palette.save.is_none());
}

#[test]
fn full_save_path_overrides_a_pending_folder_search_and_keeps_the_typed_alias() {
    let context = crate::fonts::test_context();
    context.global_style_mut(crate::chrome::style);
    let mut palette = CommandPalette::default();
    palette.open_save(
        "sample.bmp",
        Path::new(""),
        towavue_runtime_windows::SavePickerFormats {
            extensions: vec!["png", "jpeg", "jpg"],
            initial: "png".into(),
        },
    );
    assert_eq!(palette.save.as_ref().expect("save form").name, "sample.png");
    palette.query = "unsettled".into();
    let mut frame = |events| {
        open_frame_at(
            &context,
            &mut palette,
            OpenSources {
                can_search: true,
                ..Default::default()
            },
            events,
            (egui::vec2(640.0, 480.0), 28.0, 1.0),
        )
    };
    frame(vec![]);
    frame(vec![]);
    let file = Path::new(r"C:\Unindexed folder\夏.v2.JPEG");
    frame(vec![egui::Event::Paste(format!("\"{}\"", file.display()))]);
    let (_, choices) = frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    assert!(
        matches!(choices.as_slice(), [Choice::Open(RecentAction::Open(path, RecentKind::Folder, _))] if Some(path.as_path()) == file.parent())
    );
    assert_eq!(palette.save.as_ref().expect("save form").extension, "JPEG");
    assert_eq!(
        palette.native_save_hint(),
        Some(("夏.v2.JPEG".into(), Some(file.to_owned())))
    );
    let form = palette.save.as_mut().expect("save form");
    let fallback = Path::new(r"C:\Fallback");
    for invalid in [r"sub\file.png", r"C:foo.png", r"C:\Folder\", "file.", ""] {
        form.name = invalid.into();
        assert!(form.target(fallback).is_err(), "{invalid}");
    }
    form.name = "no suffix".into();
    assert_eq!(
        form.target(fallback).expect("supported save target"),
        (fallback, "no suffix", "JPEG")
    );
    form.name = r"\\server\share\dir.with.dots\ref.unknown".into();
    assert!(matches!(
        form.target(fallback),
        Err(Text::NativeChooseSupportedType)
    ));
    form.name = r"\\server\share\dir.with.dots\ref.jpg".into();
    assert_eq!(
        form.target(fallback).expect("supported save target"),
        (Path::new(r"\\server\share\dir.with.dots"), "ref", "jpg")
    );
    palette.open_save(
        "Untitled.ref",
        fallback,
        towavue_runtime_windows::SavePickerFormats {
            extensions: vec!["ref"],
            initial: "ref".into(),
        },
    );
    let form = palette.save.as_mut().expect("save form");
    form.name = "Untitled.png".into();
    assert!(form.target(fallback).is_err());
    form.name = "Untitled".into();
    assert_eq!(
        form.target(fallback).expect("supported save target"),
        (fallback, "Untitled", "ref")
    );
}

#[test]
fn save_picker_accepts_recent_folder_while_index_search_is_pending() {
    let context = crate::fonts::test_context();
    context.global_style_mut(crate::chrome::style);
    context.enable_accesskit();
    let mut palette = CommandPalette::default();
    let source = PathBuf::from(r"C:\Media");
    let other = PathBuf::from(r"C:\Exports");
    let native = PathBuf::from(r"C:\Dialog");
    let history = [source.clone(), native.clone(), other.clone()];
    let sources = OpenSources {
        saved_folders: &history,
        native_folder: Some(&native),
        can_search: true,
        ..Default::default()
    };
    palette.open_save(
        "sample.png",
        &source,
        towavue_runtime_windows::SavePickerFormats {
            extensions: vec!["png"],
            initial: "png".into(),
        },
    );
    let layout = (egui::vec2(640.0, 480.0), 28.0, 1.0);
    for _ in 0..2 {
        open_frame_at(&context, &mut palette, sources, vec![], layout);
    }
    let (output, _) = open_frame_at(
        &context,
        &mut palette,
        sources,
        vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        layout,
    );
    assert!(picker_text(&output, "DIALOG START FOLDER").is_some());
    assert!(picker_text(&output, "RECENT SAVE LOCATIONS").is_some());
    assert_eq!(palette.selected_path.as_ref(), Some(&native));
    open_frame_at(
        &context,
        &mut palette,
        sources,
        vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        layout,
    );
    assert_eq!(palette.selected_path.as_ref(), Some(&other));
    let (_, choices) = open_frame_at(
        &context,
        &mut palette,
        sources,
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        layout,
    );
    assert!(
        matches!(choices.as_slice(), [Choice::Open(RecentAction::Open(path, RecentKind::Folder, _))] if path == &other)
    );
}

#[test]
fn save_extension_popup_accepts_a_pointer_choice_above_the_palette() {
    for density in [1.0, 1.25, 2.0] {
        let context = crate::fonts::test_context();
        context.global_style_mut(crate::chrome::style);
        context.enable_accesskit();
        let mut palette = CommandPalette::default();
        palette.open_save(
            "sample.jpg",
            Path::new(r"C:\Media"),
            towavue_runtime_windows::SavePickerFormats {
                extensions: vec!["jpg", "png"],
                initial: "jpg".into(),
            },
        );
        let layout = (egui::vec2(430.0, 300.0), 28.0, density);
        let mut frame = |events| {
            open_frame_at(
                &context,
                &mut palette,
                OpenSources::default(),
                events,
                layout,
            )
            .0
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![]);
        frame(vec![]);
        let pos = button_position(
            &frame(vec![]),
            Text::SavePickerExtension.in_language(localization::language(&context)),
        );
        frame(vec![egui::Event::PointerMoved(pos)]);
        frame(vec![button(pos, true)]);
        frame(vec![button(pos, false)]);
        frame(vec![]);
        let row = button_position(&frame(vec![]), ".png");
        let layer = context.layer_id_at(row).expect("popup hit layer");
        assert_ne!(layer.id, egui::Id::new("command-palette"));
        frame(vec![egui::Event::PointerMoved(row)]);
        frame(vec![button(row, true)]);
        frame(vec![button(row, false)]);
        assert_eq!(palette.save.as_ref().expect("open form").extension, "png");
        assert_eq!(palette.save.as_ref().expect("save form").name, "sample.png");
    }
}

#[test]
fn destination_search_retains_settled_rows_and_rename_only_edits_the_leaf() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult};
    let context = crate::fonts::test_context();
    context.global_style_mut(crate::chrome::style);
    context.enable_accesskit();
    let mut palette = CommandPalette::default();
    let layout = (egui::vec2(620.0, 420.0), 28.0, 1.0);
    let path = Path::new(r"C:\Media\staged");
    for save in [false, true] {
        if save {
            palette.open_save(
                "frame.png",
                Path::new(""),
                towavue_runtime_windows::SavePickerFormats {
                    extensions: vec!["png"],
                    initial: "png".into(),
                },
            );
        } else {
            palette.open_destination(Path::new(""));
        }
        let result = FileSearchResult {
            request: FileSearchRequest {
                root: PathBuf::new(),
                scope: palette.search_scope(),
                query: palette.search_query(),
            },
            paths: vec![path.into()],
            folders: [path.to_owned()].into(),
            matches: 1,
            skipped: 0,
            error: None,
        };
        for _ in 0..3 {
            open_frame_at(
                &context,
                &mut palette,
                OpenSources {
                    search: Some(&result),
                    can_search: true,
                    ..Default::default()
                },
                vec![],
                layout,
            );
        }
        let height = |context: &egui::Context| {
            context
                .memory(|memory| memory.area_rect("command-palette"))
                .expect("panel")
                .height()
        };
        if save {
            let (out, _) = open_frame_at(
                &context,
                &mut palette,
                OpenSources {
                    search: Some(&result),
                    can_search: true,
                    ..Default::default()
                },
                vec![],
                layout,
            );
            let tree = out.platform_output.accesskit_update.as_ref().expect("tree");
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.role() == egui::accesskit::Role::ComboBox && n.is_disabled())
            );
            let fixed = picker_text(&out, ".png").expect("fixed extension").0;
            assert_ne!(
                fixed.fallback_color,
                context
                    .global_style()
                    .visuals
                    .widgets
                    .inactive
                    .fg_stroke
                    .color,
                "fixed format has muted paint"
            );
        }
        let before = height(&context);
        palette.query = "another".into();
        let (pending, choices) = open_frame_at(
            &context,
            &mut palette,
            OpenSources {
                can_search: true,
                ..Default::default()
            },
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
            layout,
        );
        assert_eq!(before, height(&context));
        assert!(choices.is_empty());
        assert!(pending.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("staged"))
        ));
    }
    palette.open_rename(Path::new(r"C:\Media\sample.v2.PNG"));
    for _ in 0..3 {
        open_frame_at(&context, &mut palette, Default::default(), vec![], layout);
    }
    assert!(palette.file_query().is_none());
    let (output, choices) = open_frame_at(
        &context,
        &mut palette,
        Default::default(),
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        layout,
    );
    assert_eq!(choices, [Choice::Rename]);
    let form = palette.save.as_ref().expect("name and extension only");
    assert_eq!((&*form.name, &*form.extension), ("sample.v2", "PNG"));
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("tree")
        .nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == egui::accesskit::Role::ComboBox && node.is_disabled())
    );
    assert!(
        !nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Destination folder"))
    );
    palette.open_subtitles();
    assert_eq!(
        palette.search_scope(),
        towavue_runtime_windows::FileSearchScope::EverythingSubtitles
    );
}

#[test]
fn only_blank_everything_pickers_supply_open_recent_candidates() {
    let mut palette = CommandPalette::default();
    let files = vec![PathBuf::from("C:/file.png"); 12];
    let folders = vec![PathBuf::from("C:/album"); 12];
    let counts = |p: &CommandPalette| {
        let (f, d) = p.recent_candidates(&files, &folders);
        (f.len(), d.len())
    };
    palette.open_everything(false);
    assert_eq!(counts(&palette), (10, 10));
    palette.query = "album".into();
    assert_eq!(counts(&palette), (0, 0));
    palette.open_everything(true);
    assert_eq!(counts(&palette), (0, 10));
    palette.open_destination(Path::new(""));
    assert_eq!(counts(&palette), (0, 0));
    palette.open_subtitles();
    assert_eq!(counts(&palette), (0, 0));
}

#[test]
fn everything_partitions_only_matching_history_preserves_groups_and_prioritizes_exact_paths() {
    use towavue_runtime_windows::{FileSearchRequest, FileSearchResult};
    let path = |name: &str| PathBuf::from("C:/Media").join(name);
    let album = path("album");
    let a = path("a.png");
    let b = path("b.png");
    let c = path("c.png");
    let d = path("d.png");
    let mut history = vec![d.clone(), a.clone(), album.clone()];
    history.extend((0..7).map(|i| path(&format!("missing-{i}.png"))));
    history.push(b.clone());
    let folders = vec![album.clone(), c.clone()];
    for (query, expected) in [
        (
            "",
            vec![a.clone(), album.clone(), d.clone(), b.clone(), c.clone()],
        ),
        (
            "photo",
            vec![a.clone(), album.clone(), d.clone(), b.clone(), c.clone()],
        ),
        (
            "sort:name",
            vec![b.clone(), a.clone(), c.clone(), album.clone(), d.clone()],
        ),
        (
            "*.png",
            vec![b.clone(), a.clone(), c.clone(), album.clone(), d.clone()],
        ),
        (
            "C:/MEDIA/b.PNG",
            vec![b.clone(), a.clone(), album.clone(), d.clone(), c.clone()],
        ),
    ] {
        let mut palette = CommandPalette::default();
        palette.open_everything(false);
        palette.query = query.into();
        let result = FileSearchResult {
            request: FileSearchRequest {
                root: PathBuf::new(),
                scope: palette.search_scope(),
                query: palette.search_query(),
            },
            paths: vec![b.clone(), a.clone(), c.clone(), album.clone(), d.clone()],
            folders: [album.clone()].into(),
            matches: 5,
            skipped: 0,
            error: None,
        };
        let context = crate::fonts::test_context();
        context.global_style_mut(crate::chrome::style);
        context.enable_accesskit();
        let mut frame = |events| {
            open_frame_at(
                &context,
                &mut palette,
                OpenSources {
                    files: &history,
                    folders: &folders,
                    search: Some(&result),
                    search_revision: Some(3),
                    can_search: true,
                    ..Default::default()
                },
                events,
                (egui::vec2(560.0, 430.0), 0.0, 1.0),
            )
        };
        frame(vec![]);
        frame(vec![]);
        let (out, _) = frame(vec![]);
        assert_eq!(
            picker_text(&out, "RECENTLY OPENED").is_some(),
            !super::index_order::explicit_expression(query)
        );
        for (i, selected) in expected.iter().enumerate() {
            if i != 0 {
                frame(vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)]);
            }
            let (_, chosen) = frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
            assert!(
                matches!(&chosen[..], [Choice::Open(RecentAction::Open(p, _, _))] if p == selected),
                "{query} {i}: {chosen:?}"
            );
        }
    }
}

#[test]
fn footer_stays_below_scrolled_results_and_prioritizes_enter() {
    let files: Vec<_> = (0..60)
        .map(|i| PathBuf::from(format!("C:/media/item-{i:03}.png")))
        .collect();
    for density in [1., 1.25, 2.] {
        for width in [720., 190.] {
            let ctx = crate::fonts::test_context();
            ctx.global_style_mut(|s| {
                crate::chrome::style(s);
                s.animation_time = 0.;
            });
            let mut palette = CommandPalette::default();
            palette.open_files(false);
            let mut draw = |events| {
                open_frame_at(
                    &ctx,
                    &mut palette,
                    OpenSources {
                        files: &files,
                        ..Default::default()
                    },
                    events,
                    (egui::vec2(width, 500.), 20., density),
                )
                .0
            };
            for _ in 0..4 {
                draw(vec![]);
            }
            let mut y = None;
            for events in [
                vec![],
                vec![key(egui::Key::PageDown, egui::Modifiers::NONE)],
            ] {
                let output = draw(events);
                let panel = super::tests::panel_rect(&output, &ctx);
                assert!(panel.height() <= MAX_HEIGHT + 1.);
                let (open, _) = picker_text(&output, "Open").expect("primary hint");
                let center = open.pos.y + open.galley.size().y * 0.5;
                assert!((center - (panel.bottom() - 16.)).abs() < 2.);
                assert_eq!(*y.get_or_insert(center), center);
                assert_eq!(picker_text(&output, "New window").is_some(), width > 400.);
                assert_eq!(picker_text(&output, "Same tab").is_some(), width > 400.);
                assert!(picker_text(&output, "Enter").is_none());
                for shape in &output.shapes {
                    if matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text().starts_with("item-"))
                    {
                        assert!(shape.clip_rect.bottom() <= center - 14.);
                    }
                }
            }
            let output = draw(vec![egui::Event::Text("no-such-file".into())]);
            assert!(picker_text(&output, "Open").is_none());
        }
    }
}
