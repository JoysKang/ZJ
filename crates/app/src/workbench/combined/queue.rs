//! Workspace review controls. File rows, Git actions and drafts live in the SCM tree.
use super::*;
use gpui_kit::{base::Button as BaseButton, component::tooltip::Tooltip};

#[derive(Default)]
pub(super) struct RepoProgress {
    reviewed_indices: HashSet<usize>,
    done: usize,
    total: usize,
}

impl Navigation {
    pub(in crate::workbench) fn hidden(&self, g: usize) -> Option<&HashSet<usize>> {
        self.progress
            .get(g)
            .map(|p| &p.reviewed_indices)
            .filter(|set| self.pending_only && !set.is_empty())
    }

    pub(in crate::workbench) fn progress_for(&self, g: usize, i: usize) -> bool {
        self.progress
            .get(g)
            .is_some_and(|p| p.reviewed_indices.contains(&i))
    }

    pub(in crate::workbench) fn reviewed(&self, g: usize) -> usize {
        self.progress.get(g).map_or(0, |p| p.done)
    }

    pub(in crate::workbench) fn total(&self, g: usize) -> usize {
        self.progress.get(g).map_or(0, |p| p.total)
    }

    pub(super) fn has_changes(&self, g: usize, pending: bool) -> bool {
        self.progress
            .get(g)
            .is_some_and(|p| p.total > 0 && (!pending || p.done < p.total))
    }
}

impl Workbench {
    pub(in crate::workbench) fn refresh_review_counts(&mut self) {
        let nav = &mut self.review_nav;
        nav.progress.clear();
        nav.totals = (0, 0);
        for group in &self.groups {
            let mut progress = RepoProgress::default();
            if let Some(Ok(status)) = &group.status {
                let paths = self.reading.reviewed_paths(&group.repo.worktree);
                // Git can report a staged deletion and an untracked replacement
                // separately. A path is complete only if all its entries are.
                let mut files = HashMap::with_capacity(status.changes.len());
                for (i, c) in status.changes.iter().enumerate() {
                    let reviewed = !paths.is_empty()
                        && c.kind != ChangeKind::Conflict
                        && c.worktree != b'D'
                        && !(c.index == b'D' && c.worktree == b'.')
                        && paths.contains(c.path.as_path());
                    if reviewed {
                        progress.reviewed_indices.insert(i);
                    }
                    *files.entry(c.path.as_path()).or_insert(true) &= reviewed;
                }
                progress.total = files.len();
                progress.done = files.values().filter(|&&done| done).count();
                nav.totals.0 += progress.done;
                nav.totals.1 += progress.total;
            }
            nav.progress.push(progress);
        }
    }

