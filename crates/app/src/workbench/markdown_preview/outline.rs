//! The pin belongs to the document. Hover and list position live only while the outline is shown.

use super::*;
use gpui_kit::component::Selectable;
use std::cell::Cell;

#[derive(Default)]
struct Outline {
    hovered: bool,
    scroll: UniformListScrollHandle,
    revealed: Cell<Option<usize>>,
}

fn fits(size: Size<Pixels>) -> bool {
    size.width >= theme::SIDEBAR_MIN + theme::EDITOR_MIN && size.height >= theme::EDITOR_MIN_HEIGHT
}

impl MarkdownPreview {
    pub(super) fn with_outline(
        &self,
        id: DocumentId,
        body: Div,
        cx: &mut Context<Workbench>,
    ) -> AnyElement {
        if self.headings.len() < 2 {
            return body.into_any_element();
        }
        // Keep the same reading column while editing a block, even with the outline hidden.
        let pinned = self.outline_pinned;
        let body = container_query(move |size, _, _| {
            body.when(pinned && fits(size), |body| body.pl(theme::SIDEBAR_MIN))
        });
        // Measure the overlay after the list has laid out and clamped its scroll offset.
        let overlay = container_query(cx.processor(move |this, size, window, cx| {
            if !fits(size) {
                return div().into_any_element();
            }
            let Some(doc) = this.document(id) else {
                return div().into_any_element();
            };
            let Some(md) = doc
                .markdown
                .as_ref()
                .filter(|md| md.headings(doc.version).is_some())
            else {
                return div().into_any_element();
            };
            div()
                .relative()
                .size_full()
                .child(md.outline(id, size, window, cx))
                .into_any_element()
        }));
        div()
            .relative()
            .size_full()
            .child(body)
            .child(overlay.absolute().inset_0())
            .into_any_element()
    }

    fn current_section(&self) -> usize {
        let top = self.list.logical_scroll_top();
        // A short final section cannot reach the top. Use the measured tail because much
        // of a long file may still have unknown heights after a direct jump.
        if (top.item_ix > 0 || top.offset_in_item > Pixels::ZERO)
            && let Some(tail) = self.list.bounds_for_item(self.blocks.len())
            && (tail.bottom() - self.list.viewport_bounds().bottom()).abs() <= theme::GUIDE_WIDTH
        {
            return self.headings.len() - 1;
        }
        self.headings
            .partition_point(|heading| heading.block <= top.item_ix)
            .saturating_sub(1)
    }

