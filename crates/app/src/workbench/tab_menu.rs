//! The editor tab's right-click menu, VS Code's trimmed to what this editor needs: close,
//! close others, close all, copy (relative) path, reveal in Finder and in the Explorer. Menu
//! items act on the right-clicked tab; their shortcuts act on the active tab.

use super::{Pane, Sidebar, Workbench, explorer_ops::REVEAL_LABEL};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use std::path::PathBuf;

gpui_kit::actions!(
    tab,
    [
        CloseOtherEditors,
        CloseAllEditors,
        CopyActivePath,
        CopyActiveRelativePath,
        RevealActiveInFinder,
        RevealActiveInExplorer,
        ReopenClosedEditor
    ]
);

/// A closed document tab, for ⇧⌘T: the file and where the cursor was.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ClosedTab {
    pub path: PathBuf,
    /// UTF-8 offset of the cursor when the tab closed.
    pub offset: usize,
}

/// The window's closed-tab stack (in memory only): most recent first, one entry per path.
#[derive(Default)]
pub(super) struct ClosedTabs {
    tabs: Vec<ClosedTab>,
}

/// VS Code keeps a hundred; twenty is plenty for a window that holds at most 20 documents.
const MAX_CLOSED: usize = 20;

impl ClosedTabs {
    /// Re-closing a path replaces its entry and moves it to the top.
    pub(super) fn push(&mut self, tab: ClosedTab) {
        self.tabs.retain(|kept| kept.path != tab.path);
        self.tabs.insert(0, tab);
        self.tabs.truncate(MAX_CLOSED);
    }

    /// The most recently closed tab whose file still exists; missing files are dropped.
    pub(super) fn pop_existing(&mut self) -> Option<ClosedTab> {
        loop {
            let tab = self.tabs.first()?;
            if tab.path.is_file() {
                return Some(self.tabs.remove(0));
            }
            self.tabs.remove(0);
        }
    }

    #[cfg(test)]
    fn paths(&self) -> Vec<&PathBuf> {
        self.tabs.iter().map(|tab| &tab.path).collect()
    }
}

type PaneAction = fn(&mut Workbench, Pane, &mut Window, &mut Context<Workbench>);
type TabPathAction = fn(&mut Workbench, Pane, PathBuf, &mut Window, &mut Context<Workbench>);

impl Workbench {
    /// The file a tab shows: the document, the diffed file, the graph's repository.
    pub(super) fn pane_path(&self, pane: Pane) -> Option<PathBuf> {
        match pane {
            Pane::Document(id) => self
                .documents
                .iter()
                .find(|doc| doc.id == id && !doc.untitled)
                .map(|doc| doc.path.clone()),
            Pane::Diff => self.diff.tab.as_ref().map(|diff| diff.path.clone()),
            Pane::Graph => self.graph.as_ref().map(|graph| graph.repo.worktree.clone()),
            Pane::Combined => self
                .combined
                .as_ref()
                .map(|combined| combined.repo.worktree.clone()),
            Pane::Large => self.large.as_ref().map(|large| large.path.clone()),
            Pane::Image(id) => self
                .images
                .iter()
                .find(|image| image.id == id)
                .map(|image| image.path.clone()),
            Pane::SavedDiff(id) => self
                .archived_diffs
                .iter()
                .find(|saved| saved.id == id)
                .and_then(|saved| saved.pane.tab.as_ref())
                .map(|tab| tab.path.clone()),
            Pane::Welcome | Pane::Settings => None,
        }
    }