    pub(in crate::workbench) fn review_progress_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let (done, total) = self.review_nav.totals;
        let pending = self.review_nav.pending_only;
        if total == 0 && !pending {
            return div().into_any_element();
        }
        h_flex()
            .id("review-queue")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .px_2()
            .gap_1()
            .h(theme::TAB_HEIGHT)
            .border_b_1()
            .border_color(colors.border)
            .children([false, true].map(|filter| {
                let (id, label) = if filter {
                    ("review-queue-pending", format!("待审 {}", total - done))
                } else {
                    ("review-queue-all", format!("全部 {total}"))
                };
                Button::new(id)
                    .xsmall()
                    .ghost()
                    .label(label)
                    .selected(pending == filter)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.review_nav.pending_only != filter {
                            this.toggle_review_filter(window, cx);
                        }
                        if this.active == Pane::Combined {
                            this.focus_review(window, cx);
                        }
                    }))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .mx_1()
                    .h(theme::ROW_INSET)
                    .rounded_full()
                    .bg(colors.border)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(colors.accent)
                            .w(relative(done as f32 / total.max(1) as f32)),
                    ),
            )
            .child(
                div()
                    .id("review-queue-progress")
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::TEXT_SECTION)
                    .aria_label(format!("工作区已阅 {done} / {total}"))
                    .text_color(colors.muted)
                    .child(format!("已阅 {done}/{total}")),
            )
            .into_any_element()
    }

    pub(in crate::workbench) fn review_tree_mark(
        &self,
        row: usize,
        section: usize,
        reviewed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = self.combined.as_ref().unwrap();
        let token = r.cancel.clone();
        let colors = theme::colors(cx);
        let title = if reviewed {
            "撤销已阅"
        } else {
            "标记已阅"
        };
        BaseButton::new(("review-queue-mark", row))
            .w(theme::TWISTY_WIDTH)
            .h(theme::ROW_HEIGHT)
            .cursor_pointer()
            .rounded(theme::RADIUS)
            .hover(|b| b.bg(colors.control_hover))
            .accessibility_label(format!(
                "{title} {}",
                r.sections[section].key.path.display()
            ))
            .tooltip(move |window, cx| Tooltip::new(title).build(window, cx))
            .when(!reviewed, |b| {
                b.child(
                    div()
                        .size(theme::SMALL_ICON_SIZE)
                        .rounded_full()
                        .border_1()
                        .border_color(colors.muted),
                )
            })
            .when(reviewed, |b| {
                b.child(
                    div()
                        .id(("scm-reviewed", row))
                        .test_support()
                        .aria_label("当前磁盘文件已审阅")
                        .child(
                            gpui_kit::component::Icon::new(IconName::CircleCheck)
                                .size(theme::SMALL_ICON_SIZE)
                                .text_color(colors.added),
                        ),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if this.active == Pane::Combined
                    && this.combined.as_ref().is_some_and(|r| {
                        Arc::ptr_eq(&token, &r.cancel) && r.sections[section].reviewed == reviewed
                    })
                {
                    this.focus_review(window, cx);
                    this.toggle_reviewed(section, false, window, cx);
                }
            }))
            .into_any_element()
    }

    pub(super) fn review_repos(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = &self.combined else {
            return div().into_any_element();
        };
        let colors = theme::colors(cx);
        let mut visible: Vec<_> = (0..self.groups.len())
            .filter(|&g| self.scm_group_visible(g))
            .collect();
        visible.sort_unstable_by_key(|&g| {
            let path = &self.groups[g].repo.worktree;
            (path.file_name().unwrap_or(path.as_os_str()), path)
        });
        let scroll = &r.repos;
        if let Some(index) = visible
            .iter()
            .position(|&g| self.groups[g].repo.id == r.repo.id)
            && scroll.bounds_for_item(index).is_none()
        {
            scroll.scroll_to_item(index);
        }
        h_flex()
            .id("review-repos")
            .test_support()
            .w_full()
            .min_w_0()
            .h(theme::TAB_HEIGHT)
            .flex_shrink_0()
            .overflow_x_scroll()
            .track_scroll(scroll)
            .bg(colors.panel)
            .border_b_1()
            .border_color(colors.border)
            .children(visible.into_iter().map(|g| {
                let group = &self.groups[g];
                let repo = &group.repo;
                let id = repo.id.clone();
                let selected = id == r.repo.id;
                let path = &repo.worktree;
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .replace(SINGLE_LINE, "⏎");
                let (branch, count) = match &group.status {
                    Some(Ok(status)) => (
                        status.branch.as_deref().unwrap_or("未知分支"),
                        Some(self.review_nav.total(g)),
                    ),
                    Some(Err(err)) => (err.as_str(), None),
                    None => ("仓库状态不可用", None),
                };
                let tooltip = match count {
                    Some(n) => format!("{} · {branch} · {n} 项变更", path.display()),
                    None => format!("{} · {branch}", path.display()),
                };
                BaseButton::new(("review-repo", g))
                    .aria_selected(selected)
                    .cursor_pointer()
                    .h_full()
                    .flex_shrink_0()
                    .max_w(theme::FILE_TAB_MAX_WIDTH)
                    .px_3()
                    .gap_2()
                    .when(selected, |tab| {
                        tab.bg(colors.editor)
                            .border_b(theme::TAB_ACTIVE_INDICATOR_HEIGHT)
                            .border_color(colors.accent)
                    })
                    .when(!selected, |tab| tab.hover(|s| s.bg(colors.hover)))
                    .focus_visible(|s| s.bg(colors.control_hover).underline())
                    .accessibility_label(format!("切换仓库 {tooltip}"))
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::TEXT_SECTION)
                            .text_color(if count.is_some() {
                                colors.muted
                            } else {
                                colors.deleted
                            })
                            .child(if count.is_some() {
                                branch.to_owned()
                            } else {
                                "状态不可用".to_owned()
                            }),
                    )
                    .when_some(count, |tab, n| {
                        tab.child(
                            div()
                                .flex_shrink_0()
                                .text_size(theme::TEXT_SECTION)
                                .child(n.to_string()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(g) = this.group_of(&id).filter(|&g| this.scm_group_visible(g)) {
                            this.open_combined(g, window, cx);
                            this.focus_review(window, cx);
                        }
                    }))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
