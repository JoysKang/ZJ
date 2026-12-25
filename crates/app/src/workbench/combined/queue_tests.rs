use super::super::tests::file_row;
use super::*;
use crate::workbench::{
    feature_ui_tests::Fixture,
    test_support::{open, settle},
};
use core::prelude::v1::test;
use gpui_kit::test::TestWindowExt;
use std::fs;

#[gpui_kit::test]
async fn review_queue_keeps_both_sides_and_groups_nonadjacent_files(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = Fixture::new("review-queue-partial");
    repo.git(&["init", "-q"]);
    fs::create_dir_all(repo.0.join("src/sub")).unwrap();
    fs::write(repo.0.join("src/a.txt"), "index\n").unwrap();
    fs::write(repo.0.join("src/sub/b.txt"), "nested\n").unwrap();
    repo.git(&["add", "src"]);
    fs::write(repo.0.join("src/a.txt"), "disk\n").unwrap();
    fs::write(repo.0.join("src/z.txt"), "other\n").unwrap();
    let (handle, this) = open(cx, repo.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("源代码管理", cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!((r.total, r.sections.len()), (3, 4));
        let p = this.read(cx);
        let staged = file_row(p, 0, 0, true);
        let disk = file_row(p, 0, 0, false);
        assert!(window.find(staged).label().unwrap().contains("暂存的更改"));
        assert!(window.find(disk).label().unwrap().contains("src/a.txt"));
        let order: Vec<_> = p
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::File(_, i, side, _) => Some((*i, *side as usize)),
                _ => None,
            })
            .collect();
        assert_eq!(
            order,
            r.sections
                .iter()
                .map(|s| (s.index, s.key.side() as usize))
                .collect::<Vec<_>>()
        );
        window.click(disk, cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(r.selected, Some(2));
        assert!(r.focus.is_focused(window));
        assert_eq!(window.find(disk).selected(), Some(true));
        assert_eq!(window.find(staged).selected(), Some(false));
        window.press("j", cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert_eq!(
            r.sections[r.current_index().unwrap()].key.path,
            std::path::Path::new("src/z.txt")
        );
        let folder = this
            .read(cx)
            .rows
            .iter()
            .position(|row| matches!(row, Row::Folder(_, _, DiffSide::Worktree)))
            .unwrap();
        window.click(("scm-row", folder), cx);
        window.render_frame(cx);
        assert!(
            !this
                .read(cx)
                .rows
                .iter()
                .any(|row| matches!(row, Row::File(_, _, DiffSide::Worktree, _)))
        );
        assert!(window.find(staged).visible());
        window.click(("scm-row", folder), cx);
        window.render_frame(cx);
        window.click("review-queue-pending", cx);
        assert!(this.read(cx).combined.as_ref().unwrap().pending_only);
        window.click("review-queue-all", cx);
        assert!(!this.read(cx).combined.as_ref().unwrap().pending_only);
        window.double_click(staged, cx);
        assert_eq!(this.read(cx).active, Pane::Diff);
        assert!(this.read(cx).diff_staged());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn review_queue_counts_replaced_paths_once_and_wraps_within_repo_filter(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = Fixture::new("review-replacement");
    root.git(&["init", "-q", "first"]);
    root.git(&["init", "-q", "second"]);
    let path = root.0.join("first/file.txt");
    fs::write(&path, "base\n").unwrap();
    root.git(&["-C", "first", "add", "file.txt"]);
    root.git(&[
        "-C",
        "first",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "user.name=Test",
        "commit",
        "-qm",
        "base",
    ]);
    root.git(&["-C", "first", "rm", "--cached", "file.txt"]);
    fs::write(&path, "replacement\n").unwrap();
    fs::write(root.0.join("second/file.txt"), "other\n").unwrap();
    let (handle, this) = open(cx, root.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("源代码管理", cx);
        this.update(cx, |p, cx| {
            p.scm_filter_query = "/first".into();
            p.refill_scm_rows();
            p.enter_review(window, cx);
        });
        window.render_frame(cx);
        let p = this.read(cx);
        let r = p.combined.as_ref().unwrap();
        assert!(r.repo.worktree.ends_with("first"));
        assert_eq!((r.total, r.sections.len()), (1, 2));
        assert_eq!(p.review_nav.totals, (0, 2));
        let g = p.group_of(&r.repo.id).unwrap();
        assert_eq!(p.review_nav.total(g), 1);
        window.click(file_row(p, g, r.sections[1].index, false), cx);
        for (key, expected) in [("j", 0), ("k", 1)] {
            window.press(key, cx);
            window.render_frame(cx);
            let p = this.read(cx);
            let r = p.combined.as_ref().unwrap();
            assert_eq!(r.repo.id, p.groups[g].repo.id);
            assert_eq!(r.current_index(), Some(expected));
            assert_eq!(p.write_generation, 0);
        }
    })
    .unwrap();
}

#[gpui_kit::test]
async fn review_queue_crosses_repos_and_shares_verified_progress(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = Fixture::new("workspace-review");
    for name in ["a", "b-clean", "c"] {
        root.git(&["init", "-q", name]);
    }
    fs::write(root.0.join("a/same.txt"), "index\n").unwrap();
    root.git(&["-C", "a", "add", "same.txt"]);
    for name in ["a", "c"] {
        fs::write(root.0.join(name).join("same.txt"), "disk\n").unwrap();
    }
    let (handle, this) = open(cx, root.0.clone());
    let (a, c) = cx
        .update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("源代码管理", cx);
            window.render_frame(cx);
            let p = this.read(cx);
            let group = |name: &str| {
                p.groups
                    .iter()
                    .position(|g| g.repo.worktree.ends_with(name))
                    .unwrap()
            };
            let (a, c) = (group("a"), group("c"));
            assert_eq!(p.review_nav.totals, (0, 2));
            assert!(window.find(file_row(p, a, 0, true)).visible());
            assert!(window.find(file_row(p, c, 0, false)).visible());
            window.click(("scm-repo-fold", c), cx);
            window.render_frame(cx);
            assert!(!this.read(cx).groups[c].expanded);
            window.click(file_row(this.read(cx), a, 0, false), cx);
            window.press("2", cx);
            window.press("j", cx);
            window.render_frame(cx);
            let p = this.read(cx);
            let r = p.combined.as_ref().unwrap();
            assert_eq!(r.repo.id, p.groups[c].repo.id);
            assert!(p.groups[c].expanded && r.layout.split);
            assert_eq!(p.scm_repo.as_ref(), Some(&r.repo.id));
            assert!(window.find(("scm-composer", c)).visible());
            window.press("k", cx);
            window.press("1", cx);
            window.render_frame(cx);
            let p = this.read(cx);
            let r = p.combined.as_ref().unwrap();
            assert_eq!(r.repo.id, p.groups[a].repo.id);
            assert_eq!(r.current_index(), Some(1));
            assert!(window.find(("scm-composer", a)).visible());
            window.click("review-queue-pending", cx);
            (a, c)
        })
        .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.combined.as_ref().unwrap().body(1).is_some())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("review-advance", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.review_nav.totals == (1, 2))
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let p = this.read(cx);
        let r = p.combined.as_ref().unwrap();
        assert_eq!(r.repo.id, p.groups[c].repo.id);
        assert!(r.pending_only && r.focus.is_focused(window));
        assert_eq!(p.review_nav.reviewed(a), 1);
        assert_eq!(p.review_nav.reviewed(c), 0);
        assert!(
            !p.rows
                .iter()
                .any(|row| matches!(row, Row::File(g, ..) if *g == a))
        );
        assert!(window.find(file_row(p, c, 0, false)).visible());
        assert!(window.find(("scm-composer", c)).visible());
        assert!(p.scm_paths(a, None, DiffSide::Staged).is_none());
        assert!(p.scm_paths(a, None, DiffSide::Worktree).is_none());
        assert!(p.scm_discard(a, None).is_none());
        assert!(p.scm_commit_unavailable(a).unwrap().contains("切回全部"));
        assert!(p.scm_paths(c, None, DiffSide::Worktree).is_some());
        assert!(p.scm_commit_unavailable(c).is_none());
        window.press("space", cx);
        assert!(this.read(cx).review_focused_layout());
        window.press("escape", cx);
        this.update(cx, |p, cx| p.set_review_mode(false, window, cx));
        window.render_frame(cx);
        let p = this.read(cx);
        assert_eq!(p.active, Pane::Diff);
        assert!(p.review_nav.pending_only);
        assert!(
            window
                .find("review-queue-progress")
                .label()
                .unwrap()
                .contains("1 / 2")
        );
        window.click("review-queue-all", cx);
        window.render_frame(cx);
        let p = this.read(cx);
        assert!(p.scm_paths(a, None, DiffSide::Staged).is_some());
        assert!(p.scm_discard(a, None).is_some());
        assert!(p.scm_commit_unavailable(a).is_none());
        assert!(window.find(file_row(p, a, 0, false)).visible());
        window.click(file_row(p, a, 0, true), cx);
        assert!(this.read(cx).diff_staged());
        assert_eq!(this.read(cx).write_generation, 0);
    })
    .unwrap();
}