    pub(super) fn tab_menu(
        &self,
        pane: Pane,
        pending: Option<PathBuf>,
        menu: PopupMenu,
        view: Entity<Self>,
    ) -> PopupMenu {
        let path = pending.clone().or_else(|| self.pane_path(pane));
        let tabs = self.documents.len()
            + self.pending_tabs.len()
            + usize::from(self.diff.tab.is_some())
            + usize::from(self.graph.is_some())
            + usize::from(self.large.is_some())
            + usize::from(self.settings_pane.is_some())
            + self.images.len()
            + self.archived_diffs.len();
        let in_tree = (pending.is_some() || matches!(pane, Pane::Document(_) | Pane::Image(_)))
            && path
                .as_ref()
                .zip(self.root.as_ref())
                .is_some_and(|(path, root)| path.starts_with(root));
        let item = |label: &'static str, action: Box<dyn Action>, run: PaneAction| {
            let view = view.clone();
            PopupMenuItem::new(label)
                .action(action)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| run(this, pane, window, cx));
                })
        };
        let path_item = |label: &'static str, action: Box<dyn Action>, run: TabPathAction| {
            let view = view.clone();
            let path = path.clone();
            PopupMenuItem::new(label)
                .action(action)
                .disabled(path.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(path) = path.clone() {
                        view.update(cx, |this, cx| run(this, pane, path, window, cx));
                    }
                })
        };
        let menu = menu
            .action_context(self.focus_handle.clone())
            .item(
                PopupMenuItem::new("关闭")
                    .action(Box::new(super::CloseEditor))
                    .on_click({
                        let view = view.clone();
                        let pending = pending.clone();
                        move |_, window, cx| {
                            view.update(cx, |this, cx| match &pending {
                                Some(path) => this.drop_pending_tab(path, window, cx),
                                None => this.close_pane(pane, window, cx),
                            });
                        }
                    }),
            )
            .item(
                PopupMenuItem::new("关闭其他")
                    .action(Box::new(CloseOtherEditors))
                    .disabled(tabs < 2)
                    .on_click({
                        let view = view.clone();
                        move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.close_panes_except(pane, pending.clone(), window, cx);
                            });
                        }
                    }),
            )
            .item(item(
                "全部关闭",
                Box::new(CloseAllEditors),
                |this, _, window, cx| this.close_all_panes(window, cx),
            ))
            .separator()
            .item(path_item(
                "复制路径",
                Box::new(CopyActivePath),
                |this, _, path, _, cx| this.copy_tab_path(&path, false, cx),
            ))
            .item(path_item(
                "复制相对路径",
                Box::new(CopyActiveRelativePath),
                |this, _, path, _, cx| this.copy_tab_path(&path, true, cx),
            ))
            .separator()
            .item(path_item(
                REVEAL_LABEL,
                Box::new(RevealActiveInFinder),
                |this, _, path, _, cx| this.reveal_in_finder(path, cx),
            ))
            .item(
                path_item(
                    "在资源管理器视图中显示",
                    Box::new(RevealActiveInExplorer),
                    Workbench::reveal_tab_in_explorer,
                )
                .disabled(!in_tree),
            );
        if let Some(path) = path {
            self.reading_file_menu(path, menu, view)
        } else {
            menu
        }
    }

    pub(super) fn close_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        match pane {
            Pane::Document(id) => self.close_document(id, window, cx),
            Pane::Diff => self.close_preview(window, cx),
            Pane::Graph => self.close_graph(window, cx),
            Pane::Combined => self.close_combined(window, cx),
            Pane::Large => self.close_large(window, cx),
            Pane::Image(id) => self.close_image(id, window, cx),
            Pane::SavedDiff(id) => self.close_saved_diff(id, window, cx),
            Pane::Settings => self.close_settings(window, cx),
            Pane::Welcome => {}
        }
    }

    /// Every tab but `keep`; edited documents are asked about together.
    pub(super) fn close_other_panes(
        &mut self,
        keep: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keep == Pane::Welcome {
            return;
        }
        self.close_panes_except(keep, None, window, cx);
    }

    pub(super) fn close_all_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_panes_except(Pane::Welcome, None, window, cx);
    }

    fn close_panes_except(
        &mut self,
        keep: Pane,
        keep_pending: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keep != Pane::Welcome && self.active != keep {
            self.select_pane(keep, window, cx);
        }
        let keep = if matches!(keep, Pane::SavedDiff(_)) {
            Pane::Diff
        } else {
            keep
        };
        let others: Vec<_> = self
            .documents
            .iter()
            .map(|doc| doc.id)
            .filter(|id| Pane::Document(*id) != keep)
            .collect();
        let pending: Vec<_> = self
            .pending_tabs
            .iter()
            .filter(|path| Some(*path) != keep_pending.as_ref())
            .cloned()
            .collect();
        let close = self.confirm_close_approval(others.clone(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(approval) = close.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    if others
                        .iter()
                        .any(|id| this.document(*id).is_some_and(|doc| !approval.allows(doc)))
                    {
                        return;
                    }
                    // Restore the kept pane before removal can activate another fixed comparison.
                    this.select_pane(keep, window, cx);
                    for id in others {
                        this.remove_document(id, window, cx);
                    }
                    // Remove fixed comparisons before a closed active pane chooses a successor.
                    let saved: Vec<_> = this.archived_diffs.iter().map(|saved| saved.id).collect();
                    for id in saved {
                        this.close_saved_diff(id, window, cx);
                    }
                    if keep != Pane::Diff && this.diff.tab.is_some() {
                        this.close_preview(window, cx);
                    }
                    if keep != Pane::Combined && this.combined.is_some() {
                        this.close_combined(window, cx);
                    }
                    if keep != Pane::Graph && this.graph.is_some() {
                        this.close_graph(window, cx);
                    }
                    if keep != Pane::Large && this.large.is_some() {
                        this.close_large(window, cx);
                    }
                    if keep != Pane::Settings && this.settings_pane.is_some() {
                        this.close_settings(window, cx);
                    }
                    let images: Vec<_> = this
                        .images
                        .iter()
                        .filter(|image| Pane::Image(image.id) != keep)
                        .map(|image| image.id)
                        .collect();
                    for id in images {
                        this.close_image(id, window, cx);
                    }
                    for path in pending {
                        this.remove_pending_tab(&path);
                    }
                    if let Some(path) = keep_pending {
                        this.open_pending_tab(path, window, cx);
                    } else {
                        this.select_pane(
                            if keep == Pane::Welcome {
                                this.active
                            } else {
                                keep
                            },
                            window,
                            cx,
                        );
                    }
                    this.remember_tabs(true, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn copy_pane_path(&mut self, pane: Pane, relative: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.pane_path(pane) {
            self.copy_tab_path(&path, relative, cx);
        }
    }

    fn copy_tab_path(&mut self, path: &std::path::Path, relative: bool, cx: &mut Context<Self>) {
        let text = if relative {
            self.relative(path).display().to_string()
        } else {
            path.display().to_string()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.message = "已复制路径".into();
        cx.notify();
    }

    pub(super) fn reveal_pane_in_finder(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if let Some(path) = self.pane_path(pane) {
            self.reveal_in_finder(path, cx);
        }
    }

    /// Shows the Explorer with the tab's file selected; folders on the way are expanded as
    /// they load.
    pub(super) fn reveal_pane_in_explorer(
        &mut self,
        pane: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(pane, Pane::Document(_) | Pane::Image(_)) {
            return;
        }
        let Some(path) = self.pane_path(pane) else {
            return;
        };
        self.reveal_tab_in_explorer(pane, path, window, cx);
    }

    fn reveal_tab_in_explorer(
        &mut self,
        pane: Pane,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar = Sidebar::Explorer;
        self.sidebar_visible = true;
        self.remember_layout(true, cx);
        if matches!(pane, Pane::Document(_)) {
            self.select_pane(pane, window, cx);
        }
        self.select_tree_path(path.clone(), window, cx);
        // Only this explicit request expands the folders on the way; selecting a tab does not.
        self.explorer.reveal_pending = Some(path);
        self.reveal_tree_entry(window, cx);
    }

    pub(super) fn active_pane_action(
        &mut self,
        run: PaneAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active;
        run(self, pane, window, cx);
    }

    /// ⇧⌘T: reopens the most recently closed tab whose file is still there, cursor restored.
    pub(super) fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.closed_tabs.pop_existing() else {
            self.message = "没有可以重新打开的编辑器".into();
            cx.notify();
            return;
        };
        // open_file loads in the background and applies the pending placement.
        self.nav.pending_place = Some((
            tab.path.clone(),
            super::navigation::Placement::Offset(tab.offset),
        ));
        let root = self.root_for(&tab.path);
        self.open_file(tab.path, root, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{ClosedTab, ClosedTabs, MAX_CLOSED};
    use std::path::PathBuf;

    fn tab(name: &str, offset: usize) -> ClosedTab {
        ClosedTab {
            path: PathBuf::from(name),
            offset,
        }
    }

    #[test]
    fn reclosing_a_path_keeps_only_the_latest() {
        let mut tabs = ClosedTabs::default();
        tabs.push(tab("/a.rs", 3));
        tabs.push(tab("/b.rs", 0));
        tabs.push(tab("/a.rs", 40));
        assert_eq!(
            tabs.paths(),
            [&PathBuf::from("/a.rs"), &PathBuf::from("/b.rs")]
        );
        assert_eq!(tabs.pop_existing(), None); // none of them exists
    }

    #[test]
    fn the_stack_is_capped() {
        let mut tabs = ClosedTabs::default();
        for i in 0..MAX_CLOSED + 5 {
            tabs.push(tab(&format!("/{i}.rs"), i));
        }
        assert_eq!(tabs.paths().len(), MAX_CLOSED);
        assert_eq!(tabs.tabs[0], tab("/24.rs", 24));
        assert!(!tabs.paths().contains(&&PathBuf::from("/0.rs")));
    }

    #[test]
    fn reopening_skips_files_that_are_gone() {
        let root = std::env::temp_dir().join(format!("zj-closed-tabs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let kept = root.join("kept.rs");
        std::fs::write(&kept, "fn main() {}\n").unwrap();
        let mut tabs = ClosedTabs::default();
        tabs.push(tab(kept.to_str().unwrap(), 7));
        tabs.push(tab(root.join("gone.rs").to_str().unwrap(), 1));
        assert_eq!(
            tabs.pop_existing(),
            Some(ClosedTab {
                path: kept.clone(),
                offset: 7
            })
        );
        assert_eq!(tabs.pop_existing(), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
