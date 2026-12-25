//! Reading filters and find keep the underlying patch/line indexes intact.
use super::super::test_support::{open_window, settle};
use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{InputEvent as _, TestAppContext, test::TestAppContextExt, test::TestWindowExt};

#[gpui_kit::test]
async fn diff_selection_partial_first_row_does_not_highlight_unselected_prefix(
    cx: &mut TestAppContext,
) {
    let (handle, _) = open_window(cx, None, crate::settings::Settings::default());
    cx.update_window(handle.into(), |_, _, cx| {
        let paint = Paint {
            colors: theme::colors(cx),
            font: Theme::global(cx).mono_font_family.clone(),
            metrics: theme::diff_metrics(Theme::global(cx).mono_font_size),
            width: theme::DIFF_GUTTER,
        };
        let doc = DiffDoc::default();
        for range in [2..usize::MAX, 2..6] {
            let (mut row, _) = line_row(&doc, &paint, Fill::Plain, &[Some(1)], None, Some(range));
            assert!(
                row.style().background.is_none(),
                "partial text selection must not fill the whole row"
            );
        }
        let (mut row, _) = line_row(
            &doc,
            &paint,
            Fill::Plain,
            &[Some(1)],
            None,
            Some(0..usize::MAX),
        );
        assert!(row.style().background.is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn diff_visible_top_uses_content_row_height_in_both_layouts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (handle, this) = open_window(cx, None, crate::settings::Settings::default());
    let old = format!("{}old();\n", "context\n".repeat(500));
    let patch: Arc<str> = crate::save::text_patch(&old, &old.replace("old();", "new();")).into();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.show_diff_tab(
                DiffTab {
                    label: "top.txt".into(),
                    tooltip: "top.txt".into(),
                    path: PathBuf::from("/tmp/top.txt"),
                    source: DiffSource::Local(patch, "old → new"),
                    checkpoint: None,
                },
                window,
                cx,
            )
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.doc.is_some() && !p.diff.loading)
    });
    for inline in [false, true] {
        cx.update_window(handle.into(), |_, window, cx| {
            this.update(cx, |p, cx| {
                p.diff.inline = inline;
                // This test measures raw row heights; default folding would change the row count.
                p.diff.review.collapse = false;
                p.diff_review_changed(window, cx);
                p.diff.scroll = UniformListScrollHandle::new();
                cx.notify();
            });
            window.render_frame(cx);
            this.update(cx, |p, cx| {
                let row =
                    theme::diff_metrics(gpui_kit::component::Theme::global(cx).mono_font_size).row;
                let mut scroll = p.diff.scroll.0.borrow_mut();
                scroll.deferred_scroll_to_item = None;
                scroll
                    .base_handle
                    .set_offset(point(Pixels::ZERO, -row * 50.));
            });
            this.read_with(cx, |p, _| {
                assert_eq!(p.diff.visible_top_row(), 50, "inline={inline}");
                assert_eq!(p.diff.source_row(p.diff.visible_top_row()), 50);
            });
        })
        .unwrap();
    }
}

#[gpui_kit::test]
async fn a_fresh_diff_folds_unchanged_regions(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (handle, this) = open_window(cx, None, crate::settings::Settings::default());
    let old = format!("{}old();\n", "context\n".repeat(40));
    let patch: Arc<str> = crate::save::text_patch(&old, &old.replace("old();", "new();")).into();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.show_diff_tab(
                DiffTab {
                    label: "folded.txt".into(),
                    tooltip: "folded.txt".into(),
                    path: PathBuf::from("/tmp/folded.txt"),
                    source: DiffSource::Local(patch, "old → new"),
                    checkpoint: None,
                },
                window,
                cx,
            )
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.doc.is_some() && p.diff_review_current())
    });
    this.read_with(cx, |p, _| {
        assert!(p.diff.review.collapse, "a fresh diff starts folded");
        let rows = p.diff_display_rows(false).unwrap();
        assert!(rows.iter().any(|row| row.folded.is_some()));
        assert!(rows.len() < p.diff.doc.as_ref().unwrap().rows.len());
    });
}

