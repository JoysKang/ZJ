//! Review-only navigation. Never route a review shortcut to the source control list.
use super::*;
use crate::workbench::quick_open::{Pick, PickIcon, PickItem};

#[derive(Clone, Copy, Default)]
pub(super) struct Layout {
    pub split: bool,
    pub focus: bool,
    pub clean: bool,
}

impl Layout {
    pub(super) fn modes(self) -> (bool, bool) {
        (self.split && !self.focus, self.focus && self.clean)
    }
}

impl Combined {
    pub(super) fn current_index(&self) -> Option<usize> {
        self.selected.or_else(|| {
            self.visible
                .get(self.list.logical_scroll_top().item_ix)
                .copied()
        })
    }

    pub(super) fn body(&self, i: usize) -> Option<&Excerpt> {
        self.cache.get(&i).filter(|c| c.fresh).map(|c| &c.body)
    }

    fn row(&self) -> usize {
        if self.selected.is_some() {
            return self.target_row;
        }
        (self.top().offset_in_item / theme::ROW_HEIGHT).floor() as usize
    }

    pub(super) fn current_hunk(&self) -> usize {
        let (split, clean) = self.layout.modes();
        self.current_index()
            .and_then(|i| self.body(i))
            .map_or(0, |body| body.hunk_at(self.row(), split, clean))
    }

    pub(super) fn jump_hunk(&mut self, i: usize, hunk: usize) {
        let (split, clean) = self.layout.modes();
        let Some(body) = self.body(i).filter(|b| hunk < b.hunks.len()) else {
            return;
        };
        let line = body.hunk_row(hunk, split, clean);
        self.jump(i);
        self.target_row = line;
        if let Ok(row) = self.visible.binary_search(&i) {
            // The sticky header already reserves its own row in the section.
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: theme::ROW_HEIGHT * line as f32,
            });
        }
    }

    fn change_layout(&mut self, next: Layout) {
        let old = self.layout.modes();
        let new = next.modes();
        let mut top = self.restore_top.unwrap_or_else(|| self.top());
        if let Some(i) = self.selected {
            top = ListOffset {
                item_ix: i,
                offset_in_item: theme::ROW_HEIGHT * self.target_row as f32,
            };
        }
        if old != new
            && let Some(c) = self.cache.get(&top.item_ix)
        {
            let row = (top.offset_in_item / theme::ROW_HEIGHT).floor() as usize;
            let mapped = c.body.map_row(row, old, new);
            top.offset_in_item += theme::ROW_HEIGHT * (mapped as f32 - row as f32);
            if self.selected.is_some() {
                self.target_row = mapped;
            }
        }
        if self.layout.focus != next.focus || self.layout.split != next.split {
            self.queue_override = None;
        }
        self.layout = next;
        if self.restore_top.is_some() {
            self.restore_top = Some(top);
        }
        self.relist(top);
    }

    fn step_in_hunk_list(&mut self, forward: bool) -> bool {
        let Some(i) = self.current_index() else {
            return false;
        };
        let j = self.current_hunk();
        if let Some(body) = self.body(i)
            && !self.sections[i].collapsed
            && ((forward && j + 1 < body.hunks.len()) || (!forward && j > 0))
        {
            self.jump_hunk(i, if forward { j + 1 } else { j - 1 });
            return true;
        }
        false
    }
}