#[gpui_kit::test]
async fn review_queue_failed_status_has_details_not_zero_progress(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = Fixture::new("review-queue-error");
    for name in ["a", "b"] {
        root.git(&["init", "-q", name]);
        fs::write(root.0.join(name).join("a.txt"), "change\n").unwrap();
    }
    let (handle, this) = open(cx, root.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("源代码管理", cx);
        let message = "无法读取索引";
        let b = this.update(cx, |p, cx| {
            let b = p
                .groups
                .iter()
                .position(|g| g.repo.worktree.ends_with("b"))
                .unwrap();
            p.groups[b].status = Some(Err(message.to_string()));
            p.issues.push(message.to_string());
            p.fill_rows();
            cx.notify();
            b
        });
        window.render_frame(cx);
        let tab = ("review-repo", b);
        assert!(window.find(tab).label().unwrap().ends_with(message));
        window.click(tab, cx);
        window.render_frame(cx);
        assert_eq!(this.read(cx).review_nav.totals, (0, 1));
        assert!(this.read(cx).combined.as_ref().unwrap().error.as_deref() == Some(message));
        assert!(window.try_find(("scm-repo-count", b)).is_none());
        assert!(window.find("review-queue-progress").visible());
        window.click("scm-status-errors", cx);
        window.render_frame(cx);
        assert!(window.find("scm-notice-detail").visible());
        window.click("scm-notice-copy", cx);
    })
    .unwrap();
    let copied = cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copied.contains("无法读取索引"));
}

