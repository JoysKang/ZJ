use super::super::{
    feature_ui_tests::Fixture,
    test_support::{open, settle},
};
use super::*;
use core::prelude::v1::test;
use std::fs;

#[test]
fn combined_conflicts_have_one_entry_while_partial_stages_have_two() {
    let status = workspace_editor_git::parse_status(
        b"u UU N... 100644 100644 100644 100644 abc def ghi conflict\0\
            1 MM N... 100644 100644 100644 abc def partial\0",
    )
    .unwrap();
    let sides = [DiffSide::Staged, DiffSide::Worktree];
    assert_eq!(
        sides.map(|s| in_change_group(&status.changes[0], s)),
        [false, true]
    );
    assert_eq!(
        sides.map(|s| in_change_group(&status.changes[1], s)),
        [true, true]
    );
}

#[gpui_kit::test]
async fn combined_context_is_small_even_when_git_settings_join_hunks(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = Fixture::new("combined-context");
    repo.git(&["init", "-q"]);
    repo.git(&["config", "diff.interHunkContext", "1000"]);
    let path = repo.0.join("sample.txt");
    let original = (1..=30).map(|n| format!("line {n}\n")).collect::<String>();
    fs::write(&path, &original).unwrap();
    repo.git(&["add", "sample.txt"]);
    fs::write(
        &path,
        original
            .replace("line 6\n", "six\n")
            .replace("line 12\n", "twelve\n")
            .replace("line 25\n", "last\n"),
    )
    .unwrap();
    let (handle, this) = open(cx, repo.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_combined(0, window, cx));
        window.render_frame(cx);
        window.click(("review-fold", 0usize), cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined.as_ref().unwrap().cache.contains_key(&1)
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        let body = &this.read(cx).combined.as_ref().unwrap().cache[&1].body;
        assert_eq!((body.added, body.deleted), (3, 3));
        assert_eq!(
            body.lines.iter().map(|l| l.number).collect::<Vec<_>>(),
            [
                3, 4, 5, 6, 6, 7, 8, 9, 10, 11, 12, 12, 13, 14, 15, 22, 23, 24, 25, 25, 26, 27, 28
            ]
        );
        assert_eq!(
            body.lines
                .iter()
                .filter(|l| l.skipped > 0)
                .map(|l| (l.number, l.skipped))
                .collect::<Vec<_>>(),
            [(22, 6)]
        );
        window.render_frame(cx);
        assert!(this.read(cx).combined.as_ref().unwrap().sections[0].collapsed);
        window.click(("review-open", 1usize), cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.diff.source.is_some())
    });
    this.read_with(cx, |p, _| {
        assert!(p.diff.source.as_ref().unwrap().0.contains(" line 18\n"))
    });
}