impl Workbench {
    /// Search to the end of this repository, then the other visible repositories
    /// in tree order, and only then wrap. Never materialize inactive patches.
    pub(super) fn step_review(
        &mut self,
        from: Option<usize>,
        forward: bool,
        pending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &self.combined else { return };
        let only_pending = pending || r.pending_only;
        let here = self.group_of(&r.repo.id);
        let layout = r.layout;
        let queue_override = r.queue_override;
        let eligible = |i: usize| {
            let s = &r.sections[i];
            (!only_pending || !s.reviewed)
                && (!pending || from.is_none_or(|j| r.sections[j].key.path != s.key.path))
        };
        let n = r.sections.len();
        let local = |wrapped: bool| {
            let split = if forward {
                from.map_or(0, |i| i + 1)
            } else {
                from.unwrap_or(n)
            };
            let indices = if forward != wrapped {
                split..n
            } else {
                0..split
            };
            let mut range = indices.filter(|&i| eligible(i));
            if forward {
                range.next()
            } else {
                range.next_back()
            }
        };
        let mut target = here
            .filter(|&g| self.scm_group_visible(g))
            .and_then(|g| local(false).map(|i| (g, i)));
        if target.is_none() {
            let order: Vec<_> = self
                .rows
                .iter()
                .filter_map(|row| {
                    if let Row::Group(g) = row {
                        Some(*g)
                    } else {
                        None
                    }
                })
                .collect();
            let pos = order.iter().position(|&g| Some(g) == here);
            let other = (0..order.len())
                .map(|k| {
                    if forward {
                        order[(pos.map_or(0, |j| j + 1) + k) % order.len()]
                    } else {
                        order[(pos.unwrap_or(order.len()) + order.len() - 1 - k) % order.len()]
                    }
                })
                .find(|&g| Some(g) != here && self.review_nav.has_changes(g, only_pending));
            if let Some(g) = other {
                self.open_combined(g, window, cx);
                let Some(r) = self.combined.as_mut() else {
                    return;
                };
                r.layout = layout;
                r.queue_override = queue_override;
                let mut candidates = r
                    .sections
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !only_pending || !s.reviewed);
                let next = if forward {
                    candidates.next()
                } else {
                    candidates.next_back()
                };
                target = next.map(|(i, _)| (g, i));
                // A restored focus bookmark can have just one visible section.
                r.relist(ListOffset::default());
            } else if pos.is_some() {
                target = here.and_then(|g| local(true).map(|i| (g, i)));
            }
        }
        let Some((g, i)) = target else { return };
        let r = self.combined.as_mut().unwrap();
        r.jump(i);
        let key = &r.sections[i].key;
        let group = &mut self.groups[g];
        let (collapsed, folders) = if key.staged {
            (
                &mut group.staged_collapsed,
                &mut group.staged_folders_collapsed,
            )
        } else {
            (
                &mut group.changes_collapsed,
                &mut group.changes_folders_collapsed,
            )
        };
        let mut rebuild = !group.expanded || *collapsed;
        group.expanded = true;
        *collapsed = false;
        for parent in key.path.ancestors().skip(1) {
            rebuild |= folders.remove(parent);
        }
        if rebuild {
            self.refill_scm_rows();
        }
        self.focus_review(window, cx);
        cx.notify();
    }

    pub(in crate::workbench) fn review_focused_layout(&self) -> bool {
        self.active == Pane::Combined && self.combined.as_ref().is_some_and(|r| r.layout.focus)
    }

    pub(in crate::workbench) fn using_review_queue(&self) -> bool {
        self.active == Pane::Combined && self.sidebar == Sidebar::SourceControl
    }

    pub(in crate::workbench) fn review_hides_sidebar(&self, window: &Window) -> bool {
        if self.using_review_queue()
            && let Some(show) = self.combined.as_ref().and_then(|r| r.queue_override)
        {
            return !show;
        }
        self.review_focused_layout()
            || (self.using_review_queue()
                && self.combined.as_ref().is_some_and(|r| r.layout.split)
                && window.viewport_size().width < self.sidebar_width + theme::EDITOR_MIN * 2.)
    }

    pub(in crate::workbench) fn restore_review_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review_hides_sidebar(window)
            && let Some(r) = &mut self.combined
        {
            r.queue_override = None;
            r.change_layout(Layout::default());
            self.focus_review(window, cx);
            cx.notify();
        }
    }

    pub(in crate::workbench) fn focus_review(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active == Pane::Combined
            && let Some(r) = &self.combined
        {
            r.focus.focus(window, cx);
        }
    }

    pub(in crate::workbench) fn toggle_review_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_nav.pending_only = !self.review_nav.pending_only;
        self.refill_scm_rows();
        if let Some(r) = self.combined.as_mut() {
            let mut top = r.top();
            if let Some(i) = r.selected {
                top.item_ix = i;
                top.offset_in_item = theme::ROW_HEIGHT * r.target_row as f32;
            }
            r.pending_only = self.review_nav.pending_only;
            r.relist(top);
            if self.active == Pane::Combined && r.pending_only && r.visible.is_empty() {
                self.step_review(None, true, true, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn review_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let m = key.modifiers;
        if self.active != Pane::Combined
            || !self
                .combined
                .as_ref()
                .is_some_and(|r| r.focus.is_focused(window))
            || m.control
            || m.alt
            || m.platform
            || m.function
            || self.quick_open.is_some()
        {
            return;
        }
        let action = match (key.key.as_str(), m.shift) {
            ("q", false) if self.using_review_queue() => "queue",
            ("escape", false)
                if self
                    .combined
                    .as_ref()
                    .is_some_and(|r| r.queue_override == Some(true)) =>
            {
                "queue"
            }
            ("j", false) => "next",
            ("k", false) => "prev",
            ("up", false) => "up",
            ("down", false) => "down",
            ("space", false) => "focus",
            ("escape", false) if self.review_focused_layout() => "focus",
            ("1", false) => "inline",
            ("2", false) => "split",
            ("3", false) => "focus",
            ("f", false) => "find",
            ("r", true) | ("R", true) => "advance",
            ("r", false) => "mark",
            ("enter", false) => "open",
            _ => return,
        };
        cx.stop_propagation();
        if !event.is_held || matches!(action, "prev" | "next" | "up" | "down") {
            self.review_action(action, window, cx);
        }
    }

    pub(super) fn review_action(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Pane::Combined {
            return;
        }
        if action == "queue" {
            let show = self.review_hides_sidebar(window);
            if !self.sidebar_visible {
                self.sidebar_visible = true;
                if let Some(r) = &mut self.combined {
                    r.queue_override = Some(true);
                }
                self.remember_layout(true, cx);
            } else if let Some(r) = &mut self.combined {
                r.queue_override = Some(show);
            }
            self.focus_review(window, cx);
            cx.notify();
            return;
        }
        let Some(r) = self.combined.as_mut() else {
            return;
        };
        let i = r.current_index();
        let l = r.layout;
        match action {
            "prev" | "next" => self.step_review(i, action == "next", false, window, cx),
            "up" | "down" => {
                let forward = action == "down";
                if !r.step_in_hunk_list(forward) {
                    self.step_review(i, forward, false, window, cx);
                    if !forward
                        && let Some(r) = &mut self.combined
                        && let Some(i) = r.current_index()
                        && let Some(last) = r.body(i).and_then(|b| b.hunks.len().checked_sub(1))
                    {
                        r.jump_hunk(i, last);
                    }
                }
            }
            "inline" | "split" => r.change_layout(Layout {
                split: action == "split",
                focus: false,
                ..l
            }),
            "focus" => r.change_layout(Layout {
                focus: !l.focus,
                ..l
            }),
            "clean" => r.change_layout(Layout {
                clean: !l.clean,
                ..l
            }),
            "pending" => self.step_review(i, true, true, window, cx),
            "filter" => self.toggle_review_filter(window, cx),
            "advance" if i.is_some_and(|i| r.sections[i].reviewed) => {
                self.step_review(i, true, true, window, cx)
            }
            "mark" | "advance" => {
                if let Some(i) = i {
                    self.toggle_reviewed(i, action == "advance", window, cx);
                }
            }
            "find" => {
                self.review_picker(window, cx);
                return;
            }
            "open" => {
                if let Some(i) = i {
                    let section = &r.sections[i];
                    let index = section.index;
                    let key = section.key.clone();
                    let id = r.repo.id.clone();
                    if let Some(g) = self.group_of(&id)
                        && self.groups[g]
                            .status
                            .as_ref()
                            .and_then(|s| s.as_ref().ok())
                            .and_then(|s| s.changes.get(index))
                            .is_some_and(|c| key.matches_change(c))
                    {
                        self.open_diff(g, index, key.side(), window, cx);
                    }
                }
                return;
            }
            _ => return,
        }
        self.focus_review(window, cx);
        cx.notify();
    }

    fn review_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.combined else { return };
        let mut items = Vec::new();
        for (i, s) in r
            .sections
            .iter()
            .enumerate()
            .filter(|(_, s)| !r.pending_only || !s.reviewed)
        {
            let path = s.key.path.to_string_lossy().replace(SINGLE_LINE, "⏎");
            let side = if s.key.conflict {
                "冲突"
            } else if s.key.staged {
                "已暂存"
            } else if s.key.untracked {
                "未跟踪"
            } else {
                "未暂存"
            };
            let item = |label: String, hunk| PickItem {
                label,
                detail: side.into(),
                icon: PickIcon::Lucide(IconName::FileSearch),
                keys: vec![],
                pick: Pick::Review {
                    token: r.cancel.clone(),
                    index: i,
                    hunk,
                },
            };
            items.push(item(path.clone(), None));
            if let Some(body) = r.body(i) {
                for (j, h) in body.hunks.iter().enumerate() {
                    items.push(item(format!("{}:{}  {}", path, h.start, h.label), Some(j)));
                }
            }
        }
        self.open_picker(
            items,
            "查找变更文件或已加载的变更块".into(),
            "没有匹配的变更",
            window,
            cx,
        );
    }

    pub(in crate::workbench) fn choose_review(
        &mut self,
        token: Arc<AtomicBool>,
        index: usize,
        hunk: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Pane::Combined {
            return;
        }
        if let Some(r) = self
            .combined
            .as_mut()
            .filter(|r| Arc::ptr_eq(&r.cancel, &token) && index < r.sections.len())
        {
            if let Some(j) = hunk
                && r.body(index).is_some()
            {
                r.jump_hunk(index, j)
            } else {
                r.jump(index)
            }
        } else {
            self.message = "变更列表已更新，请重新选择".into();
        }
        self.focus_review(window, cx);
        cx.notify();
    }
}