#[gpui_kit::test]
async fn a_folded_diff_opens_at_its_first_change(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (handle, this) = open_window(cx, None, crate::settings::Settings::default());
    // text_patch coalesces the middle of a file this large. Keep 40 distinct marks.
    let mut patch = String::from("--- a/first.txt\n+++ b/first.txt\n@@ -1,4040 +1,4040 @@\n");
    for n in 0..40 {
        patch.push_str(&" context\n".repeat(100));
        patch.push_str(&format!("-old_{n}();\n+new_{n}();\n"));
    }
    let patch: Arc<str> = patch.into();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.show_diff_tab(
                DiffTab {
                    label: "first.txt".into(),
                    tooltip: "first.txt".into(),
                    path: PathBuf::from("/tmp/first.txt"),
                    source: DiffSource::Local(patch, "old → new"),
                    checkpoint: None,
                },
                window,
                cx,
            )
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.diff.doc.is_some() && p.diff_display_rows(false).is_some()
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    this.read_with(cx, |p, _| {
        assert_eq!(
            p.diff.source_row(p.diff.visible_top_row()),
            0,
            "the first change must open near the top of the folded document"
        );
        assert_eq!(p.diff.change, Some(0));
    });
    cx.update_window(handle.into(), |_, window, cx| {
        let bounds = window.find("diff-ruler").bounds();
        let p = this.read(cx);
        // Include folded source rows, the exclusive end of each fold and the EOF clamp.
        for inline in [false, true] {
            let rows = p.diff_display_rows(inline).unwrap();
            for source in 0..=rows.last().unwrap().source + 1 {
                let expected = rows
                    .iter()
                    .position(|row| {
                        row.source >= source || row.folded.is_some_and(|end| source < end)
                    })
                    .unwrap_or(rows.len() - 1);
                assert_eq!(p.diff_visible_row(source, inline), expected);
            }
        }
        let rows = p.diff_display_rows(p.diff_is_inline()).unwrap();
        let target = p.diff_change_starts()[20];
        let y = bounds.top() + bounds.size.height * (target as f32 / rows.len() as f32);
        // Click the gap above the mark first, then the mark itself.
        for (offset, expected) in [
            (-theme::DIFF_RULER_MIN, 0),
            (theme::DIFF_RULER_MIN / 2., 20),
        ] {
            let position = point(bounds.center().x, y + offset);
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            assert_eq!(this.read(cx).diff.change, Some(expected));
        }
        assert!(this.read(cx).diff.visible_top_row() > 0);
    })
    .unwrap();
}

