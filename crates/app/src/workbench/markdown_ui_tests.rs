//! The Markdown live preview in a headless window, on a temporary folder.

use super::test_support::{loaded, open_window, settle};
use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, base::Root, test::TestWindowExt};

/// Renders while it waits, unlike `test_support::open`.
fn open(cx: &mut TestAppContext, root: PathBuf) -> (WindowHandle<Root>, Entity<Workbench>) {
    let (window, this) = open_window(cx, Some(root), Default::default());
    settle(cx, Some(window), |cx| loaded(cx, &this));
    (window, this)
}

fn blocks(cx: &mut TestAppContext, this: &Entity<Workbench>) -> Vec<String> {
    this.read_with(cx, |p, _| {
        p.documents[0].markdown.as_ref().unwrap().block_texts()
    })
}

fn editing(cx: &mut TestAppContext, this: &Entity<Workbench>) -> Option<Option<usize>> {
    this.read_with(cx, |p, _| {
        p.documents[0].markdown.as_ref().unwrap().editing_block()
    })
}

fn buffer(cx: &mut TestAppContext, this: &Entity<Workbench>) -> String {
    this.read_with(cx, |p, cx| {
        p.documents[0].editor.read(cx).text().to_string()
    })
}

fn source(cx: &mut TestAppContext, this: &Entity<Workbench>) -> bool {
    this.read_with(cx, |p, _| p.documents[0].markdown.as_ref().unwrap().source)
}

fn window_do(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut Window, &mut App),
) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        f(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn outline_fixture(
    cx: &mut TestAppContext,
    name: &str,
    text: &str,
) -> (PathBuf, WindowHandle<Root>, Entity<Workbench>) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-outline-{}-{name}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let path = root.join("outline.md");
    std::fs::write(&path, text).unwrap();
    let (window, this) = open(cx, root.clone());
    cx.update(|cx| {
        cx.bind_keys([gpui_kit::KeyBinding::new(
            "cmd-shift-o",
            navigation::GoToSymbol,
            Some("WorkspaceEditor"),
        )])
    });
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(path, Some(root.clone()), window, cx)
        })
    });
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| {
            p.active_preview()
                .is_some_and(|(_, md)| !md.block_texts().is_empty())
        })
    });
    (root, window, this)
}

fn outline_rows(cx: &mut TestAppContext, this: &Entity<Workbench>) -> Vec<(String, String)> {
    this.read_with(cx, |p, _| {
        let (items, filtered) = p.quick_open.as_ref().unwrap().items.as_ref().unwrap();
        filtered
            .iter()
            .map(|&i| (items[i].label.clone(), items[i].detail.clone()))
            .collect()
    })
}

