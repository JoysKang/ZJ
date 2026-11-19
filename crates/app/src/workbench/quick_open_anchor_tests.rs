use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;

fn button() -> Bounds<Pixels> {
    Bounds::new(point(px(400.), px(100.)), size(px(120.), px(24.)))
}

fn viewport(width: f32, height: f32) -> Size<Pixels> {
    size(px(width), px(height))
}

#[test]
fn picker_anchor_uses_element_bounds_for_keyboard_and_a_point_for_pointers() {
    let keyboard = ClickEvent::Keyboard(KeyboardClickEvent {
        bounds: button(),
        ..Default::default()
    });
    assert_eq!(picker_anchor(&keyboard), button());

    let mouse = ClickEvent::Mouse(MouseClickEvent {
        up: MouseUpEvent {
            position: point(px(30.), px(40.)),
            ..Default::default()
        },
        ..Default::default()
    });
    let touch = ClickEvent::Touch(TouchClickEvent {
        position: point(px(30.), px(40.)),
        ..Default::default()
    });
    let expected = Bounds::new(
        point(px(30.), px(40.)),
        size(
            theme::QUICK_OPEN_ANCHOR_POINT,
            theme::QUICK_OPEN_ANCHOR_POINT,
        ),
    );
    assert_eq!(picker_anchor(&mouse), expected);
    assert_eq!(picker_anchor(&touch), expected);
}

#[test]
fn anchored_panel_drops_below_and_right_aligns_with_the_button() {
    let right = Bounds::new(point(px(900.), px(100.)), size(px(120.), px(24.)));
    let layout = anchored_layout(right, viewport(1200., 800.), 30);
    assert_eq!(layout.width, theme::QUICK_OPEN_WIDTH);
    assert_eq!(layout.left, right.right() - theme::QUICK_OPEN_WIDTH);
    assert_eq!(layout.top, right.bottom() + theme::ROW_INSET);
    assert_eq!(layout.visible, theme::QUICK_OPEN_ROWS);
    assert_eq!(anchored_layout(right, viewport(1200., 800.), 3).visible, 3);
}

#[test]
fn anchored_panel_stays_inside_the_window_sides() {
    let edge = theme::QUICK_OPEN_EDGE;
    // The button is near the left edge: the right-aligned panel would start before it.
    let near_left = Bounds::new(point(px(20.), px(100.)), size(px(40.), px(24.)));
    let layout = anchored_layout(near_left, viewport(1200., 800.), 5);
    assert_eq!(layout.left, edge);
    // The button is at the far right edge: the panel ends `edge` before the window.
    let near_right = Bounds::new(point(px(1190.), px(100.)), size(px(40.), px(24.)));
    let layout = anchored_layout(near_right, viewport(1200., 800.), 5);
    assert_eq!(layout.left + layout.width, px(1200.) - edge);
    // A window narrower than the panel: both sides keep `edge`.
    let layout = anchored_layout(button(), viewport(320., 800.), 5);
    assert_eq!(layout.left, edge);
    assert_eq!(layout.width, px(320.) - edge * 2.);
}

#[test]
fn anchored_panel_shrinks_then_flips_above_when_below_is_short() {
    let edge = theme::QUICK_OPEN_EDGE;
    let chrome = theme::QUICK_OPEN_INPUT_HEIGHT + theme::ROW_HEIGHT + theme::ROW_INSET * 2.;
    // Room for exactly three rows below the button.
    let height = button().bottom() + theme::ROW_INSET + chrome + theme::QUICK_OPEN_ROW_HEIGHT * 3.;
    let layout = anchored_layout(button(), size(px(1200.), height), 30);
    assert_eq!(layout.top, button().bottom() + theme::ROW_INSET);
    assert_eq!(layout.visible, 3);

    // A button at the bottom of the window: the panel ends above it and stays on screen.
    let low = Bounds::new(point(px(400.), px(700.)), size(px(120.), px(24.)));
    let layout = anchored_layout(low, viewport(1200., 740.), 30);
    let panel_height = theme::QUICK_OPEN_INPUT_HEIGHT
        + theme::QUICK_OPEN_ROW_HEIGHT * layout.visible as f32
        + theme::ROW_HEIGHT;
    assert!(layout.top >= edge);
    assert!(layout.top + panel_height <= low.top());
    assert_eq!(layout.top + panel_height, low.top() - theme::ROW_INSET);

    // Too little room above as well: the top never leaves the window.
    let layout = anchored_layout(
        Bounds::new(point(px(400.), px(20.)), size(px(120.), px(24.))),
        viewport(1200., 120.),
        30,
    );
    assert_eq!(layout.top, edge);
    assert_eq!(layout.visible, 1);
}

#[test]
fn anchored_flip_reserves_the_note_height_for_an_empty_list() {
    let low = Bounds::new(point(px(400.), px(700.)), size(px(120.), px(24.)));
    let layout = anchored_layout(low, viewport(1200., 740.), 0);
    assert_eq!(layout.visible, 0);
    let panel_height =
        theme::QUICK_OPEN_INPUT_HEIGHT + theme::QUICK_OPEN_EMPTY_HEIGHT + theme::ROW_HEIGHT;
    assert_eq!(layout.top + panel_height, low.top() - theme::ROW_INSET);
}
