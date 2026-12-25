//! One live review per window. Inactive repositories keep positions, never patches or jobs.
use super::*;

#[derive(Default)]
pub(in crate::workbench) struct Navigation {
    saved: HashMap<RepoId, Bookmark>,
    pub(in crate::workbench) pending_only: bool,
    pub(super) progress: Vec<queue::RepoProgress>,
    pub(super) totals: (usize, usize),
    /// The change-tree row of the file being read, and its section. The tree only follows it;
    /// hunks are listed in the review itself, not under the row.
    pub(in crate::workbench) followed: Option<(usize, usize)>,
    initial_open: Option<u64>,
}

struct Bookmark {
    anchor: Option<Key>,
    offset: Pixels,
    layout: Layout,
    target_row: usize,
    selected: Option<Key>,
    fold_new: bool,
    exceptions: HashSet<Key>,
}

impl Key {
    fn matches_request(&self, request: &Request) -> bool {
        match &request.operation {
            Operation::Diff {
                side,
                path,
                original_path,
            } => {
                !self.conflict
                    && !self.untracked
                    && self.staged == matches!(side, DiffSide::Staged)
                    && self.path == *path
                    && self.original == *original_path
            }
            Operation::UntrackedDiff { path } => self.untracked && self.path == *path,
            _ => false,
        }
    }
}

impl Combined {
    pub(super) fn restore(&mut self, nav: &mut Navigation) {
        let Some(saved) = nav.saved.remove(&self.repo.id) else {
            return;
        };
        self.layout = saved.layout;
        self.target_row = saved.target_row;
        self.fold_new = saved.fold_new;
        let mut top = ListOffset::default();
        for (i, section) in self.sections.iter_mut().enumerate() {
            section.collapsed = saved.fold_new ^ saved.exceptions.contains(&section.key);
            if saved.selected.as_ref() == Some(&section.key) {
                self.selected = Some(i);
            }
            if saved.anchor.as_ref() == Some(&section.key) {
                top.item_ix = i;
                top.offset_in_item = saved.offset;
            }
        }
        self.relist(top);
        // Width/height estimates are only headers until the first patch arrives.
        // Reapply the intra-file offset once the actual content has been measured.
        if self.visible.binary_search(&top.item_ix).is_ok() && !self.sections[top.item_ix].collapsed
        {
            self.restore_top = Some(top);
        }
    }

    fn current(&self) -> Option<&Section> {
        let i = self.current_index()?;
        self.sections.get(i)
    }

    pub(super) fn jump(&mut self, i: usize) {
        if self.pending_only && self.sections[i].reviewed {
            return;
        }
        self.restore_top = None;
        self.target_row = 0;
        if self.layout.focus && !self.visible.contains(&i) {
            self.relist(ListOffset {
                item_ix: i,
                ..Default::default()
            });
        }
        let Ok(row) = self.visible.binary_search(&i) else {
            return;
        };
        self.selected = Some(i);
        if self.sections[i].collapsed {
            self.sections[i].collapsed = false;
            self.remeasure(i);
        }
        self.list.scroll_to(ListOffset {
            item_ix: row,
            ..Default::default()
        });
    }
}

impl Workbench {
    pub(in crate::workbench) fn default_review_group(&self) -> Option<usize> {
        let active = self.active_group();
        let previous = self
            .combined
            .as_ref()
            .and_then(|r| self.group_of(&r.repo.id));
        // Only choose a repository shown by the current sidebar filter. Prefer a
        // changed repository over an empty one, then the active document's repo.
        self.rows
            .iter()
            .filter_map(|row| match row {
                Row::Group(g) => Some(*g),
                _ => None,
            })
            .min_by_key(|&g| {
                let has_changes = self.review_nav.has_changes(g, self.review_nav.pending_only);
                (!has_changes, Some(g) != active, Some(g) != previous)
            })
    }