#[gpui_kit::test]
async fn expanding_unchanged_regions_lands_on_the_first_change(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (handle, this) = open_window(cx, None, crate::settings::Settings::default());
    let old = format!("{}old();\n", "context\n".repeat(100));
    let patch: Arc<str> = crate::save::text_patch(&old, &old.replace("old();", "new();")).into();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.show_diff_tab(
                DiffTab {
                    label: "expand.txt".into(),
                    tooltip: "expand.txt".into(),
                    path: PathBuf::from("/tmp/expand.txt"),
                    source: DiffSource::Local(patch, "old → new"),
                    checkpoint: None,
                },
                window,
                cx,
            )
        });
    })
    .unwrap();
    // Both layouts, with and without whitespace filtering; filtering takes the asynchronous
    // row path, where the target is resolved once the filtered change lists exist.
    for (inline, whitespace) in [
        (false, Whitespace::Exact),
        (true, Whitespace::Exact),
        (false, Whitespace::Trailing),
        (true, Whitespace::Trailing),
    ] {
        cx.update_window(handle.into(), |_, window, cx| {
            this.update(cx, |p, cx| {
                p.diff.inline = inline;
                p.diff.review.whitespace = whitespace;
                p.diff.review.collapse = true;
                p.diff_review_changed(window, cx);
            });
        })
        .unwrap();
        settle(cx, None, |cx| {
            this.read_with(cx, |p, _| p.diff_display_rows(inline).is_some())
        });
        cx.update_window(handle.into(), |_, window, cx| {
            this.update(cx, |p, cx| {
                // The user scrolled to the top of the folded document.
                let mut scroll = p.diff.scroll.0.borrow_mut();
                scroll.deferred_scroll_to_item = None;
                scroll
                    .base_handle
                    .set_offset(point(Pixels::ZERO, Pixels::ZERO));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(this.read_with(cx, |p, _| p.diff.visible_top_row()), 0);
            window.click("diff-collapse", cx);
            window.render_frame(cx);
        })
        .unwrap();
        settle(cx, None, |cx| {
            this.read_with(cx, |p, _| {
                whitespace == Whitespace::Exact || p.diff_display_rows(inline).is_some()
            })
        });
        this.read_with(cx, |p, _| {
            let start = p.diff_change_starts().first().copied().unwrap();
            let top = p.diff.visible_top_row();
            assert!(
                top > 0,
                "expanding left the view at the file top (inline={inline}, whitespace={whitespace:?})"
            );
            assert!(
                top <= start && start < top + 60,
                "the first change is not in view: top={top} start={start} \
                 (inline={inline}, whitespace={whitespace:?})"
            );
        });
    }
}

#[gpui_kit::test]
async fn diff_header_keeps_primary_controls_and_secondary_actions_reach_the_same_results(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (handle, this) = open_window(cx, None, crate::settings::Settings::default());
    let dir = std::env::temp_dir().join(format!("zj-diff-more-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("more.txt");
    let old = "old();\n";
    std::fs::write(&path, old).unwrap();
    let patch: Arc<str> = crate::save::text_patch(old, "new();\n").into();
    let patch_text = patch.to_string();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.show_diff_tab(
                DiffTab {
                    label: "more.txt".into(),
                    tooltip: "more.txt".into(),
                    path: path.clone(),
                    source: DiffSource::Local(patch.clone(), "old → new"),
                    checkpoint: None,
                },
                window,
                cx,
            )
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.doc.is_some() && !p.diff.loading)
    });
    // The header keeps the file, direction, counts and navigation; the low-frequency
    // actions are no longer separate toolbar buttons.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        for id in [
            "diff-file-path",
            "diff-comparison",
            "diff-previous",
            "diff-next",
            "diff-layout",
            "diff-find",
            "diff-whitespace",
            "diff-collapse",
            "diff-more",
        ] {
            assert!(window.find(id).visible(), "{id} must stay in the header");
        }
        for id in [
            "diff-export-patch",
            "diff-open-patch",
            "diff-copy-patch",
            "diff-open-file",
        ] {
            assert!(
                window.try_find(id).is_none(),
                "{id} belongs in the more menu"
            );
        }
    })
    .unwrap();
    // "复制完整 Diff" (third menu item) copies exactly what the toolbar button did.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("diff-more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_some());
        window.within("popup-menu").click(2usize, cx);
    })
    .unwrap();
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        patch_text
    );
    cx.wait_for(
        handle.into(),
        std::time::Duration::from_secs(1),
        |window, _| window.try_find("popup-menu").is_none(),
    )
    .await;
    // "打开文件" (fourth) opens the diff's file through the same path as before.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("diff-more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(3usize, cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.documents
                .iter()
                .any(|doc| doc.path.file_name() == path.file_name())
        })
    });
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui_kit::test]
async fn diff_find_reveals_folded_matches_and_repeated_shortcuts_replace_query(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (handle, this) = open_window(cx, None, crate::settings::Settings::default());
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new(
            "cmd-f",
            super::super::find_widget::FindInFile,
            Some("WorkspaceEditor"),
        )])
    });
    let old = format!(
        "{}needle_in_context\n{}value = 1;  \nreal_old();\n",
        "context\n".repeat(15),
        "context\n".repeat(15)
    );
    let new = old
        .replace("value = 1;  ", "value = 1;")
        .replace("real_old", "real_new");
    let patch: Arc<str> = crate::save::text_patch(&old, &new).into();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.show_diff_tab(
                DiffTab {
                    label: "reading.txt".into(),
                    tooltip: "reading.txt".into(),
                    path: PathBuf::from("/tmp/reading.txt"),
                    source: DiffSource::Local(patch.clone(), "old → new"),
                    checkpoint: None,
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.doc.is_some() && !p.diff.loading)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.diff.inline = false;
            p.diff.review.collapse = true;
            p.diff.review.whitespace = Whitespace::Trailing;
            p.diff_review_changed(window, cx);
            p.diff.focus.focus(window, cx);
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff_review_current())
    });
    this.read_with(cx, |p, _| {
        assert!(p.diff.review.pair.iter().any(|r| r.folded.is_some()))
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-f", cx);
        window.input("needle_in_context", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.diff_review_current() && p.diff.review.hits.len() == 2 && !p.diff.review.collapse
        })
    });
    this.read_with(cx, |p, _| {
        assert_eq!(p.diff.selection.unwrap().head, 15);
        assert_eq!(p.diff.source.as_ref().unwrap().0, patch);
        assert_eq!(
            p.diff.raw.as_ref().unwrap().lines.len(),
            crate::partial_patch::parse(&patch).unwrap().lines.len()
        );
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-f", cx);
        window.input("real_new", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.review.hits.len() == 1)
    });
    this.read_with(cx, |p, cx| {
        assert_eq!(p.diff.review.find.read(cx).value().as_ref(), "real_new");
        assert!(p.diff.review.hits[0].0);
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.toggle_diff_layout(window, cx));
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    this.read_with(cx, |p, _| {
        assert_eq!(p.diff.selection.unwrap().list, DiffList::Inline)
    });
}

#[gpui_kit::test]
async fn diff_filter_toggles_announce_their_state(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (handle, this) = open_window(cx, None, crate::settings::Settings::default());
    let patch: Arc<str> = crate::save::text_patch("old();\n", "new();\n").into();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.show_diff_tab(
                DiffTab {
                    label: "labels.txt".into(),
                    tooltip: "labels.txt".into(),
                    path: PathBuf::from("/tmp/labels.txt"),
                    source: DiffSource::Local(patch, "old → new"),
                    checkpoint: None,
                },
                window,
                cx,
            )
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.doc.is_some() && !p.diff.loading)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let whitespace = window.find("diff-whitespace");
        assert_eq!(whitespace.label(), Some("空白：全部显示，点击忽略行尾空白"));
        assert_eq!(window.find("diff-collapse").label(), Some("展开未变区域"));
        window.click("diff-whitespace", cx);
        window.render_frame(cx);
        let whitespace = window.find("diff-whitespace");
        assert_eq!(
            whitespace.label(),
            Some("空白：忽略行尾空白，点击忽略全部空白")
        );
        window.click("diff-collapse", cx);
        window.render_frame(cx);
        assert_eq!(window.find("diff-collapse").label(), Some("折叠未变区域"));
    })
    .unwrap();
}