#[gpui_kit::test]
async fn combined_progress_tracks_disk_files_across_filter_folds_and_edits(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let repo = Fixture::new("combined-progress");
    repo.git(&["init", "-q"]);
    let path = repo.0.join("a.txt");
    fs::write(&path, "original\n").unwrap();
    repo.git(&["add", "a.txt"]);
    fs::write(&path, "disk\n").unwrap();
    fs::write(repo.0.join("b.txt"), "other\n").unwrap();
    let (handle, this) = open(cx, repo.0.clone());
    cx.simulate_window_resize(handle.into(), size(px(760.), px(600.)));
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(window.viewport_size(), size(px(760.), px(600.)));
        this.update(cx, |p, cx| p.open_combined(0, window, cx));
        window.render_frame(cx);
        let expand = window.find("review-expand-all").bounds();
        assert!(expand.right() <= window.viewport_size().width);
        assert!(expand.top() < window.find("review-progress").bounds().bottom());
        window.click("review-fold-all", cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!((r.reviewed, r.total, r.visible.len()), (0, 2, 3));
        assert!(r.sections.iter().all(|s| s.collapsed));
        assert!(r.task.is_none());
        window.click("review-next", cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.selected, Some(2));
        assert!(!r.sections[2].collapsed);
        window.click("review-expand-all", cx);
        window.render_frame(cx);
        assert!(
            this.read(cx)
                .combined
                .as_ref()
                .unwrap()
                .sections
                .iter()
                .all(|s| !s.collapsed)
        );
        window.click("review-prev-file", cx);
        window.render_frame(cx);
        assert_eq!(this.read(cx).combined.as_ref().unwrap().selected, Some(1));
        window.hover(("review-open", 1usize), cx);
        window.render_frame(cx);
        assert!(window.find(("review-diff", 1usize)).visible());
        window.click(("review-current", 1usize), cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| matches!(p.active, Pane::Document(_)))
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("review-mark", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.combined.as_ref().unwrap().reviewed == 1)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("源代码管理", cx);
        window.render_frame(cx);
        for staged in [true, false] {
            let row = file_row(this.read(cx), 0, 0, staged);
            assert!(window.find(("scm-reviewed", row.1)).visible());
        }
        window.click("review-queue-pending", cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!((r.reviewed, r.total), (1, 2));
        assert_eq!(r.visible, [2]);
        assert!(window.try_find(("review-open", 0usize)).is_none());
        assert!(window.try_find(("review-open", 2usize)).is_some());
    })
    .unwrap();
    fs::write(&path, "next\n").unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.refresh_review(Some(std::slice::from_ref(&path)), window, cx)
        });
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.combined.as_ref().unwrap().visible.len() == 3)
    });
    this.read_with(cx, |p, _| {
        let r = p.combined.as_ref().unwrap();
        assert!(r.pending_only);
        assert_eq!((r.reviewed, r.total), (0, 2));
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), "next\n");
}
use gpui_kit::{TestAppContext, test::TestWindowExt};

pub(super) fn file_row(
    p: &Workbench,
    group: usize,
    index: usize,
    staged: bool,
) -> (&'static str, usize) {
    let row = p.rows.iter().position(|row| matches!(row, Row::File(g, i, side, _) if *g == group && *i == index && matches!(side, DiffSide::Staged) == staged)).unwrap();
    ("scm-row", row)
}

#[gpui_kit::test]
async fn combined_sidebar_clicks_and_mode_preference(cx: &mut TestAppContext) {
    use crate::settings::Settings;
    cx.executor().allow_parking();
    let repo = Fixture::new("review-modes");
    repo.git(&["init", "-q"]);
    let path = repo.0.join("a.txt");
    fs::write(&path, "staged\n").unwrap();
    repo.git(&["add", "a.txt"]);
    fs::write(&path, "disk\n").unwrap();
    let (handle, this) = open(cx, repo.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("源代码管理", cx);
        window.render_frame(cx);
        assert_eq!(this.read(cx).active, Pane::Combined);
        assert!(cx.global::<Settings>().combined_review);
        let staged = file_row(this.read(cx), 0, 0, true);
        let worktree = file_row(this.read(cx), 0, 0, false);
        window.click("review-fold-all", cx);
        window.click(worktree, cx);
        window.render_frame(cx);
        let p = this.read(cx);
        let r = p.combined.as_ref().unwrap();
        assert!(p.diff.tab.is_none());
        assert_eq!(r.selected, Some(1));
        assert!(r.sections[0].collapsed && !r.sections[1].collapsed);
        assert_eq!(window.find(worktree).selected(), Some(true));
        assert_eq!(window.find(staged).selected(), Some(false));
        window.double_click(staged, cx);
        assert_eq!(this.read(cx).active, Pane::Diff);
        assert!(this.read(cx).diff_staged());
        window.click(worktree, cx);
        assert_eq!(this.read(cx).active, Pane::Combined);
        window.click("review-mode", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let staged = file_row(this.read(cx), 0, 0, true);
        assert_eq!(
            window.within("popup-menu").find(1usize).label(),
            Some("单文件审阅")
        );
        window.within("popup-menu").click(1usize, cx);
        assert_eq!(this.read(cx).active, Pane::Diff);
        assert!(!this.read(cx).diff_staged());
        assert!(!cx.global::<Settings>().combined_review);
        window.click(staged, cx);
        assert!(this.read(cx).diff_staged());
        window.click("源代码管理", cx);
        assert_eq!(this.read(cx).active, Pane::Diff);
    })
    .unwrap();
    settle(cx, Some(handle), |_| !Settings::load().combined_review);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("review-mode", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.within("popup-menu").find(0usize).label(),
            Some("集中审阅")
        );
        window.within("popup-menu").click(0usize, cx);
        assert_eq!(this.read(cx).active, Pane::Combined);
        assert_eq!(this.read(cx).combined.as_ref().unwrap().selected, Some(0));
        assert!(cx.global::<Settings>().combined_review);
    })
    .unwrap();
    settle(cx, Some(handle), |_| Settings::load().combined_review);
    assert_eq!(fs::read_to_string(path).unwrap(), "disk\n");
}

