//! Compact review controls, shared between the queue and the reading margin.
use super::*;
use gpui_kit::base::Button as BaseButton;

impl Workbench {
    pub(super) fn review_shell(
        &self,
        queue: bool,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let r = self.combined.as_ref().unwrap();
        let colors = theme::colors(cx);
        let caption = if r.error.is_some() {
            "仓库读取失败".into()
        } else if queue && let Some(i) = r.current_index() {
            let version = r.visible.binary_search(&i).unwrap_or_default() + 1;
            if r.layout.focus {
                "专注阅读".into()
            } else {
                format!("变更 {version} / {}", r.visible.len())
            }
        } else {
            format!(
                "已阅 {} / {}",
                self.review_nav.totals.0, self.review_nav.totals.1
            )
        };
        let mut tools = h_flex()
            .id("review-tools")
            .test_support()
            .w_full()
            .flex_shrink_0()
            .min_w_0()
            .min_h(theme::TAB_HEIGHT)
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(colors.border)
            .when(self.using_review_queue(), |bar| {
                let title = if queue {
                    "收起变更树 (Q)"
                } else {
                    "显示变更树 (Q)"
                };
                bar.child(
                    Button::new("review-queue-toggle")
                        .ghost()
                        .xsmall()
                        .icon(if queue {
                            IconName::PanelLeftClose
                        } else {
                            IconName::PanelLeftOpen
                        })
                        .accessibility_label(title)
                        .tooltip(title)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.review_action("queue", window, cx)
                        })),
                )
            })
            .child(
                div()
                    .id("review-progress")
                    .test_support()
                    .truncate()
                    .min_w_0()
                    .text_size(theme::TEXT_SECTION)
                    .text_color(colors.muted)
                    .child(caption),
            )
            .child(div().flex_1().min_w_0());
        for (id, action, label, selected) in [
            (
                "review-inline",
                "inline",
                "内联",
                !r.layout.focus && !r.layout.split,
            ),
            (
                "review-split",
                "split",
                "并排",
                !r.layout.focus && r.layout.split,
            ),
            (
                "review-focus",
                "focus",
                if r.layout.focus {
                    "退出专注"
                } else {
                    "专注"
                },
                r.layout.focus,
            ),
        ] {
            tools = tools.child(
                Button::new(id)
                    .ghost()
                    .xsmall()
                    .selected(selected)
                    .when(wide, |button| {
                        button.icon(match action {
                            "inline" => IconName::Rows2,
                            "split" => IconName::Columns2,
                            _ => IconName::BookOpen,
                        })
                    })
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.review_action(action, window, cx)
                    })),
            );
        }
        if r.layout.focus {
            tools = tools.child(
                Button::new("review-clean")
                    .xsmall()
                    .ghost()
                    .selected(r.layout.clean)
                    .label("只看改后")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.review_action("clean", window, cx)),
                    ),
            );
        }
        for fold in [true, false] {
            let (id, label, icon) = if fold {
                ("review-fold-all", "全部折叠", IconName::ChevronsDownUp)
            } else {
                ("review-expand-all", "全部展开", IconName::ChevronsUpDown)
            };
            tools = tools.child(
                Button::new(id)
                    .ghost()
                    .xsmall()
                    .icon(icon)
                    .tooltip(label)
                    .accessibility_label(label)
                    .disabled(r.visible.is_empty())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if fold {
                            this.pause_combined();
                        }
                        if let Some(r) = this.combined.as_mut() {
                            let top = r.top();
                            r.fold_new = fold;
                            r.target_row = 0;
                            for s in &mut r.sections {
                                s.collapsed = fold;
                            }
                            r.relist(top);
                            this.focus_review(window, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        let mut pane = v_flex()
            .id("review-studio")
            .size_full()
            .min_h_0()
            .min_w_0()
            .track_focus(&r.focus)
            .key_context("ReviewStudio")
            .on_key_down(cx.listener(Self::review_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus_review(window, cx)),
            );
        if !r.layout.focus {
            pane = pane.child(self.review_repos(cx));
        }
        pane = pane.child(tools);
        if r.layout.modes().0 {
            pane = pane.child(
                h_flex()
                    .w_full()
                    .h(theme::SECTION_HEIGHT)
                    .flex_shrink_0()
                    .bg(colors.panel)
                    .text_size(theme::TEXT_SECTION)
                    .text_color(colors.muted)
                    .children(["修改前", "修改后"].map(|label| div().flex_1().px_3().child(label))),
            );
        }
        if !queue && ((r.visible.is_empty() && r.pending_only) || (!wide && !r.layout.focus)) {
            pane = pane.child(self.review_filter(cx));
        }
        pane
    }

    fn review_filter(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let r = self.combined.as_ref().unwrap();
        Button::new("review-filter")
            .ghost()
            .xsmall()
            .selected(r.pending_only)
            .label(if r.pending_only {
                "显示全部"
            } else {
                "只看待审"
            })
            .on_click(cx.listener(|this, _, window, cx| this.review_action("filter", window, cx)))
    }

    pub(super) fn review_content(
        &self,
        body: AnyElement,
        queue: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = self.combined.as_ref().unwrap();
        if !r.layout.focus {
            return body;
        }
        let colors = theme::colors(cx);
        let notes = r
            .current_index()
            .filter(|&i| !queue && r.body(i).is_some_and(|body| !body.hunks.is_empty()))
            .map(|i| {
                v_flex()
                    .id("review-margin")
                    .test_support()
                    .w(theme::SIDEBAR_MIN)
                    .min_h_0()
                    .flex_shrink_0()
                    .pt_2()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .text_color(colors.muted)
                            .text_size(theme::TEXT_SECTION)
                            .child("文件内变更"),
                    )
                    .child(self.review_outline(i, cx))
                    .into_any_element()
            });
        container_query(move |size, _, _| {
            h_flex()
                .size_full()
                .items_stretch()
                .justify_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_w(theme::MD_MAX_WIDTH)
                        .h_full()
                        .flex()
                        .child(body),
                )
                .when(
                    size.width >= theme::EDITOR_MIN + theme::SIDEBAR_MIN,
                    |row| row.children(notes),
                )
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .into_any_element()
    }

    fn review_outline(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = &self.combined else {
            return div().into_any_element();
        };
        let Some(body) = r.body(i).filter(|_| !r.sections[i].collapsed) else {
            return div().into_any_element();
        };
        let colors = theme::colors(cx);
        let current = r.current_hunk();
        let count = body.hunks.len();
        let first = current
            .saturating_sub(2)
            .min(count.saturating_sub(MAX_OUTLINE_ROWS));
        v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .children(
                body.hunks
                    .iter()
                    .enumerate()
                    .skip(first)
                    .take(MAX_OUTLINE_ROWS)
                    .map(|(j, h)| {
                        let range = if h.start == h.end {
                            format!("L{}", h.start)
                        } else {
                            format!("L{}–{}", h.start, h.end)
                        };
                        let token = r.cancel.clone();
                        let label = if h.label.is_empty() {
                            format!("变更块 {}", j + 1)
                        } else {
                            h.label.clone()
                        };
                        let selected = j == current;
                        BaseButton::new(("review-hunk", j))
                            .h(theme::ROW_HEIGHT)
                            .w_full()
                            .min_w_0()
                            .justify_start()
                            .px_2()
                            .gap_2()
                            .accessibility_label(format!(
                                "{range} {label}，新增 {}，删除 {}",
                                h.added, h.deleted
                            ))
                            .text_size(theme::TEXT_SECTION)
                            .cursor_pointer()
                            .border_l_2()
                            .border_color(if selected {
                                colors.accent
                            } else {
                                colors.border
                            })
                            .hover(|b| b.bg(colors.hover))
                            .focus_visible(|s| s.bg(colors.selected))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(if selected {
                                        colors.accent
                                    } else {
                                        colors.muted
                                    })
                                    .child(range),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_color(if selected {
                                        colors.foreground
                                    } else {
                                        colors.muted
                                    })
                                    .child(label),
                            )
                            .children(
                                [(h.added, colors.added), (h.deleted, colors.deleted)]
                                    .into_iter()
                                    .filter(|(n, _)| *n > 0)
                                    .map(|(n, color)| {
                                        div()
                                            .flex_shrink_0()
                                            .h(theme::ROW_INSET)
                                            .w(theme::ROW_INSET * n.min(6) as f32)
                                            .bg(color)
                                            .rounded_full()
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_review(token.clone(), i, Some(j), window, cx)
                            }))
                    }),
            )
            .into_any_element()
    }

    pub(super) fn review_pager(
        &self,
        queue: bool,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = self.combined.as_ref().unwrap();
        let colors = theme::colors(cx);
        let Some(i) = r.current_index() else {
            return div().into_any_element();
        };
        let s = &r.sections[i];
        let n = r.body(i).map_or(0, |b| b.hunks.len());
        let arrow = |id: &'static str, action: &'static str, title: &'static str, icon| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(title)
                .accessibility_label(title)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.review_action(action, window, cx)),
                )
        };
        let token = r.cancel.clone();
        let was_read = s.reviewed;
        let mark = Button::new("review-advance")
            .small()
            .label(if was_read {
                "撤销已阅"
            } else {
                "已阅并继续"
            })
            .when(!was_read, |button| button.primary())
            .when(was_read, |button| button.ghost())
            .disabled(r.mark.is_some())
            .tooltip(if was_read {
                "撤销当前磁盘文件的已阅标记"
            } else {
                "校验当前工作树版本，标为已阅并定位下一个待审文件 (⇧R)"
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.combined.as_ref().is_some_and(|r| {
                    Arc::ptr_eq(&r.cancel, &token)
                        && r.current_index() == Some(i)
                        && r.sections[i].reviewed == was_read
                }) {
                    this.toggle_reviewed(i, !was_read, window, cx);
                    this.focus_review(window, cx);
                }
            }));
        let controls = h_flex()
            .id("review-pager")
            .test_support()
            .gap_1()
            .px_2()
            .py_1()
            .when(r.layout.focus, |row| {
                row.rounded(theme::WORKBENCH_RADIUS)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.panel)
            })
            .when(!r.layout.focus, |row| row.w_full())
            .child(arrow(
                "review-up",
                "up",
                "上一处变更 (↑)",
                IconName::ArrowUp,
            ))
            .child(
                div()
                    .text_size(theme::TEXT_SECTION)
                    .text_color(colors.muted)
                    .child(format!(
                        "{}/{}",
                        if n > 0 { r.current_hunk() + 1 } else { 0 },
                        n
                    )),
            )
            .child(arrow(
                "review-down",
                "down",
                "下一处变更 (↓)",
                IconName::ArrowDown,
            ))
            .child(
                arrow("review-find", "find", "查找变更 (F)", IconName::Search)
                    .when(wide, |b| b.label("查找变更")),
            )
            .child(div().flex_1().min_w_0())
            .child(arrow(
                "review-prev-file",
                "prev",
                "上一个文件版本 (K)",
                IconName::ChevronLeft,
            ))
            .child(arrow(
                "review-next-file",
                "next",
                "下一个文件版本 (J)",
                IconName::ChevronRight,
            ))
            .child(
                arrow(
                    "review-next",
                    "pending",
                    "下一个待审文件",
                    IconName::ArrowRight,
                )
                .disabled(self.review_nav.totals.0 == self.review_nav.totals.1),
            )
            .child(mark);
        h_flex()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .justify_center()
            .border_t_1()
            .border_color(colors.border)
            .when(r.layout.focus, |row| row.py_2())
            .when(!queue && (wide || r.layout.focus), |row| {
                row.child(self.review_filter(cx))
            })
            .child(controls)
            .into_any_element()
    }
}
