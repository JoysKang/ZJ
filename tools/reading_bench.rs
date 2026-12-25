//! Opt-in GPUI test-platform workload, driven by tools/measure_reading.py.
//! A forced draw ends at `Window::draw().clear()`, not a Metal commit or presentation.

use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{InputEvent as _, TestAppContext, base::Root, test::TestWindowExt};
use serde_json::json;

const IDLE: Duration = Duration::from_secs(10);

fn switch_files(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    this: &Entity<Workbench>,
) -> serde_json::Value {
    cx.update(|cx| cx.bind_keys(super::diff_files::key_bindings()));
    let mut samples = Vec::new();
    for index in 1..=50 {
        let file = format!("change_{index:02}.rs");
        let marker = format!("fn new_{index:02}()");
        let key = Keystroke::parse("cmd-alt-down").unwrap();
        let start = cx
            .update_window(window.into(), |_, w, cx| {
                let start = Instant::now();
                w.dispatch_keystroke(key, cx);
                start
            })
            .unwrap();
        // Drain real Git work and the test executor without test_support::settle's
        // 10 ms sleep. Never count a loading frame or the previous file as a hit.
        loop {
            cx.run_until_parked();
            let ready = this.read_with(cx, |p, _| {
                !p.diff.loading
                    && p.diff
                        .tab
                        .as_ref()
                        .is_some_and(|tab| tab.path.ends_with(&file))
                    && p.diff
                        .doc
                        .as_ref()
                        .is_some_and(|doc| doc.new.text.starts_with(&marker))
            });
            if ready {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "missing {file}");
            cx.executor().advance_clock(test_support::TICK);
            std::thread::yield_now();
        }
        let elapsed = cx
            .update_window(window.into(), |_, w, cx| {
                w.render_frame(cx);
                let elapsed = start.elapsed();
                assert!(w.try_find(("diff-inline", 0usize)).is_some());
                elapsed
            })
            .unwrap();
        samples.push(elapsed.as_micros());
    }
    json!({"key_to_draw_us": samples})
}

fn viewport(p: &Workbench, markdown: bool) -> (Point<Pixels>, Pixels) {
    if markdown {
        let list = p.active_preview().unwrap().1.reading_list();
        (
            list.viewport_bounds().center(),
            -list.scroll_px_offset_for_scrollbar().y,
        )
    } else {
        let scroll = p.diff.scroll.0.borrow();
        (
            scroll.base_handle.bounds().center(),
            -scroll.base_handle.offset().y,
        )
    }
}

fn scroll(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    this: &Entity<Workbench>,
    markdown: bool,
) -> serde_json::Value {
    let (position, initial) = this.read_with(cx, |p, _| viewport(p, markdown));
    let distance = px(64.);
    let mut frames = Vec::with_capacity(301);
    // One isolated wheel event after idle, then 300 unpaced input/draw pairs.
    for step in 1..=301 {
        let event = ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), -distance)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        };
        let (start, dispatched) = cx
            .update_window(window.into(), |_, w, cx| {
                let start = Instant::now();
                w.dispatch_event(event.to_platform_input(), cx);
                (start, Instant::now())
            })
            .unwrap();
        cx.run_until_parked();
        let drawn = cx
            .update_window(window.into(), |_, w, cx| {
                w.render_frame(cx);
                Instant::now()
            })
            .unwrap();
        let actual = this.read_with(cx, |p, _| viewport(p, markdown).1);
        assert!(
            (actual - initial - distance * step as f32).abs() <= px(1.),
            "step {step}: {actual:?}"
        );
        frames.push((start, dispatched, drawn));
    }
    // A changed scroll handle alone is not evidence that the target item was laid out.
    cx.update_window(window.into(), |_, w, cx| {
        let p = this.read(cx);
        let target = if markdown {
            let list = p.active_preview().unwrap().1.reading_list();
            ("md-block", list.logical_scroll_top().item_ix)
        } else {
            ("diff-inline", p.diff.source_row(p.diff.visible_top_row()))
        };
        assert!(
            w.try_find(target).is_some(),
            "missing final item {target:?}"
        );
    })
    .unwrap();
    let (first_input, _, first_draw) = frames[0];
    let (_, last_dispatch, last_draw) = frames[300];
    let intervals: Vec<_> = frames[1..]
        .windows(2)
        .map(|w| (w[1].2 - w[0].2).as_micros())
        .collect();
    json!({
        "first_wheel_to_draw_us": (first_draw - first_input).as_micros(),
        "draw_intervals_us": intervals,
        "last_dispatch_return_to_draw_us": (last_draw - last_dispatch).as_micros(),
    })
}

#[gpui_kit::test]
#[ignore = "run with python3 tools/measure_reading.py"]
async fn continuous_reading(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = PathBuf::from(std::env::var_os("ZJ_READING_ROOT").unwrap());
    let scenario = std::env::var("ZJ_READING_SCENARIO").unwrap();
    let markdown = scenario == "markdown";
    let (window, this) = test_support::open(cx, root.clone());
    cx.update_window(window.into(), |_, w, cx| {
        assert_eq!(w.viewport_size(), size(px(1400.), px(900.)));
        this.update(cx, |p, cx| {
            if markdown {
                p.open_now(root.join("README.md"), w, cx);
            } else {
                p.open_diff(0, 0, DiffSide::Worktree, w, cx);
            }
        });
    })
    .unwrap();
    test_support::settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| {
            if markdown {
                p.active_preview()
                    .is_some_and(|(_, md)| md.reading_list().item_count() > 1000)
            } else {
                p.diff.doc.is_some() && p.diff_display_rows(true).is_some() && p.diff_is_inline()
            }
        })
    });
    if scenario != "switch" {
        std::thread::sleep(IDLE);
        cx.executor().advance_clock(IDLE);
        cx.run_until_parked();
    }
    eprintln!("event=reading_ready");
    let result = match scenario.as_str() {
        "switch" => switch_files(cx, window, &this),
        "diff" | "markdown" => scroll(cx, window, &this, markdown),
        _ => panic!("unknown workload"),
    };
    eprintln!("event=reading_result {result}");
    cx.executor().advance_clock(IDLE);
    cx.run_until_parked();
    // Leave the loaded window alive while the driver samples the process tree at +10 s.
    std::thread::sleep(IDLE + Duration::from_secs(1));
}