#[gpui_kit::test]
async fn combined_repo_switch_restores_only_navigation_and_scroll_tracks_the_sidebar(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = Fixture::new("review-navigation");
    for name in ["a", "b"] {
        root.git(&["init", "-q", name]);
        fs::write(root.0.join(name).join("same.txt"), name).unwrap();
    }
    for n in 0..90 {
        fs::write(root.0.join(format!("b/z{n:02}.txt")), "example\n").unwrap();
    }
    let (handle, this) = open(cx, root.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        let a = this
            .read(cx)
            .groups
            .iter()
            .position(|g| g.repo.worktree.ends_with("a"))
            .unwrap();
        let b = 1 - a;
        window.render_frame(cx);
        window.click("源代码管理", cx);
        assert!(
            this.read(cx)
                .combined
                .as_ref()
                .unwrap()
                .repo
                .worktree
                .ends_with("a")
        );
        window.click(("scm-repo-fold", b), cx);
        assert!(!this.read(cx).groups[b].expanded);
        assert!(
            this.read(cx)
                .combined
                .as_ref()
                .unwrap()
                .repo
                .worktree
                .ends_with("a")
        );
        window.click(("scm-repo-name", b), cx);
        assert!(this.read(cx).groups[b].expanded);
        window.click("review-fold-all", cx);
        let row = file_row(this.read(cx), b, 1, false);
        window.click(row, cx);
        window.render_frame(cx);
        assert_eq!(this.read(cx).combined.as_ref().unwrap().selected, Some(1));
        let keyboard = this.read(cx).scm_selected_index();
        window.scroll(
            ("review-open", 2usize),
            ScrollDelta::Pixels(point(px(0.), px(-280.))),
            cx,
        );
        window.render_frame(cx);
        let p = this.read(cx);
        let r = p.combined.as_ref().unwrap();
        let top = r.top();
        assert!(top.item_ix > 2);
        assert!(r.selected.is_none());
        assert_eq!(p.scm_selected_index(), keyboard);
        assert_eq!(
            window
                .find(file_row(p, b, r.sections[top.item_ix].index, false))
                .selected(),
            Some(true)
        );
        let cancel = r.cancel.clone();
        window.click(("scm-repo-name", a), cx);
        assert!(cancel.load(Ordering::Relaxed));
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.sections.len(), 1);
        assert!(!r.sections[0].collapsed);
        window.click(("scm-repo-name", b), cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.top().item_ix, top.item_ix);
        assert_eq!(r.top().offset_in_item, top.offset_in_item);
        assert!(!r.sections[1].collapsed && r.sections[2].collapsed);
        assert!(r.cache.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn combined_stats_only_expose_fresh_text_for_the_same_repo_index_and_side(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = Fixture::new("review-stats");
    for name in ["a", "b"] {
        root.git(&["init", "-q", name]);
        let path = root.0.join(name).join("file.txt");
        fs::write(&path, "one\ntwo\n").unwrap();
        root.git(&["-C", name, "add", "file.txt"]);
        fs::write(path, "one\nthree\n").unwrap();
        fs::write(root.0.join(name).join("empty.txt"), "").unwrap();
    }
    let (handle, this) = open(cx, root.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_combined(0, window, cx));
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.combined.as_ref().unwrap().cache.len() == 3)
    });
    this.update(cx, |p, _| {
        let r = p.combined.as_ref().unwrap();
        let file = r.sections.iter().find(|s| s.key.staged).unwrap().index;
        let empty = 1 - file;
        assert_eq!(p.review_stats(0, file, DiffSide::Staged), Some((2, 0)));
        assert_eq!(p.review_stats(0, file, DiffSide::Worktree), Some((1, 1)));
        assert_eq!(p.review_stats(1, file, DiffSide::Staged), None);
        assert_eq!(p.review_stats(0, empty, DiffSide::Worktree), None);
        assert_eq!(p.review_stats(0, empty, DiffSide::Staged), None);
        assert_eq!(p.review_stats(0, usize::MAX, DiffSide::Worktree), None);
        p.refresh_combined();
        assert_eq!(p.review_stats(0, file, DiffSide::Worktree), None);
        assert!(p.combined.as_ref().unwrap().task.is_none());
    });
}

