//! Releasing the workspace symbol index of a window that stays inactive, in a headless window
//! on a temporary folder. Deactivation is simulated through the platform's active-window change,
//! which is what the window activation hook observes in the real app.

use super::navigation::SYMBOL_INDEX_IDLE_RELEASE;
use super::test_support::{open, settle};
use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, base::Root, test::TestWindowExt};
use std::time::Duration;

/// A small Python workspace: `pkg/b.py` calls a definition in `pkg/a.py`.
fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("zj-symidx-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("pkg")).unwrap();
    std::fs::write(root.join("pkg/a.py"), "def helper(x):\n    return x\n").unwrap();
    std::fs::write(
        root.join("pkg/b.py"),
        "from pkg.a import helper\n\n\ndef main():\n    return helper(1)\n",
    )
    .unwrap();
    std::fs::canonicalize(root).unwrap()
}

fn activate(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn deactivate(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    gpui_kit::VisualTestContext::from_window(window.into(), cx).deactivate_window();
    cx.run_until_parked();
}

fn has_index(cx: &mut TestAppContext, this: &Entity<Workbench>) -> bool {
    this.read_with(cx, |p, _| p.nav.symbols.is_some())
}

/// Asks for the index the way a jump does, without opening an editor.
fn request_index(cx: &mut TestAppContext, this: &Entity<Workbench>) {
    this.update(cx, |p, cx| {
        let _ = p.symbol_index(cx);
    });
}

#[gpui_kit::test]
async fn navigation_line_columns_are_characters_but_symbol_columns_are_bytes(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = temp_root("columns");
    let path = root.join("columns.txt");
    let text = "首行\n中文🦀abc\n末行";
    std::fs::write(&path, text).unwrap();
    let (window, this) = open(cx, root.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(path.clone(), Some(root.clone()), window, cx)
        });
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 1)
    });
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            let editor = p.documents[0].editor.clone();
            p.go_to_line(1, 3, window, cx);
            assert_eq!(editor.read(cx).cursor(), text.find('a').unwrap());
            p.go_to_line(1, u32::MAX, window, cx);
            assert_eq!(editor.read(cx).cursor(), text.rfind('\n').unwrap());
            p.go_to_line(u32::MAX, 1, window, cx);
            assert_eq!(editor.read(cx).cursor(), text.len());
            p.go(
                path,
                navigation::Placement::Point {
                    line: 1,
                    column: "中文".len() as u32,
                    len: 0,
                    viewport_y: None,
                    center: false,
                },
                window,
                cx,
            );
            assert_eq!(editor.read(cx).cursor(), text.find('🦀').unwrap());
        });
    })
    .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn a_long_inactive_window_releases_its_symbol_index(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = temp_root("release");
    let (window, this) = open(cx, root.clone());
    activate(cx, window);
    request_index(cx, &this);
    settle(cx, Some(window), |cx| has_index(cx, &this));

    deactivate(cx, window);
    // Inside the grace period the index is still there.
    cx.executor()
        .advance_clock(SYMBOL_INDEX_IDLE_RELEASE - Duration::from_secs(1));
    cx.run_until_parked();
    assert!(
        has_index(cx, &this),
        "the index was released before the window had been inactive long enough"
    );

    // Still inactive at the deadline: freed, with the next request starting over.
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(
        !has_index(cx, &this),
        "the long-inactive window kept its symbol index"
    );
    this.read_with(cx, |p, _| {
        assert!(!p.nav.symbols_requested);
        assert!(p.nav.symbols_task.is_none());
        assert!(p.nav.symbols_release_task.is_none());
    });

    let _ = std::fs::remove_dir_all(root);
}

#[gpui_kit::test]
async fn reactivation_before_the_deadline_keeps_the_symbol_index(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = temp_root("reactivate");
    let (window, this) = open(cx, root.clone());
    activate(cx, window);
    request_index(cx, &this);
    settle(cx, Some(window), |cx| has_index(cx, &this));

    deactivate(cx, window);
    cx.executor()
        .advance_clock(SYMBOL_INDEX_IDLE_RELEASE - Duration::from_secs(60));
    cx.run_until_parked();
    // Back in front: the pending release is cancelled.
    activate(cx, window);
    cx.executor()
        .advance_clock(SYMBOL_INDEX_IDLE_RELEASE + Duration::from_secs(60));
    cx.run_until_parked();
    assert!(
        has_index(cx, &this),
        "reactivating the window dropped the symbol index anyway"
    );

    let _ = std::fs::remove_dir_all(root);
}

#[gpui_kit::test]
async fn a_jump_after_release_rebuilds_the_symbol_index(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = temp_root("rebuild");
    let b = root.join("pkg/b.py");
    let target = root.join("pkg/a.py");
    let (window, this) = open(cx, root.clone());
    activate(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(b.clone(), Some(root.clone()), window, cx)
        });
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 1)
    });
    request_index(cx, &this);
    settle(cx, Some(window), |cx| has_index(cx, &this));

    deactivate(cx, window);
    cx.executor()
        .advance_clock(SYMBOL_INDEX_IDLE_RELEASE + Duration::from_secs(1));
    cx.run_until_parked();
    assert!(!has_index(cx, &this), "the index survived the deadline");

    // Next use in the same window: F12 on `helper(1)` in b.py must rebuild the index and find
    // the definition in a.py, exactly as the first jump did.
    activate(cx, window);
    assert!(!has_index(cx, &this), "activation alone rebuilt the index");
    let editor = this.read_with(cx, |p, _| p.documents[0].editor.clone());
    cx.update_window(window.into(), |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_cursor_position(
                gpui_kit::component::input::Position::new(4, 12),
                window,
                cx,
            );
        });
        window.render_frame(cx);
        window.dispatch_action(Box::new(gpui_kit::component::input::GoToDefinition), cx);
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| match p.active {
            Pane::Document(id) => p
                .document(id)
                .is_some_and(|document| document.path == target),
            _ => false,
        })
    });
    assert!(
        has_index(cx, &this),
        "the rebuilt index was not stored for later jumps"
    );

    let _ = std::fs::remove_dir_all(root);
}
