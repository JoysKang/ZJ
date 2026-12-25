use super::super::{
    feature_ui_tests::Fixture,
    test_support::{open, settle},
};
use super::tests::file_row;
use super::*;
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, test::TestWindowExt};
use std::fs;

#[gpui_kit::test]
async fn combined_studio_reflows_at_the_same_hunk_and_keeps_space_read_only(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    cx.update(|cx| cx.bind_keys(crate::workbench::scm_key_bindings()));
    let repo = Fixture::new("studio-layout");
    repo.git(&["init", "-q"]);
    let path = repo.0.join("a.txt");
    let source = (0..100).map(|n| format!("line {n}\n")).collect::<String>();
    fs::write(&path, &source).unwrap();
    repo.git(&["add", "a.txt"]);
    fs::write(
        &path,
        source
            .replace("line 5\n", "five\n")
            .replace("line 40\n", "forty\n")
            .replace("line 82\n", "others\n"),
    )
    .unwrap();
    fs::write(repo.0.join("other.txt"), "another\n").unwrap();
    let (handle, this) = open(cx, repo.0.clone());
    cx.simulate_window_resize(handle.into(), size(px(760.), px(610.)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-shift-g", cx);
        window.render_frame(cx);
        assert_eq!(window.viewport_size(), size(px(760.), px(610.)));
        assert!(window.find("review-queue").visible());
        window.click(file_row(this.read(cx), 0, 0, false), cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined
                .as_ref()
                .unwrap()
                .body(1)
                .is_some_and(|b| b.hunks.len() == 3)
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // Regression: the change tree no longer expands the current file into its hunks; the
        // review itself shows them. Jump the way the wide layout's margin does.
        assert!(window.try_find(("review-hunk", 0usize)).is_none());
        this.update(cx, |p, cx| {
            let token = p.combined.as_ref().unwrap().cancel.clone();
            p.choose_review(token, 1, Some(1), window, cx);
        });
        window.render_frame(cx);
        let check = |cx: &App| {
            let p = this.read(cx);
            let r = p.combined.as_ref().unwrap();
            assert_eq!(r.current_index(), Some(1));
            assert_eq!(r.current_hunk(), 1);
            assert_eq!(r.top().item_ix, 1);
            assert_eq!(
                r.top().offset_in_item,
                theme::ROW_HEIGHT * r.target_row as f32
            );
            assert_eq!(p.write_generation, 0);
        };
        check(cx);
        window.click("review-split", cx);
        window.render_frame(cx);
        check(cx);
        assert!(window.try_find("review-queue").is_none());
        assert!(this.read(cx).combined.as_ref().unwrap().layout.split);
        window.press("space", cx);
        window.render_frame(cx);
        check(cx);
        assert!(window.find("review-margin").visible());
        window.press("q", cx);
        window.render_frame(cx);
        assert!(window.find(file_row(this.read(cx), 0, 1, false)).visible());
        assert!(this.read(cx).review_focused_layout());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.find("review-margin").visible());
        window.click("review-clean", cx);
        window.render_frame(cx);
        check(cx);
        assert!(this.read(cx).combined.as_ref().unwrap().layout.clean);
        window.press("escape", cx);
        window.render_frame(cx);
        check(cx);
        assert!(!this.read(cx).review_focused_layout());
        window.click("review-inline", cx);
        window.render_frame(cx);
        check(cx);
        assert!(window.find("review-queue").visible());
        assert!(window.find("review-advance").bounds().right() <= window.viewport_size().width);
        window.press("down", cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.current_hunk(), 2);
        assert_eq!(
            r.top().offset_in_item,
            theme::ROW_HEIGHT * r.target_row as f32
        );
        window.press("j", cx);
        window.render_frame(cx);
        assert_eq!(
            this.read(cx).combined.as_ref().unwrap().current_index(),
            Some(2)
        );
        window.press("k", cx);
        window.render_frame(cx);
        assert_eq!(
            this.read(cx).combined.as_ref().unwrap().current_index(),
            Some(1)
        );
        window.press("f", cx);
        window.render_frame(cx);
        assert!(this.read(cx).quick_open.is_some());
        window.input("other.txt", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert_eq!(
            this.read(cx).combined.as_ref().unwrap().current_index(),
            Some(2)
        );
        assert_eq!(this.read(cx).write_generation, 0);
    })
    .unwrap();
    let blob = std::process::Command::new("git")
        .current_dir(&repo.0)
        .args(["show", ":a.txt"])
        .output()
        .unwrap();
    assert!(blob.status.success());
    assert_eq!(blob.stdout, source.as_bytes());
}

#[gpui_kit::test]
async fn combined_studio_checkpoint_rejects_stale_content_and_advances_once(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let repo = Fixture::new("studio-read");
    repo.git(&["init", "-q"]);
    let a = repo.0.join("a.txt");
    fs::write(&a, "index\n").unwrap();
    repo.git(&["add", "a.txt"]);
    fs::write(&a, "first\n").unwrap();
    for f in ["b.txt", "c.txt"] {
        fs::write(repo.0.join(f), "new\n").unwrap();
    }
    let (handle, this) = open(cx, repo.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("源代码管理", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.combined.as_ref().unwrap().body(1).is_some())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("review-advance", cx);
        assert!(this.read(cx).message.contains("暂存区"));
        window.click(file_row(this.read(cx), 0, 0, false), cx);
        window.render_frame(cx);
        let before = fs::metadata(&a).unwrap().modified().unwrap();
        fs::write(&a, "other\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&a)
            .unwrap()
            .set_modified(before)
            .unwrap();
        window.click("review-advance", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.combined.as_ref().unwrap().mark.is_none())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.reviewed, 0);
        assert_eq!(r.current_index(), Some(1));
        this.update(cx, |p, cx| {
            p.refresh_combined();
            cx.notify();
        });
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined
                .as_ref()
                .unwrap()
                .body(1)
                .is_some_and(|b| b.lines.iter().any(|l| l.text == "+other"))
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("review-queue-pending", cx);
        window.render_frame(cx);
        window.click("review-advance", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.combined.as_ref().unwrap().reviewed == 1)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.visible, [2, 3]);
        assert_eq!(r.current_index(), Some(2));
        window.render_frame(cx);
        window.click("review-queue-all", cx);
        window.render_frame(cx);
        window.click(
            ("review-queue-mark", file_row(this.read(cx), 0, 0, false).1),
            cx,
        );
        let p = this.read(cx);
        assert_eq!(p.combined.as_ref().unwrap().reviewed, 0);
        assert_eq!(p.write_generation, 0);
    })
    .unwrap();
}