#[gpui_kit::test]
async fn combined_header_actions_are_keyboard_accessible_without_hover(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = Fixture::new("review-keyboard");
    repo.git(&["init", "-q"]);
    let path = repo.0.join("both.txt");
    fs::write(&path, "first\n").unwrap();
    repo.git(&["add", "both.txt"]);
    fs::write(&path, "second\n").unwrap();
    let (handle, this) = open(cx, repo.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("源代码管理", cx);
        window.render_frame(cx);
        let disk = ("review-current", 0usize);
        let diff = ("review-diff", 0usize);
        assert_eq!(
            window.find(disk).label(),
            Some("打开原文件 both.txt（已暂存）")
        );
        assert_eq!(
            window.find(diff).label(),
            Some("打开完整 Diff both.txt（已暂存）")
        );
        for _ in 0..50 {
            window.press("tab", cx);
            window.render_frame(cx);
            if window.find(disk).focused() == Some(true) {
                break;
            }
        }
        assert_eq!(window.find(disk).focused(), Some(true));
        assert!(window.find(disk).visible());
        window.press("tab", cx);
        window.render_frame(cx);
        assert_eq!(window.find(diff).focused(), Some(true));
        assert!(window.find(diff).visible());
        window.press("enter", cx);
        assert!(this.read(cx).diff_staged());
        assert_eq!(this.read(cx).diff.tab.as_ref().unwrap().path, path);
    })
    .unwrap();
}

