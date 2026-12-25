//! A section owns one heading, including while it sticks to the top of the list.
use super::*;
use crate::file_icons;
use gpui_kit::{
    base::Button as BaseButton,
    component::{Icon, tooltip::Tooltip},
};

impl Combined {
    pub(super) fn header(&self, i: usize, cx: &mut Context<Workbench>) -> impl IntoElement + use<> {
        let section = &self.sections[i];
        let key = &section.key;
        let path = key.path.to_string_lossy().replace(SINGLE_LINE, "⏎");
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let kind = if key.conflict {
            "合并冲突"
        } else if key.staged {
            "已暂存"
        } else if key.untracked {
            "未跟踪"
        } else {
            "未暂存"
        };
        let fold = if section.collapsed {
            "展开差异"
        } else {
            "折叠差异"
        };
        let label = if key.conflict {
            "打开冲突文件"
        } else {
            "打开完整 Diff"
        };
        let colors = theme::colors(cx);
        let group: SharedString = format!("review-header-{i}").into();
        let generation = self.cancel.clone();
        let open = |disk: bool| {
            let token = self.cancel.clone();
            cx.listener(move |this, _, window, cx| {
                let Some(r) = this
                    .combined
                    .as_ref()
                    .filter(|r| Arc::ptr_eq(&token, &r.cancel))
                else {
                    return;
                };
                let s = &r.sections[i];
                if let Some(g) = this.group_of(&r.repo.id)
                    && let Some(Ok(status)) = &this.groups[g].status
                    && status
                        .changes
                        .get(s.index)
                        .is_some_and(|c| s.key.matches_change(c))
                {
                    if disk {
                        let root = r.repo.worktree.clone();
                        this.open_file(root.join(&s.key.path), Some(root), window, cx);
                    } else {
                        this.open_diff(g, s.index, s.key.side(), window, cx);
                    }
                }
            })
        };
        let action = |id: &'static str, icon, title: &'static str| {
            BaseButton::new((id, i))
                .size(theme::TAB_CLOSE)
                .flex_shrink_0()
                .rounded(theme::RADIUS)
                .accessibility_label(format!("{title} {path}（{kind}）"))
                .tooltip(move |window, cx| Tooltip::new(title).build(window, cx))
                .opacity(0.)
                .group_hover(group.clone(), |s| s.opacity(1.))
                .hover(|s| s.bg(colors.control_hover))
                .focus_visible(|s| {
                    s.opacity(1.)
                        .bg(colors.control_hover)
                        .text_color(colors.accent)
                })
                .child(Icon::new(icon).size(theme::SMALL_ICON_SIZE))
        };
        let tooltip = format!("{path} · {kind} · {label}");
        let mut heading = h_flex()
            .group(group.clone())
            .w_full()
            .h(theme::CODE_HEADER_HEIGHT)
            .gap_1()
            .pl_1()
            .pr(theme::FIND_RIGHT)
            .bg(if self.selected == Some(i) {
                colors.selected
            } else {
                colors.panel
            })
            .text_color(colors.foreground)
            .child(
                Button::new(("review-fold", i))
                    .xsmall()
                    .ghost()
                    .icon(if section.collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .accessibility_label(format!("{fold} {path}（{kind}）"))
                    .tooltip(fold)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = this
                            .combined
                            .as_mut()
                            .filter(|r| Arc::ptr_eq(&generation, &r.cancel))
                        {
                            r.sections[i].collapsed = !r.sections[i].collapsed;
                            if r.selected == Some(i) {
                                r.target_row = 0;
                            }
                            if r.sections[i].collapsed && r.top().item_ix == i {
                                r.list.scroll_to(ListOffset {
                                    item_ix: r.list.logical_scroll_top().item_ix,
                                    ..Default::default()
                                });
                            }
                            r.remeasure(i);
                            cx.notify();
                        }
                    })),
            )
            .child(file_icons::icon(file_icons::for_file(name)))
            .child(
                BaseButton::new(("review-open", i))
                    .flex_1()
                    .min_w(theme::DIFF_GUTTER)
                    .overflow_hidden()
                    .h(theme::ROW_HEIGHT)
                    .gap_1()
                    .cursor_pointer()
                    .accessibility_label(format!("{label} {path}（{kind}）"))
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .hover(|s| s.underline())
                    .focus_visible(|s| s.bg(colors.control_hover).underline())
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .truncate()
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(theme::TEXT_SECTION)
                            .text_color(colors.muted)
                            .child(parent.to_owned()),
                    )
                    .on_click(open(false)),
            )
            .when_some(self.stats(i), |row, (added, deleted)| {
                row.child(
                    h_flex()
                        .gap_1()
                        .text_size(theme::TEXT_SECTION)
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(colors.added)
                                .child(format!("+{added}")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(colors.deleted)
                                .child(format!("−{deleted}")),
                        ),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(theme::TEXT_SECTION)
                    .text_color(if key.conflict {
                        colors.deleted
                    } else {
                        colors.muted
                    })
                    .child(kind),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(theme::TEXT_SECTION)
                    .text_color(colors.muted)
                    .child(if section.reviewed {
                        "已审阅"
                    } else {
                        "待审"
                    }),
            )
            .when(!section.deleted && !key.conflict, |row| {
                row.child(
                    action("review-current", IconName::FileSearch, "打开原文件")
                        .on_click(open(true)),
                )
            })
            .when(!key.conflict, |row| {
                row.child(action("review-diff", IconName::Columns2, label).on_click(open(false)))
            })
            .into_any_element();

        // ListState is mutably borrowed by GPUI during layout. The list's content mask and
        // the section bounds already give us the exact viewport and push-off edge this frame.
        canvas(
            move |bounds, window, cx| {
                let height = theme::CODE_HEADER_HEIGHT;
                let y = window
                    .content_mask()
                    .bounds
                    .top()
                    .min(bounds.bottom() - height)
                    .max(bounds.top());
                heading.prepaint_as_root(
                    point(bounds.left(), y),
                    size(bounds.size.width, height).into(),
                    window,
                    cx,
                );
                heading
            },
            |_, mut heading, window, cx| heading.paint(window, cx),
        )
        .absolute()
        .inset_0()
    }
}
