//! Repository-wide, read-only change excerpts. Only list items requested by layout run Git,
//! one at a time. Full comparison, selection and staging stay in the single-file Diff.
use super::*;
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::Scrollbar,
    },
};
use workspace_editor_git::Change;

const MAX_EXCERPTS: usize = 96;
const MAX_OUTLINE_ROWS: usize = 6;
mod body;
mod controls;
mod excerpt;
mod progress;
mod queue;
mod studio;
use studio::Layout;
mod header;
mod navigation;
use excerpt::Excerpt;
pub(super) use navigation::Navigation;

pub(super) fn operation(change: &Change, side: DiffSide) -> Operation {
    if change.kind == ChangeKind::Untracked {
        Operation::UntrackedDiff {
            path: change.path.clone(),
        }
    } else {
        Operation::Diff {
            side,
            path: change.path.clone(),
            original_path: change.original_path.clone(),
        }
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    original: Option<PathBuf>,
    staged: bool,
    untracked: bool,
    conflict: bool,
}

impl Key {
    fn new(change: &Change, staged: bool) -> Self {
        Self {
            path: change.path.clone(),
            original: change.original_path.clone(),
            staged,
            untracked: change.kind == ChangeKind::Untracked,
            conflict: change.kind == ChangeKind::Conflict,
        }
    }
    fn matches_change(&self, change: &Change) -> bool {
        in_change_group(change, self.side())
            && self.path == change.path
            && self.original == change.original_path
            && self.untracked == (change.kind == ChangeKind::Untracked)
            && self.conflict == (change.kind == ChangeKind::Conflict)
    }

    fn side(&self) -> DiffSide {
        if self.staged {
            DiffSide::Staged
        } else {
            DiffSide::Worktree
        }
    }
}

struct Section {
    key: Key,
    index: usize,
    collapsed: bool,
    reviewed: bool,
    deleted: bool,
}

struct Cached {
    body: Excerpt,
    disk: Option<progress::DiskTag>,
    fresh: bool,
}

pub(super) struct Combined {
    pub(super) repo: Repository,
    list: ListState,
    repos: ScrollHandle,
    layout: Layout,
    focus: FocusHandle,
    mark: Option<Task<()>>,
    target_row: usize,
    queue_override: Option<bool>,
    sections: Vec<Section>,
    by_change: Vec<[Option<usize>; 2]>, // Git status index and side → section
    // The visible list maps to stable section indices; filtering never reassigns a cached patch.
    visible: Vec<usize>,
    pending_only: bool,
    selected: Option<usize>,
    restore_top: Option<ListOffset>,
    reviewed: usize,
    total: usize,
    fold_new: bool,
    cache: HashMap<usize, Cached>,
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
    error: Option<String>,
}

impl Drop for Combined {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Combined {
    fn refresh(&mut self, status: Result<&Status, &str>, reviewed: &HashSet<&std::path::Path>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.task = None;
        self.mark = None;
        let mut top = self.restore_top.take().unwrap_or_else(|| self.top());
        let old = std::mem::take(&mut self.sections);
        let mut old_cache = std::mem::take(&mut self.cache);
        let positions: HashMap<_, _> = old.iter().enumerate().map(|(i, s)| (&s.key, i)).collect();
        self.error = status.err().map(str::to_owned);
        let mut names = HashSet::new();
        let mut anchor = None;
        let selected = self.selected.take();
        self.by_change.clear();
        if let Ok(status) = status {
            self.by_change.resize(status.changes.len(), [None; 2]);
            for side in [DiffSide::Staged, DiffSide::Worktree] {
                let changes: Vec<_> = status
                    .changes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| in_change_group(c, side).then_some(i))
                    .collect();
                let mut order = Vec::with_capacity(changes.len());
                scm_tree::ChangeTree::new(status, &changes, &mut HashSet::new())
                    .file_order(&mut order);
                for index in order {
                    let change = &status.changes[index];
                    names.insert(change.path.as_path());
                    self.by_change[index][side as usize] = Some(self.sections.len());
                    let key = Key::new(change, matches!(side, DiffSide::Staged));
                    let pos = self.sections.len();
                    let mut collapsed = self.fold_new;
                    if let Some(&previous) = positions.get(&key) {
                        if previous == top.item_ix {
                            anchor = Some(pos);
                        }
                        if Some(previous) == selected {
                            self.selected = Some(pos);
                        }
                        collapsed = old[previous].collapsed;
                        if let Some(mut cached) = old_cache.remove(&previous) {
                            cached.fresh = false;
                            self.cache.insert(pos, cached);
                        }
                    }
                    self.sections.push(Section {
                        key,
                        index,
                        collapsed,
                        reviewed: false,
                        deleted: change.worktree == b'D'
                            || (change.index == b'D' && change.worktree == b'.'),
                    });
                }
            }
        }
        self.total = names.len();
        if let Some(pos) = anchor {
            top.item_ix = pos;
        } else {
            top.offset_in_item = Pixels::ZERO;
        }
        self.update_progress(reviewed);
        self.relist(top);
    }

    fn stats(&self, i: usize) -> Option<(usize, usize)> {
        let cached = self.cache.get(&i)?;
        (cached.fresh && !cached.body.lines.is_empty())
            .then_some((cached.body.added, cached.body.deleted))
    }

    fn update_progress(&mut self, paths: &HashSet<&std::path::Path>) -> bool {
        let mut changed = false;
        let mut done = HashSet::new();
        for section in &mut self.sections {
            let reviewed = !section.key.conflict
                && !section.deleted
                && paths.contains(section.key.path.as_path());
            if reviewed {
                done.insert(section.key.path.as_path());
            }
            changed |= section.reviewed != reviewed;
            section.reviewed = reviewed;
        }
        self.reviewed = done.len();
        changed
    }

    // Offsets here refer to the full section list, including filtered-out entries.
    fn top(&self) -> ListOffset {
        let mut top = self.list.logical_scroll_top();
        top.item_ix = self.visible.get(top.item_ix).copied().unwrap_or_default();
        top
    }

    fn relist(&mut self, mut top: ListOffset) {
        self.visible.clear();
        self.visible.extend(
            self.sections
                .iter()
                .enumerate()
                .filter_map(|(i, s)| (!self.pending_only || !s.reviewed).then_some(i)),
        );
        if self.layout.focus && !self.visible.is_empty() {
            let row = self
                .visible
                .partition_point(|i| *i < top.item_ix)
                .min(self.visible.len() - 1);
            let i = self.visible[row];
            self.visible.clear();
            self.visible.push(i);
        }
        self.list
            .reset_with_uniform_height(self.visible.len(), theme::CODE_HEADER_HEIGHT);
        if !self.visible.is_empty() {
            let row = self
                .visible
                .partition_point(|i| *i < top.item_ix)
                .min(self.visible.len() - 1);
            // A partially visible header is still a valid anchor after switching repos.
            if self.visible[row] != top.item_ix
                || (self.sections[top.item_ix].collapsed
                    && top.offset_in_item >= theme::CODE_HEADER_HEIGHT)
            {
                top.offset_in_item = Pixels::ZERO;
            }
            top.item_ix = row;
            self.list.scroll_to(top);
        }
        if self.pending_only && self.selected.is_some_and(|i| self.sections[i].reviewed) {
            self.selected = None;
        }
    }

    fn remeasure(&self, i: usize) {
        if let Ok(row) = self.visible.binary_search(&i) {
            self.list.remeasure_items(row..row + 1);
        }
    }
}

impl Workbench {
    pub(super) fn open_combined(&mut self, g: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.groups.get(g) else {
            return;
        };
        self.scm_repo = Some(group.repo.id.clone());
        if self
            .combined
            .as_ref()
            .is_none_or(|r| r.repo.id != group.repo.id)
        {
            self.remember_combined();
            let list = ListState::new(0, ListAlignment::Top, theme::ROW_HEIGHT);
            let repo = self.groups[g].repo.clone();
            let id = repo.id.clone();
            list.set_scroll_handler(cx.listener(move |this, _, _, cx| {
                // GPUI holds a mutable borrow of ListState during this callback.
                if let Some(r) = &mut this.combined
                    && r.repo.id == id
                {
                    r.selected = None;
                    r.restore_top = None;
                    cx.notify();
                }
            }));
            self.combined = Some(Combined {
                repo,
                list,
                repos: Default::default(),
                layout: Layout::default(),
                focus: cx.focus_handle(),
                mark: None,
                target_row: 0,
                queue_override: None,
                sections: vec![],
                by_change: vec![],
                visible: vec![],
                pending_only: self.review_nav.pending_only,
                selected: None,
                restore_top: None,
                reviewed: 0,
                total: 0,
                fold_new: false,
                cache: HashMap::new(),
                cancel: Arc::default(),
                task: None,
                error: None,
            });
            self.refresh_combined();
        }
        self.select_pane(Pane::Combined, window, cx);
    }

    pub(super) fn pause_combined(&mut self) {
        if let Some(r) = self.combined.as_mut() {
            r.mark = None;
            if r.task.take().is_some() {
                r.cancel.store(true, Ordering::Relaxed);
                r.cancel = Arc::default();
            }
        }
    }
    pub(super) fn close_combined(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_combined();
        if self.active == Pane::Combined {
            self.show_remaining_tab(window, cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_combined(&mut self) {
        let Some(review) = self.combined.as_mut() else {
            return;
        };
        let status = self
            .groups
            .iter()
            .find(|g| g.repo.id == review.repo.id)
            .and_then(|g| g.status.as_ref());
        let reviewed = self.reading.reviewed_paths(&review.repo.worktree);
        review.refresh(
            match status {
                Some(Ok(status)) => Ok(status),
                Some(Err(message)) => Err(message),
                None => Err("当前仓库不可用"),
            },
            &reviewed,
        );
        if !review.sections.is_empty() {
            review.restore(&mut self.review_nav);
        }
    }

    pub(super) fn sync_combined_progress(&mut self) {
        if self.review_nav.pending_only {
            self.refill_scm_rows();
        } else {
            self.refresh_review_counts();
        }
        let Some(review) = self.combined.as_mut() else {
            return;
        };
        let paths = self.reading.reviewed_paths(&review.repo.worktree);
        if review.update_progress(&paths) && review.pending_only {
            review.relist(review.top());
        }
    }

    /// Read only an already measured excerpt. Rendering the sidebar must never load a patch.
    pub(super) fn review_stats(
        &self,
        g: usize,
        i: usize,
        side: DiffSide,
    ) -> Option<(usize, usize)> {
        let group = self.groups.get(g)?;
        let r = self
            .combined
            .as_ref()
            .filter(|r| r.repo.id == group.repo.id)?;
        let change = group.status.as_ref()?.as_ref().ok()?.changes.get(i)?;
        let pos = r.by_change.get(i)?[side as usize]?;
        r.sections[pos]
            .key
            .matches_change(change)
            .then(|| r.stats(pos))
            .flatten()
    }

    fn load_excerpt(&mut self, i: usize, capacity: usize, cx: &mut Context<Self>) {
        let Some(review) = self.combined.as_mut() else {
            return;
        };
        if review.task.is_some() || review.cache.get(&i).is_some_and(|c| c.fresh) {
            return;
        }
        let Some(section) = review.sections.get(i).filter(|s| !s.collapsed) else {
            return;
        };
        let Some(change) = self
            .groups
            .iter()
            .find(|g| g.repo.id == review.repo.id)
            .and_then(|g| g.status.as_ref()?.as_ref().ok()?.changes.get(section.index))
        else {
            return;
        };
        if !section.key.matches_change(change) {
            return;
        }
        let request = Request {
            repo: review.repo.clone(),
            generation: self.generation,
            operation: operation(change, section.key.side()),
        };
        let conflict = change.kind == ChangeKind::Conflict;
        let disk_path = (!section.key.staged && !section.deleted && !conflict)
            .then(|| review.repo.worktree.join(&section.key.path));
        let cancel = review.cancel.clone();
        let service = self.service.clone();
        let job = cx.background_spawn(async move {
            let stamp = || disk_path.as_deref().and_then(progress::DiskTag::read);
            let before = stamp();
            let body = if conflict {
                Excerpt {
                    note: Some("合并冲突，请打开文件处理".into()),
                    ..Default::default()
                }
            } else {
                match service.review_excerpt(&request, &cancel) {
                    Ok(reply) => Excerpt::parse(&reply.output),
                    Err(e) => Excerpt {
                        note: Some(format!("Diff 加载失败：{e}")),
                        ..Default::default()
                    },
                }
            };
            let disk =
                before.filter(|tag| !cancel.load(Ordering::Relaxed) && stamp() == Some(*tag));
            Cached {
                body,
                disk,
                fresh: true,
            }
        });
        let generation = review.cancel.clone();
        review.task = Some(cx.spawn(async move |this, cx| {
            let cached = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(review) = this
                    .combined
                    .as_mut()
                    .filter(|r| Arc::ptr_eq(&generation, &r.cancel))
                else {
                    return;
                };
                review.task = None;
                if review.cache.len() >= capacity
                    && !review.cache.contains_key(&i)
                    && let Some(farthest) =
                        review.cache.keys().copied().max_by_key(|&j| i.abs_diff(j))
                {
                    review.cache.remove(&farthest);
                }
                review.cache.insert(i, cached);
                review.remeasure(i);
                if let Some(mut top) = review.restore_top.filter(|top| top.item_ix == i) {
                    review.restore_top = None;
                    if let Ok(row) = review.visible.binary_search(&i)
                        && !review.sections[i].collapsed
                    {
                        top.item_ix = row;
                        review.list.scroll_to(top);
                    }
                } else if let Some(target) = review.selected.filter(|&target| i <= target)
                    && let Ok(row) = review.visible.binary_search(&target)
                {
                    // A jump near EOF initially clamps to the last screen of headers.
                    // Keep it anchored as earlier excerpts grow, until the user scrolls.
                    review.list.scroll_to(ListOffset {
                        item_ix: row,
                        offset_in_item: theme::ROW_HEIGHT * review.target_row as f32,
                    });
                }
                cx.notify();
            });
        }));
    }

    fn combined_item(&mut self, row: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(&i) = self.combined.as_ref().and_then(|r| r.visible.get(row)) else {
            return div().into_any_element();
        };
        // Keep room for every visible header, even on unusually tall displays.
        let capacity = MAX_EXCERPTS
            .max((window.viewport_size().height / theme::CODE_HEADER_HEIGHT).ceil() as usize + 8);
        if let Some(target) = self
            .combined
            .as_ref()
            .and_then(|r| r.restore_top.map(|top| top.item_ix).or(r.selected))
        {
            self.load_excerpt(target, capacity, cx);
        }
        self.load_excerpt(i, capacity, cx);
        let Some(review) = self.combined.as_ref() else {
            return div().into_any_element();
        };
        let Some(section) = review.sections.get(i) else {
            return div().into_any_element();
        };
        let colors = theme::colors(cx);
        let collapsed = section.collapsed;
        let cached = review
            .cache
            .get(&i)
            .filter(|c| c.fresh || !collapsed)
            .map(|c| &c.body);
        let mut block = v_flex()
            .relative()
            .w_full()
            .min_w_0()
            .pt(theme::CODE_HEADER_HEIGHT)
            .border_b_1()
            .border_color(colors.border);
        if !collapsed && let Some(body) = cached {
            let (split, clean) = review.layout.modes();
            block = block.child(body.render_body(split, clean, cx));
        }
        block.child(review.header(i, cx)).into_any_element()
    }

    pub(super) fn render_combined(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = &self.combined else {
            return div().into_any_element();
        };
        let sidebar = self.sidebar_visible && !self.review_hides_sidebar(window);
        let queue = sidebar && self.using_review_queue();
        let width = window.viewport_size().width;
        let wide = width
            >= theme::EDITOR_MIN * 2.
                + if sidebar {
                    self.sidebar_width
                } else {
                    Pixels::ZERO
                };
        let mut pane = self.review_shell(queue, wide, cx);
        if r.visible.is_empty() {
            let message = r.error.clone().unwrap_or_else(|| {
                if r.sections.is_empty() {
                    "当前仓库没有变更".into()
                } else {
                    "当前仓库的变更文件均已审阅".into()
                }
            });
            return pane.child(div().p_2().child(message)).into_any_element();
        }
        let items = list(
            r.list.clone(),
            cx.processor(|this, i: usize, window, cx| this.combined_item(i, window, cx)),
        )
        .size_full();
        // Leave just enough scroll range to bring the last change under the header.
        let tail = r
            .visible
            .last()
            .copied()
            .filter(|&i| !r.sections[i].collapsed)
            .map(|i| {
                r.body(i)
                    .map_or(Pixels::ZERO, |b| b.last_hunk_height(r.layout.modes()))
            });
        let items = container_query(move |bounds, _, _| {
            let space = tail.map_or(Pixels::ZERO, |h| {
                (bounds.height - h - theme::CODE_HEADER_HEIGHT).max(Pixels::ZERO)
            });
            items.pb(space)
        })
        .size_full();
        let content = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(items)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::new(&r.list).id("review-scrollbar")),
            );
        pane = pane
            .child(self.review_content(content.into_any_element(), queue, cx))
            .child(self.review_pager(queue, wide, cx));
        pane.into_any_element()
    }
}

#[cfg(test)]
mod studio_tests;
#[cfg(test)]
mod tests;