#[gpui_kit::test]
async fn combined_sticky_header_tracks_scroll_and_yields_to_the_next_file(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = Fixture::new("review-sticky");
    repo.git(&["init", "-q"]);
    let dir = repo.0.join("src/a/long/parent/directory/with/a/deep/leaf");
    fs::create_dir_all(&dir).unwrap();
    for (name, count) in [("first.rs", 10_000), ("second.rs", 48)] {
        fs::write(dir.join(name), "let example = true;\n".repeat(count)).unwrap();
    }
    let (handle, this) = open(cx, repo.0.clone());
    cx.simulate_window_resize(handle.into(), size(px(760.), px(600.)));
    let first = ("review-open", 0usize);
    let second = ("review-open", 1usize);
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(window.viewport_size(), size(px(760.), px(600.)));
        window.click("源代码管理", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined.as_ref().unwrap().cache.contains_key(&0)
        })
    });
    let top = cx
        .update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let top = window.find(first).bounds().top();
            let p = this.read(cx);
            assert_eq!(p.review_stats(0, 0, DiffSide::Worktree), Some((10_000, 0)));
            let list = p.combined.as_ref().unwrap().list.clone();
            assert!(window.find(first).bounds().size.width >= theme::DIFF_GUTTER);
            assert!(
                window.find(("review-diff", 0usize)).bounds().right()
                    <= list.viewport_bounds().right() - theme::FIND_RIGHT
            );
            let delta = list.viewport_bounds().bottom()
                - list.bounds_for_item(0).unwrap().bottom()
                - theme::ROW_HEIGHT * 4.;
            assert!(delta < -theme::CODE_HEADER_HEIGHT);
            window.scroll(first, ScrollDelta::Pixels(point(Pixels::ZERO, delta)), cx);
            window.render_frame(cx);
            assert!(list.logical_scroll_top().offset_in_item > theme::CODE_HEADER_HEIGHT);
            assert_eq!(window.find(first).bounds().top(), top);
            top
        })
        .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined.as_ref().unwrap().cache.contains_key(&1)
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let half = theme::CODE_HEADER_HEIGHT / 2.;
        let delta = top + half - window.find(second).bounds().top();
        window.scroll(first, ScrollDelta::Pixels(point(Pixels::ZERO, delta)), cx);
        window.render_frame(cx);
        assert_eq!(window.find(second).bounds().top(), top + half);
        assert!((window.find(first).bounds().top() - (top - half)).abs() <= theme::INDICATOR);
        window.scroll(
            second,
            ScrollDelta::Pixels(point(Pixels::ZERO, -half * 3.)),
            cx,
        );
        window.render_frame(cx);
        assert_eq!(window.find(second).bounds().top(), top);
        window.hover(second, cx);
        window.click(("review-fold", 1usize), cx);
        window.render_frame(cx);
        assert!(this.read(cx).combined.as_ref().unwrap().sections[1].collapsed);
        window.hover(second, cx);
        window.render_frame(cx);
        window.click(("review-diff", 1usize), cx);
        let p = this.read(cx);
        assert_eq!(p.active, Pane::Diff);
        assert_eq!(p.diff.tab.as_ref().unwrap().path, dir.join("second.rs"));
    })
    .unwrap();
}

#[gpui_kit::test]
async fn combined_last_file_stays_visible_when_previous_patches_arrive(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = Fixture::new("review-bottom");
    repo.git(&["init", "-q"]);
    for i in 0..15 {
        fs::write(repo.0.join(format!("{i:02}.txt")), "change\n".repeat(20)).unwrap();
    }
    let (handle, this) = open(cx, repo.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("源代码管理", cx);
        window.render_frame(cx);
        window.click(file_row(this.read(cx), 0, 14, false), cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            let r = p.combined.as_ref().unwrap();
            r.task.is_none() && !r.cache.is_empty()
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.selected, Some(14));
        assert!(
            r.cache.contains_key(&14),
            "selected file was displaced by lazy patches"
        );
        assert!(window.find(("review-open", 14usize)).visible());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn combined_refresh_never_reopens_over_a_later_document(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = Fixture::new("review-focus");
    repo.git(&["init", "-q"]);
    let path = repo.0.join("a.txt");
    fs::write(&path, "first\n").unwrap();
    let (handle, this) = open(cx, repo.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("源代码管理", cx);
        window.hover(("review-open", 0usize), cx);
        window.render_frame(cx);
        window.click(("review-current", 0usize), cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| matches!(p.active, Pane::Document(_)))
    });
    let active = this.read_with(cx, |p, _| p.active);
    fs::write(repo.0.join("b.txt"), "new\n").unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.refresh(window, cx))
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            !p.loading && p.combined.as_ref().unwrap().total == 2
        })
    });
    this.read_with(cx, |p, _| {
        assert_eq!(p.active, active);
        assert!(p.combined.as_ref().unwrap().task.is_none());
    });
}