    fn outline(
        &self,
        id: DocumentId,
        size: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> AnyElement {
        let state = window.use_keyed_state(("md-outline-state", id.0 as usize), cx, |_, _| {
            Outline::default()
        });
        let expanded = self.outline_pinned || state.read(cx).hovered;
        let count = self.headings.len();
        let current = self.current_section();
        let colors = theme::colors(cx);
        let available = size.height - theme::MD_BLOCK_GAP * 2.;
        let mut panel = v_flex()
            .id("md-outline")
            .absolute()
            .top(theme::MD_BLOCK_GAP)
            .left(theme::ROW_INSET)
            .aria_label("文档目录 (⇧⌘O)")
            .aria_expanded(expanded)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_hover({
                let state = state.clone();
                move |hovered, _, cx| {
                    state.update(cx, |s, cx| {
                        s.hovered = *hovered;
                        cx.notify();
                    })
                }
            });
        let state = state.read(cx);
        if !expanded {
            state.revealed.set(None);
            // Each mark covers a proportional range, keeping long files bounded.
            let marks = count
                .min(theme::QUICK_OPEN_ROWS * 2)
                .min((available / theme::MD_BLOCK_GAP) as usize);
            let active = current * marks / count;
            panel = panel
                .w(theme::MD_PAD_X - theme::ROW_INSET)
                .min_h(theme::ROW_HEIGHT)
                .justify_center()
                .children((0..marks).map(|index| {
                    let selected = index == active;
                    let (width, color) = if selected {
                        (theme::DECORATION_WIDTH, colors.accent)
                    } else {
                        (theme::TREE_STEP, colors.indent_guide)
                    };
                    h_flex()
                        .id(("md-mark", index))
                        .h(theme::MD_BLOCK_GAP)
                        .aria_selected(selected)
                        .child(
                            div()
                                .rounded_full()
                                .h(theme::TAB_ACTIVE_INDICATOR_HEIGHT)
                                .w(width)
                                .bg(color),
                        )
                        .test_support()
                }));
        } else {
            // Only follow section changes. Scrolling the outline itself must not snap back.
            if state.revealed.replace(Some(current)) != Some(current) {
                state.scroll.scroll_to_item(current, ScrollStrategy::Center);
            }
            let pinned = self.outline_pinned;
            let (icon, label) = if pinned {
                (IconName::PinOff, "取消固定目录")
            } else {
                (IconName::Pin, "固定目录")
            };
            let header = h_flex()
                .flex_shrink_0()
                .h(theme::TAB_HEIGHT)
                .px_2()
                .justify_between()
                .text_size(theme::TEXT_SECTION)
                .text_color(colors.muted)
                .child("目录")
                .child(
                    Button::new("md-outline-pin")
                        .ghost()
                        .xsmall()
                        .icon(icon)
                        .toggled(pinned)
                        .tooltip(label)
                        .accessibility_label(label)
                        .selected(pinned)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(md) = this.markdown_mut(id) {
                                md.outline_pinned = !md.outline_pinned;
                                cx.notify();
                            }
                        })),
                );
            let list = uniform_list(
                "md-outline-list",
                count,
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    let Some(md) = this.markdown(id) else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|i| md.outline_row(id, i, current, cx))
                        .collect()
                }),
            )
            .track_scroll(&state.scroll)
            .size_full();
            let height = (theme::ROW_HEIGHT * count.min(theme::QUICK_OPEN_ROWS) as f32)
                .min(available - theme::TAB_HEIGHT - theme::MD_BLOCK_GAP);
            panel = panel
                .w(theme::SIDEBAR_MIN)
                .rounded(theme::RADIUS_LARGE)
                .border_1()
                .border_color(colors.card_border)
                .overflow_hidden()
                .bg(colors.card)
                .pb_1()
                .shadow(vec![theme::overlay_shadow(colors.shadow)])
                .child(header)
                .child(
                    div().relative().w_full().h(height).child(list).child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Scrollbar::vertical(&state.scroll).id("md-outline-scrollbar")),
                    ),
                );
        }
        panel.test_support().into_any_element()
    }

    fn outline_row(
        &self,
        id: DocumentId,
        index: usize,
        current: usize,
        cx: &mut Context<Workbench>,
    ) -> Option<AnyElement> {
        let heading = self.headings.get(index)?;
        let block = heading.block;
        let title: SharedString = heading.title.clone().into();
        let version = self.parsed?;
        let colors = theme::colors(cx);
        let selected = index == current;
        Some(
            h_flex()
                .id(("md-heading", index))
                .w_full()
                .h(theme::ROW_HEIGHT)
                .role(Role::ListItem)
                .aria_label(title.clone())
                .aria_selected(selected)
                .pl(theme::TREE_BASE
                    + theme::TREE_STEP * f32::from(heading.depth.saturating_sub(1)))
                .pr(theme::DECORATION_WIDTH)
                .text_size(theme::TEXT_BODY)
                .text_color(colors.foreground)
                .when(!selected, |row| row.hover(|row| row.bg(colors.hover)))
                .when(selected, |row| {
                    row.bg(colors.selected).text_color(colors.selected_fg)
                })
                .child(div().min_w_0().text_ellipsis().child(title))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some((active, md)) = this.active_preview()
                        && active == id
                        && md.headings(version).is_some()
                        && this.document(id).is_some_and(|doc| doc.version == version)
                    {
                        md.scroll_to_heading(block);
                        md.focus.focus(window, cx);
                        cx.notify();
                    }
                }))
                .test_support()
                .into_any_element(),
        )
    }
}
