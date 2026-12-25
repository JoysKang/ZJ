//! Opt-in synthetic wheel workload inside a real GPUI window. No global input.
//! Called by measure_native_reading.py for its isolated 10k-line fixture only.
use super::*;

pub(super) fn start(view: &Workbench, window: &Window, cx: &mut Context<Workbench>) {
    let Some(root) = &view.root else { return };
    if std::env::var_os("ZJ_READING_WHEEL").as_deref() != Some(root.as_os_str())
        || root.file_name().is_none_or(|n| n != "repo")
        || root
            .parent()
            .and_then(|p| p.file_name())
            .is_none_or(|n| !n.to_string_lossy().starts_with("zj-native-"))
        || view
            .diff
            .tab
            .as_ref()
            .is_none_or(|tab| tab.path != root.join("long.rs"))
    {
        return;
    }
    let generation = view.diff.generation;
    cx.spawn_in(window, async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_secs(10))
            .await;
        let mut previous = None;
        let distance = px(64.);
        eprintln!("event=review_wheel_start");
        for count in 0..=300 {
            let offset = cx.update(|window, cx| {
                let workbench = this.upgrade()?;
                let view = workbench.read(cx);
                if view.active != Pane::Diff || view.diff.generation != generation {
                    return None;
                }
                let (position, offset) = {
                    let list = view.diff.scroll.0.borrow();
                    (
                        list.base_handle.bounds().center(),
                        -list.base_handle.offset().y,
                    )
                };
                if previous.is_some_and(|y: Pixels| (offset - y - distance).abs() > px(1.)) {
                    return None;
                }
                if count < 300 {
                    window.dispatch_event(
                        PlatformInput::ScrollWheel(ScrollWheelEvent {
                            position,
                            delta: ScrollDelta::Pixels(point(Pixels::ZERO, -distance)),
                            modifiers: Modifiers::default(),
                            touch_phase: TouchPhase::Moved,
                        }),
                        cx,
                    );
                }
                Some(offset)
            });
            let Ok(Some(offset)) = offset else {
                eprintln!("event=review_wheel_stopped count={count}");
                return;
            };
            if count == 300 {
                eprintln!(
                    "event=review_wheel_done count={count} offset={}",
                    f32::from(offset)
                );
                return;
            }
            previous = Some(offset);
            cx.background_executor()
                .timer(Duration::from_micros(16_667))
                .await;
        }
    })
    .detach();
}