#[gpui_kit::test]
async fn markdown_floating_outline_jumps_pins_and_gets_out_of_the_editor(cx: &mut TestAppContext) {
    let body = "正文\n\n".repeat(50);
    let text = format!("# 标题\n\n{body}## 下一节\n\n{body}");
    let (root, window, this) = outline_fixture(cx, "floating", &text);
    let list = this.read_with(cx, |p, _| {
        p.active_preview().unwrap().1.reading_list().clone()
    });
    window_do(cx, window, |window, cx| {
        let focus = window.focused(cx).unwrap();
        let width = list.viewport_bounds().size.width;
        assert_eq!(window.find(("md-mark", 0usize)).selected(), Some(true));
        assert_eq!(
            window.find("md-outline").bounds().top(),
            list.viewport_bounds().top() + theme::MD_BLOCK_GAP
        );
        assert!(
            window.find("md-outline").bounds().right()
                <= window.find(("md-block", 0usize)).bounds().left()
        );
        window.hover("md-outline", cx);
        window.render_frame(cx);
        assert_eq!(window.find(("md-heading", 1usize)).label(), Some("下一节"));
        assert_eq!(list.viewport_bounds().size.width, width);
        window.click(("md-heading", 1usize), cx);
        window.render_frame(cx);
        assert_eq!(list.logical_scroll_top().item_ix, 51);
        assert!(focus.is_focused(window));
        window.hover(("md-block", 51usize), cx);
        window.render_frame(cx);
        assert_eq!(window.find(("md-mark", 1usize)).selected(), Some(true));
        window.hover("md-outline", cx);
        window.click("md-outline-pin", cx);
        window.hover(("md-block", 51usize), cx);
        window.render_frame(cx);
        assert_eq!(window.find("md-outline-pin").label(), Some("取消固定目录"));
        assert!(
            window.find("md-outline").bounds().right()
                <= window.find(("md-block", 51usize)).bounds().left()
        );
        assert!(list.viewport_bounds().size.width < width);
        assert!(focus.is_focused(window));
        window.click(("md-block", 51usize), cx);
        window.render_frame(cx);
        assert!(window.try_find("md-outline").is_none());
        window.input("修改", cx);
    });
    assert_eq!(editing(cx, &this), Some(Some(51)));
    assert_eq!(buffer(cx, &this), text.replace("下一节", "下一节修改"));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn markdown_floating_outline_scrolls_independently_and_hides_in_narrow_panes(
    cx: &mut TestAppContext,
) {
    let text = (0..200)
        .map(|i| format!("## 第 {i} 节\n\n正文\n\n"))
        .collect::<String>();
    let (root, window, this) = outline_fixture(cx, "wide", &text);
    let list = this.read_with(cx, |p, _| {
        p.active_preview().unwrap().1.reading_list().clone()
    });
    window_do(cx, window, |window, cx| {
        assert!(window.try_find(("md-mark", 199usize)).is_none());
        window.hover("md-outline", cx);
        window.click("md-outline-pin", cx);
        window.render_frame(cx);
        assert!(window.try_find(("md-heading", 199usize)).is_none());
        window.scroll(
            ("md-heading", 3usize),
            ScrollDelta::Pixels(point(px(0.), -theme::ROW_HEIGHT * 40.)),
            cx,
        );
        assert_eq!(list.logical_scroll_top().item_ix, 0);
        assert!(window.try_find(("md-heading", 0usize)).is_none());
        window.click(("md-heading", 42usize), cx);
        window.render_frame(cx);
        assert_eq!(list.logical_scroll_top().item_ix, 84);
        assert_eq!(window.find(("md-heading", 42usize)).selected(), Some(true));
        window.scroll(
            ("md-block", 85usize),
            ScrollDelta::Pixels(point(px(0.), -theme::ROW_HEIGHT * 8.)),
            cx,
        );
        let section = list.logical_scroll_top().item_ix / 2;
        assert!(section > 42);
        assert_eq!(window.find(("md-heading", section)).selected(), Some(true));
        window.click(("md-heading", 42usize), cx);
        window.render_frame(cx);
    });
    let narrow = size(px(760.), px(600.));
    cx.simulate_window_resize(window.into(), narrow);
    window_do(cx, window, |window, cx| {
        assert_eq!(window.viewport_size(), narrow);
        assert!(list.viewport_bounds().size.width >= theme::EDITOR_MIN);
        assert!(window.try_find("md-outline").is_none());
        assert_eq!(list.logical_scroll_top().item_ix, 84);
        window.press("cmd-shift-o", cx);
    });
    assert_eq!(outline_rows(cx, &this).len(), 200);
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn markdown_floating_outline_marks_the_last_section_at_the_bottom(cx: &mut TestAppContext) {
    let text = format!("# 标题\n\n{}## 尾声\n", "正文\n\n".repeat(80));
    let (root, window, this) = outline_fixture(cx, "bottom", &text);
    window_do(cx, window, |window, cx| {
        window.hover("md-outline", cx);
        window.click("md-outline-pin", cx);
        window.click(("md-heading", 1usize), cx);
        window.render_frame(cx);
        let list = this.read(cx).active_preview().unwrap().1.reading_list();
        assert!(list.logical_scroll_top().item_ix < 81);
        assert!(
            window.find(("md-block", 81usize)).bounds().bottom() <= list.viewport_bounds().bottom()
        );
        assert_eq!(window.find(("md-heading", 1usize)).selected(), Some(true));
        window.click("md-outline-pin", cx);
        window.hover(("md-block", 81usize), cx);
        window.render_frame(cx);
        assert_eq!(window.find("md-outline").expanded(), Some(false));
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn markdown_outline_jumps_to_the_second_match_inside_the_preview(cx: &mut TestAppContext) {
    let body = "正文\n\n".repeat(80);
    let text = format!("# 文档\n\n## 安装\n\n{body}```\n# 安装\n```\n\n### 安装\n\n{body}");
    let (root, window, this) = outline_fixture(cx, "preview", &text);
    let list = this.read_with(cx, |p, _| {
        p.active_preview().unwrap().1.reading_list().clone()
    });
    window_do(cx, window, |window, cx| window.press("cmd-shift-o", cx));
    assert_eq!(outline_rows(cx, &this).len(), 3);
    window_do(cx, window, |window, cx| window.input("安装", cx));
    assert_eq!(
        outline_rows(cx, &this),
        [
            ("安装".into(), "H2 · 第 3 行".into()),
            ("安装".into(), "H3 · 第 169 行".into())
        ]
    );
    window_do(cx, window, |window, cx| window.press("down", cx));
    window_do(cx, window, |window, cx| window.press("enter", cx));
    window_do(cx, window, |window, cx| {
        assert!(this.read(cx).quick_open.is_none());
        assert_eq!(list.logical_scroll_top().item_ix, 83);
        assert_eq!(
            list.bounds_for_item(83).unwrap().top(),
            list.viewport_bounds().top()
        );
        window.press("cmd-shift-o", cx);
    });
    window_do(cx, window, |window, cx| {
        window.click(("pick-row", 1usize), cx)
    });
    window_do(cx, window, |_, _| {
        assert_eq!(list.logical_scroll_top().item_ix, 1)
    });
    assert!(!source(cx, &this));
    assert_eq!(buffer(cx, &this), text);
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn markdown_outline_awaits_the_edited_block_and_keeps_the_new_selection(
    cx: &mut TestAppContext,
) {
    let (root, window, this) = outline_fixture(cx, "editing", "# 安装\n\n## 说明\n");
    window_do(cx, window, |window, cx| {
        window.click(("md-block", 0usize), cx)
    });
    window_do(cx, window, |window, cx| window.input("工具", cx));
    window_do(cx, window, |window, cx| window.press("cmd-shift-o", cx));
    window_do(cx, window, |window, cx| window.input("工具", cx));
    settle(cx, Some(window), |cx| !outline_rows(cx, &this).is_empty());
    assert_eq!(
        outline_rows(cx, &this),
        [("安装工具".into(), "H1 · 第 1 行".into())]
    );
    assert_eq!(editing(cx, &this), None);
    window_do(cx, window, |window, cx| window.press("escape", cx));
    window_do(cx, window, |window, cx| window.press("cmd-shift-o", cx));
    assert_eq!(outline_rows(cx, &this).len(), 2);
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| p.select_pane(Pane::Welcome, window, cx));
    });
    this.read_with(cx, |p, _| {
        assert_eq!(p.active, Pane::Welcome);
        assert!(p.quick_open.is_none());
    });
    assert_eq!(buffer(cx, &this), "# 安装工具\n\n## 说明\n");
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn markdown_outline_follows_source_edits_and_discards_stale_choices(cx: &mut TestAppContext) {
    let (root, window, this) = outline_fixture(cx, "source", "# 文档\n\n正文\n");
    window_do(cx, window, |window, cx| {
        assert!(window.try_find("md-outline").is_none());
        window.dispatch_action(Box::new(ToggleMarkdownPreview), cx)
    });
    window_do(cx, window, |window, cx| window.input("## 新增\n\n", cx));
    window_do(cx, window, |window, cx| window.press("cmd-shift-o", cx));
    window_do(cx, window, |window, cx| window.input("文档", cx));
    settle(cx, Some(window), |cx| !outline_rows(cx, &this).is_empty());
    assert_eq!(
        outline_rows(cx, &this),
        [("文档".into(), "H1 · 第 3 行".into())]
    );
    window_do(cx, window, |window, cx| window.press("enter", cx));
    assert!(source(cx, &this));
    window_do(cx, window, |window, cx| {
        let doc = &this.read(cx).documents[0];
        assert_eq!(doc.editor.read(cx).cursor(), "## 新增\n\n".len());
        assert!(doc.editor.read(cx).focus_handle(cx).is_focused(window));
        window.press("cmd-shift-o", cx);
    });
    window_do(cx, window, |window, cx| {
        window.dispatch_action(Box::new(ToggleMarkdownPreview), cx)
    });
    assert!(!source(cx, &this));
    this.read_with(cx, |p, _| assert!(p.quick_open.is_none()));
    window_do(cx, window, |window, cx| window.press("cmd-shift-o", cx));
    settle(cx, Some(window), |cx| outline_rows(cx, &this).len() == 2);
    window_do(cx, window, |window, cx| {
        let editor = this.read(cx).documents[0].editor.clone();
        editor.update(cx, |s, cx| {
            s.replace_text_in_range(Some(0..0), "# 新文档\n\n", window, cx)
        });
    });
    this.read_with(cx, |p, _| assert!(p.quick_open.is_none()));
    assert!(buffer(cx, &this).starts_with("# 新文档\n\n## 新增"));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn markdown_opens_rendered_and_edits_one_block_at_a_time(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-markdown-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    std::fs::write(root.join("README.md"), "# 标题\n\n第一段\n\n- 一\n- 二\n").unwrap();
    let (window, this) = open(cx, root.clone());
    let path = root.join("README.md");
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(path, Some(root.clone()), window, cx)
        })
    });
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 1) && blocks(cx, &this).len() == 3
    });
    assert!(!source(cx, &this));
    assert_eq!(blocks(cx, &this), ["# 标题", "第一段", "- 一\n- 二"]);

    // A click turns the block into its source; typing goes into the buffer.
    window_do(cx, window, |window, cx| {
        window.click(("md-block", 1usize), cx)
    });
    assert_eq!(editing(cx, &this), Some(Some(1)));
    window_do(cx, window, |window, cx| window.input("，加一句", cx));
    assert_eq!(
        buffer(cx, &this),
        "# 标题\n\n第一段，加一句\n\n- 一\n- 二\n"
    );
    this.read_with(cx, |p, _| assert!(p.documents[0].dirty));

    // Esc renders it again.
    window_do(cx, window, |window, cx| window.press("escape", cx));
    assert_eq!(editing(cx, &this), None);
    settle(cx, Some(window), |cx| {
        blocks(cx, &this)[1] == "第一段，加一句"
    });

    // The room after the last block starts a new one, a blank line away from the list.
    window_do(cx, window, |window, cx| window.click("md-tail", cx));
    assert_eq!(editing(cx, &this), Some(None));
    window_do(cx, window, |window, cx| window.input("新段落", cx));
    assert_eq!(
        buffer(cx, &this),
        "# 标题\n\n第一段，加一句\n\n- 一\n- 二\n\n新段落"
    );

    // Clicking another block ends that edit and starts this one.
    window_do(cx, window, |window, cx| {
        window.click(("md-block", 0usize), cx)
    });
    assert_eq!(editing(cx, &this), Some(Some(0)));
    window_do(cx, window, |window, cx| window.press("escape", cx));
    settle(cx, Some(window), |cx| blocks(cx, &this).len() == 4);
    assert_eq!(blocks(cx, &this)[3], "新段落");

    // ⇧⌘V shows the source editor, focused; edits there show in the preview.
    window_do(cx, window, |window, cx| {
        window.dispatch_action(Box::new(ToggleMarkdownPreview), cx)
    });
    assert!(source(cx, &this));
    window_do(cx, window, |window, cx| {
        let focused = this.read(cx).documents[0]
            .editor
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        assert!(focused);
        window.input("X", cx);
    });
    window_do(cx, window, |window, cx| {
        window.dispatch_action(Box::new(ToggleMarkdownPreview), cx)
    });
    assert!(!source(cx, &this));
    settle(cx, Some(window), |cx| {
        blocks(cx, &this).concat().contains('X')
    });

    // Find works on the source.
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| p.open_find(false, window, cx))
    });
    assert!(source(cx, &this));
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
async fn markdown_block_blur_saves_the_latest_text_only_on_focus_change(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-markdown-blur-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let path = root.join("a.md");
    std::fs::write(&path, "one\n\ntwo\n").unwrap();
    let (window, this) = open(cx, root.clone());
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(path.clone(), Some(root.clone()), window, cx)
        });
    });
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| !p.documents.is_empty()) && blocks(cx, &this).len() == 2
    });

    for mode in [
        crate::save::AutoSave::Off,
        crate::save::AutoSave::AfterDelay,
        crate::save::AutoSave::OnFocusChange,
    ] {
        cx.update(|cx| cx.global_mut::<crate::settings::Settings>().auto_save = mode);
        window_do(cx, window, |window, cx| {
            window.activate_window();
            window.click(("md-block", 0usize), cx);
        });
        assert_eq!(editing(cx, &this), Some(Some(0)));
        // Blur in the same update as the last keystroke: Change/version notifications may
        // still be queued when the textarea loses focus.
        window_do(cx, window, |window, cx| {
            window.input("X", cx);
            let focus = this.read(cx).focus_handle.clone();
            focus.focus(window, cx);
        });
        assert_eq!(editing(cx, &this), None);
        let latest = buffer(cx, &this);
        assert!(latest.contains('X'));
        if mode == crate::save::AutoSave::OnFocusChange {
            settle(cx, Some(window), |cx| {
                this.read_with(cx, |p, _| !p.documents[0].dirty && !p.documents[0].saving)
            });
            assert_eq!(std::fs::read_to_string(&path).unwrap(), latest);
        } else {
            // No fake clock advancement: AfterDelay must not save immediately on Blur.
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\n\ntwo\n");
            this.read_with(cx, |p, _| {
                assert!(p.documents[0].dirty);
                assert!(!p.documents[0].saving);
            });
        }
        cx.update(|cx| {
            cx.global_mut::<crate::settings::Settings>().auto_save = crate::save::AutoSave::Off
        });
        settle(cx, Some(window), |cx| {
            blocks(cx, &this)[0] == latest.split("\n\n").next().unwrap()
        });
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
async fn markdown_block_blur_does_not_recreate_a_deleted_file(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root =
        std::env::temp_dir().join(format!("zj-markdown-blur-deleted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let path = root.join("a.md");
    std::fs::write(&path, "one\n").unwrap();
    let (window, this) = open(cx, root.clone());
    cx.update(|cx| {
        cx.global_mut::<crate::settings::Settings>().auto_save =
            crate::save::AutoSave::OnFocusChange
    });
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(path.clone(), Some(root.clone()), window, cx)
        });
    });
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| !p.documents.is_empty()) && !blocks(cx, &this).is_empty()
    });
    window_do(cx, window, |window, cx| {
        window.activate_window();
        window.click(("md-block", 0usize), cx);
    });
    std::fs::remove_file(&path).unwrap();
    // The watcher normally supplies this state; set it directly to avoid watcher timing.
    this.update(cx, |p, _| p.documents[0].deleted = true);
    window_do(cx, window, |window, cx| {
        window.input("X", cx);
        let focus = this.read(cx).focus_handle.clone();
        focus.focus(window, cx);
    });
    assert_eq!(editing(cx, &this), None);
    assert!(!path.exists());
    this.read_with(cx, |p, _| {
        assert!(p.documents[0].dirty);
        assert!(!p.documents[0].saving);
    });
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
async fn local_images_resolve_remote_ones_do_not_and_relative_links_open_here(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-markdown-images-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("docs/img")).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&4u32.to_be_bytes());
    png.extend_from_slice(&4u32.to_be_bytes());
    std::fs::write(root.join("docs/img/a.png"), png).unwrap();
    std::fs::write(root.join("docs/other.md"), "# 另一个\n").unwrap();
    std::fs::write(
        root.join("docs/guide.md"),
        "![本地](img/a.png)\n\n![远程](https://example.com/b.png)\n\n[另一个](other.md)\n",
    )
    .unwrap();
    let (window, this) = open(cx, root.clone());
    let path = root.join("docs/guide.md");
    let folder = Some(root.clone());
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| p.open_file(path, folder, window, cx));
    });
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| {
            p.documents
                .first()
                .and_then(|d| d.markdown.as_ref())
                .is_some_and(|md| md.images.len() == 2)
        })
    });
    this.read_with(cx, |p, _| {
        let images = &p.documents[0].markdown.as_ref().unwrap().images;
        assert_eq!(
            images.get("img/a.png"),
            Some(&crate::md_images::Resolved::Local(
                root.join("docs/img/a.png")
            ))
        );
        assert!(matches!(
            images.get("https://example.com/b.png"),
            Some(crate::md_images::Resolved::Blocked(_))
        ));
    });

    let id = this.read_with(cx, |p, _| p.documents[0].id);
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| p.markdown_link(id, "other.md", window, cx));
    });
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 2)
    });
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
async fn relative_markdown_links_follow_a_document_outside_the_workspace(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-markdown-outside-{}", std::process::id()));
    std::fs::create_dir_all(root.join("workspace")).unwrap();
    std::fs::create_dir_all(root.join("notes")).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    std::fs::write(root.join("notes/guide.md"), "[other](other.md)").unwrap();
    std::fs::write(root.join("notes/other.md"), "# other").unwrap();
    let (handle, this) = open(cx, root.join("workspace"));
    window_do(cx, handle, |window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(root.join("notes/guide.md"), None, window, cx)
        });
    });
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 1)
    });
    window_do(cx, handle, |window, cx| {
        this.update(cx, |p, cx| {
            p.markdown_link(p.documents[0].id, "other.md", window, cx)
        });
    });
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.documents.len() == 2 || p.message.contains("失败")
        })
    });
    this.read_with(cx, |p, _| {
        assert_eq!(
            p.documents.len(),
            2,
            "relative link was rejected: {}",
            p.message
        );
        assert_eq!(p.active_document().unwrap().0, root.join("notes/other.md"));
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn a_block_is_not_edited_from_a_split_of_older_text(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-markdown-stale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    std::fs::write(root.join("a.md"), "one\n\ntwo\n").unwrap();
    let (window, this) = open(cx, root.clone());
    let path = root.join("a.md");
    window_do(cx, window, |window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(path, Some(root.clone()), window, cx)
        })
    });
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 1) && blocks(cx, &this).len() == 2
    });
    let (id, editor) = this.read_with(cx, |p, _| {
        (p.documents[0].id, p.documents[0].editor.clone())
    });
    // Text arrives from elsewhere (an external edit, a reload); the click comes before the new split.
    cx.update_window(window.into(), |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.replace_text_in_range(Some(0..0), "zero\n\n", window, cx)
        });
    })
    .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.markdown_edit(id, Some(5), window, cx));
    })
    .unwrap();
    assert_eq!(editing(cx, &this), None);
    let _ = std::fs::remove_dir_all(&root);
}