#[gpui_kit::test]
async fn review_queue_switches_visible_repos_and_follows_distant_files(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = Fixture::new("review-queue-repos");
    let long = "b-very-long-repository-name-that-does-not-fit-in-a-tab";
    for name in ["a", long] {
        root.git(&["init", "-q", name]);
        fs::write(root.0.join(name).join("same.txt"), name).unwrap();
    }
    for n in 0..90 {
        fs::write(root.0.join(long).join(format!("z{n:02}.txt")), "other\n").unwrap();
    }
    let (handle, this) = open(cx, root.0.clone());
    cx.simulate_window_resize(handle.into(), size(px(760.), px(560.)));
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(window.viewport_size(), size(px(760.), px(560.)));
        window.render_frame(cx);
        window.click("源代码管理", cx);
        window.render_frame(cx);
        let p = this.read(cx);
        let b = p
            .groups
            .iter()
            .position(|g| g.repo.worktree.ends_with(long))
            .unwrap();
        let tab = ("review-repo", b);
        assert!(window.find(tab).bounds().size.width <= theme::FILE_TAB_MAX_WIDTH);
        window.click(tab, cx);
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        assert!(r.repo.worktree.ends_with(long));
        assert_eq!(r.total, 91);
        assert!(
            window
                .try_find(file_row(this.read(cx), b, 90, false))
                .is_none()
        );
        window.click("review-fold-all", cx);
        window.render_frame(cx);
        window.scroll(
            ("review-open", 1usize),
            ScrollDelta::Pixels(point(px(0.), px(-1800.))),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.combined
                .as_ref()
                .unwrap()
                .current_index()
                .is_some_and(|i| i > 40)
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let r = this.read(cx).combined.as_ref().unwrap();
        let i = r.current_index().unwrap();
        let p = this.read(cx);
        let row = window.find(file_row(
            p,
            p.group_of(&r.repo.id).unwrap(),
            r.sections[i].index,
            false,
        ));
        assert_eq!(row.selected(), Some(true));
        assert!(row.visible());
        assert!(row.bounds().bottom() <= p.scm_list.viewport_bounds().bottom());
    })
    .unwrap();
}