    pub(in crate::workbench) fn enter_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cx.global::<crate::settings::Settings>().combined_review {
            return;
        }
        if !self.refresh_completed && self.loading {
            self.cancel_file_open();
            self.review_nav.initial_open = Some(self.file_generation);
        } else if let Some(g) = self.default_review_group() {
            let from_diff = self.active == Pane::Diff;
            self.open_combined(g, window, cx);
            if from_diff
                && let Some(request) = self.diff.tab.as_ref().and_then(DiffTab::request)
                && let Some(r) = self.combined.as_mut()
                && request.repo.id == r.repo.id
                && let Some(i) = r
                    .sections
                    .iter()
                    .position(|s| s.key.matches_request(request))
            {
                r.jump(i);
            }
        }
    }

    pub(in crate::workbench) fn finish_review_entry(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_nav
            .saved
            .retain(|id, _| self.groups.iter().any(|g| &g.repo.id == id));
        if self.review_nav.initial_open.take() == Some(self.file_generation)
            && self.sidebar_visible
            && self.sidebar == Sidebar::SourceControl
        {
            let focused = self.scm_focus.is_focused(window);
            self.enter_review(window, cx);
            if focused && !self.using_review_queue() {
                self.scm_focus.focus(window, cx);
            }
        }
    }

    pub(super) fn remember_combined(&mut self) {
        let Some(r) = self.combined.take() else {
            return;
        };
        if r.sections.is_empty() {
            return;
        }
        let top = r.restore_top.unwrap_or_else(|| r.top());
        self.review_nav.saved.insert(
            r.repo.id.clone(),
            Bookmark {
                anchor: r.sections.get(top.item_ix).map(|s| s.key.clone()),
                offset: top.offset_in_item,
                layout: r.layout,
                target_row: r.target_row,
                selected: r.selected.map(|i| r.sections[i].key.clone()),
                fold_new: r.fold_new,
                exceptions: r
                    .sections
                    .iter()
                    .filter(|s| s.collapsed != r.fold_new)
                    .map(|s| s.key.clone())
                    .collect(),
            },
        );
    }

    pub(in crate::workbench) fn review_change(
        &mut self,
        g: usize,
        index: usize,
        side: DiffSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_combined(g, window, cx);
        let Some(r) = &mut self.combined else { return };
        if let Some(i) = r.by_change.get(index).and_then(|s| s[side as usize]) {
            r.jump(i);
            self.focus_review(window, cx);
            cx.notify();
        }
    }

    pub(in crate::workbench) fn set_review_mode(
        &mut self,
        combined: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cx.global::<crate::settings::Settings>().combined_review != combined {
            self.change_settings(window, cx, |s| s.combined_review = combined);
        }
        if combined {
            self.enter_review(window, cx);
        } else if self.active == Pane::Combined
            && let Some(r) = &self.combined
        {
            if let Some(g) = self.group_of(&r.repo.id)
                && let Some(s) = r.current()
            {
                self.open_diff(g, s.index, s.key.side(), window, cx);
            } else {
                self.close_combined(window, cx);
            }
        }
    }

    // Keep visual tracking independent from the keyboard target: merely scrolling
    // must not retarget Space (stage) or Cmd-Backspace (discard).
    pub(in crate::workbench) fn follow_review_in_scm(&mut self, window: &Window) {
        let previous = self.review_nav.followed;
        let current = self.scm_follow_target(window);
        if previous == current {
            return;
        }
        self.review_nav.followed = current;
        if let Some((row, _)) = current
            && !self.scm_focus.is_focused(window)
        {
            // Distant virtual rows have no measured height, so anchor by row index.
            let top = self.scm_list.logical_scroll_top();
            let height = self.scm_list.viewport_bounds().size.height;
            let slots = ((height + top.offset_in_item) / theme::ROW_HEIGHT).floor() as usize;
            if row < top.item_ix || (row == top.item_ix && top.offset_in_item > Pixels::ZERO) {
                self.scm_list.scroll_to_reveal_item(row);
            } else if height > Pixels::ZERO && row >= top.item_ix + slots {
                let capacity = (height / theme::ROW_HEIGHT).floor() as usize;
                self.scm_list.scroll_to(ListOffset {
                    item_ix: row.saturating_sub(capacity.saturating_sub(1)),
                    ..Default::default()
                });
            }
        }
    }

    fn scm_follow_target(&mut self, window: &Window) -> Option<(usize, usize)> {
        if !self.using_review_queue() || !self.sidebar_visible || self.review_hides_sidebar(window)
        {
            return None;
        }
        let r = self.combined.as_mut()?;
        if r.list.is_scrollbar_dragging() {
            r.selected = None;
            r.restore_top = None;
        }
        let i = r.current_index()?;
        let section = &r.sections[i];
        let matches_section = |row: &Row| {
            matches!(row, Row::File(g, index, side, _)
                if self.groups[*g].repo.id == r.repo.id
                    && *index == section.index
                    && matches!(side, DiffSide::Staged) == section.key.staged)
        };
        if let Some((row, old)) = self.review_nav.followed
            && old == i
            && self.rows.get(row).is_some_and(matches_section)
        {
            return Some((row, i));
        }
        self.rows
            .iter()
            .position(matches_section)
            .map(|row| (row, i))
    }

    pub(in crate::workbench) fn review_section(
        &self,
        g: usize,
        i: usize,
        side: DiffSide,
    ) -> Option<usize> {
        let r = self
            .combined
            .as_ref()
            .filter(|r| self.active == Pane::Combined && r.repo.id == self.groups[g].repo.id)?;
        r.by_change.get(i)?[side as usize]
    }

    pub(in crate::workbench) fn reviewing_row(&self, g: usize, i: usize, side: DiffSide) -> bool {
        self.combined.as_ref().is_some_and(|r| {
            r.repo.id == self.groups[g].repo.id
                && r.current().is_some_and(|s| {
                    s.index == i && s.key.staged == matches!(side, DiffSide::Staged)
                })
        })
    }
}
