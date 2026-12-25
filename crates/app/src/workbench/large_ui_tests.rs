//! The restricted viewer in a headless window, on a temporary folder: a file over 8 MB opens
//! read-only in the viewer tab, shows the lines on screen, follows a change on disk and closes;
//! a binary file is still refused.

use super::super::test_support::{open, settle};
use super::super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, test::TestWindowExt};

fn held_line(this: &Entity<Workbench>, cx: &mut TestAppContext, index: usize) -> Option<String> {
    this.read_with(cx, |p, _| {
        let large = p.large.as_ref()?;
        let (first, lines) = &large.held;
        Some(lines.get(index.checked_sub(*first)?)?.text.clone())
    })
}

#[gpui_kit::test]
async fn a_large_file_opens_in_the_viewer_and_follows_the_disk(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-large-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let path = root.join("big.log");
    let line = format!("{}\n", "x".repeat(99));
    std::fs::write(&path, line.repeat(files::MAX_FILE_BYTES / 100 + 1)).unwrap();
    let lines = files::MAX_FILE_BYTES / 100 + 1;
    std::fs::write(root.join("blob.bin"), b"\0\x01\x02").unwrap();

    let (window, this) = open(cx, root.clone());
    let folder = Some(root.clone());
    let open_path = path.clone();
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_file(open_path, folder, window, cx));
    })
    .unwrap();
    settle(cx, Some(window), |cx| held_line(&this, cx, 0).is_some());
    this.read_with(cx, |p, _| {
        assert_eq!(p.active, Pane::Large);
        assert!(p.documents.is_empty());
        assert_eq!(
            p.large_status().unwrap(),
            format!("{lines} 行 · 8.4 MB · 只读")
        );
    });
    assert_eq!(held_line(&this, cx, 0).unwrap(), "x".repeat(99));

    // Another program appends: the watcher's check re-indexes and the new line shows.
    let mut grown = std::fs::read(&path).unwrap();
    grown.extend_from_slice(b"appended\n");
    std::fs::write(&path, grown).unwrap();
    let changed = std::collections::BTreeSet::from([path.clone()]);
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.check_disk(Some(&changed), window, cx));
        this.update(cx, |p, cx| {
            p.large
                .as_ref()
                .unwrap()
                .scroll
                .scroll_to_item(lines, ScrollStrategy::Top);
            cx.notify();
        });
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        held_line(&this, cx, lines).as_deref() == Some("appended")
    });

    // Rewrite an early newline without changing the inode, length or tail. Old sparse
    // checkpoints must not survive just because the last bytes still match.
    let mut rewritten = std::fs::read(&path).unwrap();
    rewritten[99] = b'x';
    std::fs::write(&path, rewritten).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.check_disk(Some(&changed), window, cx));
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| {
            p.large.as_ref().unwrap().index.as_ref().unwrap().lines == lines
        })
    });
    this.read_with(cx, |p, _| {
        let index = p.large.as_ref().unwrap().index.as_ref().unwrap();
        assert_eq!(
            crate::large_file::read_text(&path, index, lines - 1..lines).unwrap(),
            "appended\n"
        );
    });

    // A binary file is not shown, and the viewer stays as it was.
    let folder = Some(root.clone());
    let blob = root.join("blob.bin");
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_file(blob, folder, window, cx));
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.message.starts_with("打开失败"))
    });
    this.read_with(cx, |p, _| assert!(p.message.contains("二进制")));

    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.close_editor(window, cx));
    })
    .unwrap();
    this.read_with(cx, |p, _| {
        assert!(p.large.is_none());
        assert_eq!(p.active, Pane::Welcome);
    });
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
async fn pending_jumps_follow_only_the_viewer_that_requested_them(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-large-jump-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let first = root.join("first.sql");
    let second = root.join("second.sql");
    let long = "x".repeat(1024 * 1024);
    std::fs::write(
        &first,
        format!("{}{long}\r\ntarget", "before\r\n".repeat(2000)),
    )
    .unwrap();
    std::fs::write(&second, format!("other\n{long}\nend")).unwrap();
    let (window, this) = open(cx, root.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_large(first.clone(), files::Restricted::LongLine, window, cx);
            p.large_go_to(2001, cx);
            p.open_large(second, files::Restricted::LongLine, window, cx);
        });
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        held_line(&this, cx, 0).as_deref() == Some("other")
    });
    this.read_with(cx, |p, _| {
        assert_eq!(p.large.as_ref().unwrap().selection, None)
    });

    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_large(first, files::Restricted::LongLine, window, cx);
            p.large_go_to(8, cx);
            p.large_go_to(2001, cx);
            assert!(p.large.as_ref().unwrap().index.is_none());
        });
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        held_line(&this, cx, 2001).as_deref() == Some("target")
    });
    this.read_with(cx, |p, _| {
        let large = p.large.as_ref().unwrap();
        assert_eq!(large.selection, Some((2001, 2001)));
        assert!(large.pending_line.is_none());
        assert!(large.held.1[2000 - large.held.0].cut);
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn the_viewer_goes_to_lines_copies_selected_lines_and_finds(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-large-ui2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let path = root.join("big.log");
    let lines = files::MAX_FILE_BYTES / 100 + 1;
    let mut text = String::new();
    for n in 0..lines {
        let body = if n == 50_000 { "NEEDLE" } else { "hay" };
        text.push_str(&format!("{n:08} {body:<90}\n"));
    }
    std::fs::write(&path, &text).unwrap();
    let (window, this) = open(cx, root.clone());
    let folder = Some(root.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_file(path, folder, window, cx));
    })
    .unwrap();
    settle(cx, Some(window), |cx| held_line(&this, cx, 0).is_some());

    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.select_pane(Pane::Welcome, window, cx));
        window.render_frame(cx);
        assert!(
            this.read(cx).shows_tab_bar(),
            "a remaining large-file tab must remain reachable"
        );
        window.click(("tab", usize::MAX - 2), cx);
        assert!(
            this.read(cx)
                .large
                .as_ref()
                .unwrap()
                .focus
                .is_focused(window),
            "returning to a large file must restore its keyboard focus"
        );
    })
    .unwrap();

    // ⌃G's target: line 1000 is selected and shown.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.go_to_line(999, 0, window, cx));
    })
    .unwrap();
    settle(cx, Some(window), |cx| held_line(&this, cx, 999).is_some());
    this.read_with(cx, |p, _| {
        assert_eq!(p.large.as_ref().unwrap().selection, Some((999, 999)))
    });

    // ⇧-click extends the selection; ⌘C copies the whole lines.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.large_click(1001, true, window, cx);
            p.large_copy(cx);
        });
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.message == "已复制 3 行")
    });
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap();
    assert!(
        copied.starts_with("00000999 hay") && copied.ends_with("\n"),
        "{copied:?}"
    );
    assert_eq!(copied.lines().count(), 3);

    // ⌘F: the query is found below the selection (smart case: lowercase matches NEEDLE).
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_find(false, window, cx));
        window.render_frame(cx);
        window.input("needle", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.find_step(true, cx));
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| {
            p.large.as_ref().unwrap().selection == Some((50_000, 50_000))
        })
    });
    this.update(cx, |p, cx| {
        p.sidebar_visible = false;
        cx.notify();
    });
    cx.simulate_window_resize(window.into(), size(px(244.), px(650.)));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.viewport_size().width, px(244.));
        let editor = window.find("workbench-editor").bounds();
        let input = window.find("large-find-input").bounds();
        assert!(
            input.size.width >= theme::FIND_INPUT_WIDTH / 2.,
            "query is squeezed: {input:?}"
        );
        let status = window.find("large-find-status").bounds();
        assert!(
            status.size.width >= theme::FIND_BUTTON * 3.,
            "result status is squeezed: {status:?}"
        );
        for id in ["large-find-previous", "large-find-next", "large-find-close"] {
            let button = window.find(id);
            assert!(button.visible(), "{id} is clipped");
            let bounds = button.bounds();
            assert!(
                bounds.left() >= editor.left() && bounds.right() <= editor.right(),
                "{id} escapes editor: {bounds:?}"
            );
        }
        window.click("large-find-close", cx);
        this.read_with(cx, |p, _| {
            let large = p.large.as_ref().unwrap();
            assert!(large.find.is_none());
            assert!(large.focus.is_focused(window));
        });
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
async fn dragging_a_directory_keeps_large_viewers_in_all_windows_readable(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-large-drag-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("source")).unwrap();
    std::fs::create_dir(root.join("dest")).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let path = root.join("source/big.log");
    let line = format!("{}\n", "x".repeat(99));
    std::fs::write(&path, line.repeat(files::MAX_FILE_BYTES / 100 + 1)).unwrap();
    let (handle, this) = open(cx, root.clone());
    let owners = this.read_with(cx, |p, _| p.owners.clone());
    let (other_handle, other_this) = cx.update(|cx| {
        let bounds = Bounds::new(Point::default(), size(px(1400.), px(900.)));
        super::super::test_support::new_window(cx, Some(root.clone()), owners, bounds)
    });
    let other_handle = other_handle.downcast::<gpui_kit::base::Root>().unwrap();
    for (handle, view) in [(handle, &this), (other_handle, &other_this)] {
        cx.update_window(handle.into(), |_, window, cx| {
            view.update(cx, |p, cx| {
                p.open_file(path.clone(), Some(root.clone()), window, cx)
            });
        })
        .unwrap();
        settle(cx, Some(handle), |cx| held_line(view, cx, 0).is_some());
    }
    let indexes = [&this, &other_this].map(|view| {
        view.read_with(cx, |p, _| {
            p.large.as_ref().unwrap().index.as_ref().unwrap().clone()
        })
    });
    let from =
        super::super::explorer_ui_tests::row_position(cx, handle, &this, &root.join("source"));
    let to = super::super::explorer_ui_tests::row_position(cx, handle, &this, &root.join("dest"));
    super::super::explorer_ui_tests::drag(cx, handle, from, to);
    let target = root.join("dest/source/big.log");
    for ((handle, view), old) in [(handle, &this), (other_handle, &other_this)]
        .into_iter()
        .zip(indexes)
    {
        settle(cx, Some(handle), |cx| {
            view.read_with(cx, |p, _| {
                p.large.as_ref().is_some_and(|large| {
                    large.path == target
                        && large.error.is_none()
                        && large
                            .index
                            .as_ref()
                            .is_some_and(|index| !Arc::ptr_eq(index, &old))
                })
            }) && held_line(view, cx, 0).is_some()
        });
        assert_eq!(held_line(view, cx, 0).unwrap(), "x".repeat(99));
        view.read_with(cx, |p, _| assert!(p.documents.is_empty()));
    }
    assert!(!path.exists());
    std::fs::remove_dir_all(root).unwrap();
}
