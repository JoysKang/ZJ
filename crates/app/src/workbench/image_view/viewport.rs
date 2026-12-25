//! Independent image tabs share one scroll handle between native scrolling, zoom and pan.
use super::*;

pub(super) const ZOOM_STEP: f32 = 1.25;

pub(super) enum Zoom {
    Fit,
    Original,
    By(f32),
}

// ScrollHandle stores a non-positive offset. On an axis that fits, centering comes
// from layout instead, so include the margin when locating the source pixel.
fn anchored_offset(
    viewport: Pixels,
    old: Pixels,
    new: Pixels,
    offset: Pixels,
    anchor: Pixels,
) -> Pixels {
    let origin = (viewport - old).max(Pixels::ZERO) / 2. + offset;
    let fraction = ((anchor - origin) / old).clamp(0., 1.);
    (anchor - new * fraction).clamp((viewport - new).min(Pixels::ZERO), Pixels::ZERO)
}

impl Workbench {
    pub(super) fn image_zoom(
        &mut self,
        id: DocumentId,
        zoom: Zoom,
        pointer: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some(image) = self.images.iter_mut().find(|image| image.id == id) else {
            return;
        };
        let bounds = image.scroll.bounds();
        let native = image.native_size();
        let fit = (bounds.size.width / native.width)
            .min(bounds.size.height / native.height)
            .min(1.);
        let current = image.zoom.unwrap_or(fit);
        if current <= 0. {
            return;
        }
        let next = match zoom {
            Zoom::Fit => None,
            Zoom::Original => Some(1.),
            Zoom::By(factor) => {
                if factor == 1. || !factor.is_finite() {
                    return;
                }
                let minimum = (1. / image.decoded.width.max(image.decoded.height) as f32).min(0.1);
                Some((current * factor).clamp(minimum, 8.))
            }
        };
        if next == image.zoom {
            return;
        }
        let offset = next.map_or_else(Point::default, |scale| {
            let anchor = pointer.unwrap_or_else(|| bounds.center()) - bounds.origin;
            let scroll = image.scroll.offset();
            let old = native.map(|side| side * current);
            let new = native.map(|side| side * scale);
            point(
                anchored_offset(bounds.size.width, old.width, new.width, scroll.x, anchor.x),
                anchored_offset(
                    bounds.size.height,
                    old.height,
                    new.height,
                    scroll.y,
                    anchor.y,
                ),
            )
        });
        image.zoom = next;
        image.drag = None;
        image.scroll.set_offset(offset);
        cx.notify();
    }

    fn end_image_drag(&mut self, id: DocumentId) {
        if let Some(image) = self.images.iter_mut().find(|image| image.id == id) {
            image.drag = None;
        }
    }
}

impl ImageTab {
    fn native_size(&self) -> Size<Pixels> {
        size(
            px(self.decoded.width as f32),
            px(self.decoded.height as f32),
        )
    }

    pub(super) fn canvas(&self, cx: &mut Context<Workbench>) -> impl IntoElement + use<> {
        let id = self.id;
        let scaled = self
            .native_size()
            .map(|side| side * self.zoom.unwrap_or(1.));
        let viewport = self.scroll.bounds().size;
        let can_pan = self.zoom.is_some()
            && (scaled.width > viewport.width || scaled.height > viewport.height);
        let pixels = img(self.decoded.image.clone())
            .id("image-pixels")
            .object_fit(ObjectFit::Contain)
            .size_full()
            .max_w(scaled.width)
            .max_h(scaled.height)
            .test_support();
        // The child receives wheel events before the scroll container's built-in
        // handler. Only consume modified events, including at the zoom limit.
        let surface = div()
            .id("image-surface")
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .when(self.zoom.is_some(), |surface| {
                surface.min_w(scaled.width).min_h(scaled.height)
            })
            .when(can_pan, |surface| {
                surface
                    .cursor(CursorStyle::OpenHand)
                    .active(|s| s.cursor(CursorStyle::ClosedHand))
            })
            .on_scroll_wheel(
                cx.listener(move |this, event: &ScrollWheelEvent, window, cx| {
                    if !event.modifiers.platform {
                        return;
                    }
                    cx.stop_propagation();
                    let steps = match event.delta {
                        ScrollDelta::Lines(delta) => delta.y,
                        ScrollDelta::Pixels(delta) => delta.y / window.line_height() / 4.,
                    };
                    let factor = ZOOM_STEP.powf(steps.clamp(-1., 1.));
                    this.image_zoom(id, Zoom::By(factor), Some(event.position), cx);
                }),
            )
            .on_pinch(cx.listener(move |this, event: &PinchEvent, _, cx| {
                cx.stop_propagation();
                this.image_zoom(id, Zoom::By(1. + event.delta), Some(event.position), cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.image_zoom(id, Zoom::Fit, None, cx);
                    } else if let Some(image) = this.images.iter_mut().find(|image| image.id == id)
                    {
                        image.drag = (image.scroll.max_offset() != Point::default())
                            .then_some(event.position);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let Some(image) = this.images.iter_mut().find(|image| image.id == id) else {
                    return;
                };
                let Some(previous) = image.drag else {
                    return;
                };
                if !event.dragging() {
                    image.drag = None;
                    return;
                }
                image.drag = Some(event.position);
                let offset = image.scroll.offset();
                let next = (offset + (event.position - previous))
                    .clamp(&-image.scroll.max_offset(), &Point::default());
                if next != offset {
                    image.scroll.set_offset(next);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| this.end_image_drag(id)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| this.end_image_drag(id)),
            )
            .child(pixels);
        div()
            .id("image-canvas")
            .test_support()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .child(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::anchored_offset;
    use gpui_kit::px;

    #[test]
    fn zoom_accounts_for_centering_and_limits_each_edge() {
        let offset = |old, new, scroll, anchor| {
            anchored_offset(px(400.), px(old), px(new), px(scroll), px(anchor))
        };
        assert_eq!(offset(200., 800., 0., 250.), px(-350.));
        assert_eq!(offset(800., 200., -350., 250.), px(0.));
        assert_eq!(offset(800., 600., 0., 100.), px(0.));
        assert_eq!(offset(800., 600., -400., 300.), px(-200.));
        assert_eq!(offset(800., 1600., -200., 340.), px(-740.));
    }
}