#[gpui_kit::test]
async fn combined_review_keeps_sides_separate_and_cancels_on_close(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = Fixture::new("combined");
    repo.git(&["init", "-q"]);
    let a = repo.0.join("a.txt");
    std::fs::write(&a, "index\n").unwrap();
    repo.git(&["add", "a.txt"]);
    std::fs::write(&a, "disk\n").unwrap();
    for i in 0..130 {
        std::fs::write(repo.0.join(format!("z{i:03}.txt")), "new\n").unwrap();
    }
    let (handle, this) = open(cx, repo.0.clone());
    cx.simulate_window_resize(handle.into(), size(px(850.), px(650.)));
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(window.viewport_size(), size(px(850.), px(650.)));
        this.update(cx, |p, cx| p.run_reading_action(&ReviewChanges, window, cx));
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined
                .as_ref()
                .is_some_and(|r| r.cache.contains_key(&2))
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.read_with(cx, |p, _| {
            let r = p.combined.as_ref().unwrap();
            assert_eq!(r.sections.len(), 132);
            assert!(!r.cache.contains_key(&131));
            assert!(
                r.sections[0].key.staged
                    && !r.sections[1].key.staged
                    && r.sections[2].key.untracked
            );
            assert_eq!(r.cache[&0].body.lines[0].text, "+index");
            assert_eq!(r.cache[&1].body.lines[1].text, "+disk");
            assert_eq!(r.cache[&2].body.lines[0].text, "+new");
        });
        window.render_frame(cx);
        window.click(("review-fold", 0usize), cx);
        this.update(cx, |p, cx| {
            let r = p.combined.as_ref().unwrap();
            assert!(r.sections[0].collapsed && !r.sections[1].collapsed);
            std::fs::write(&a, "updated\n").unwrap();
            p.refresh(window, cx);
        });
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined
                .as_ref()
                .unwrap()
                .cache
                .get(&1)
                .is_some_and(|v| v.fresh && v.body.lines.iter().any(|l| l.text == "+updated"))
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(this.read(cx).combined.as_ref().unwrap().sections[0].collapsed);
        window.click(("review-open", 1usize), cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.active == Pane::Diff && p.diff.source.is_some())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            assert!(!p.diff_staged());
            assert_eq!(p.diff.tab.as_ref().unwrap().path, a);
            p.select_pane(Pane::Combined, window, cx);
            let r = p.combined.as_mut().unwrap();
            r.list.scroll_to(ListOffset {
                item_ix: 100,
                ..Default::default()
            });
            p.refresh_combined();
            assert_eq!(
                p.combined
                    .as_ref()
                    .unwrap()
                    .list
                    .logical_scroll_top()
                    .item_ix,
                100
            );
        });
        window.render_frame(cx);
        this.update(cx, |p, cx| {
            let r = p.combined.as_ref().unwrap();
            assert!(r.task.is_some());
            let cancel = r.cancel.clone();
            // Replacement previews bypass show_pane, as do history snapshots.
            let mut tab = p.diff.tab.clone().unwrap();
            tab.source = DiffSource::Local("".into(), "替换预览");
            tab.checkpoint = None;
            p.show_diff_tab(tab, window, cx);
            assert!(cancel.load(Ordering::Relaxed));
            p.select_pane(Pane::Combined, window, cx);
        });
        window.render_frame(cx);
        this.update(cx, |p, cx| {
            let r = p.combined.as_ref().unwrap();
            assert!(r.task.is_some());
            let cancel = r.cancel.clone();
            p.close_editor(window, cx);
            assert!(cancel.load(Ordering::Relaxed));
        });
    })
    .unwrap();
    cx.run_until_parked();
    this.read_with(cx, |p, _| {
        assert!(p.combined.is_none());
        assert_eq!(p.active, Pane::Diff);
    });
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "updated\n");
    std::fs::write(&a, "index\n").unwrap();
    repo.git(&["diff", "--quiet", "--", "a.txt"]);
}
