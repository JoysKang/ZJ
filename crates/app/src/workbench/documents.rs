//! Saving, closing and quitting with unsaved changes, untitled buffers, auto-save, and files
//! that change on disk while open — the workbench side of [`crate::save`].
//!
//! - **Save:** ⌘S saves the active tab (an untitled one asks for a path), ⇧⌘S saves it under a
//!   new name, ⌥⌘S saves all.
//! - **Conflicts:** a file that changed on disk since it was loaded asks 覆盖 / 重新加载 / 比较.
//! - **Closing:** closing a tab, a window or the app with unsaved changes asks
//!   「要保存对 X 的更改吗？」.
//! - **External changes:** an unedited open file follows the disk silently; an edited one gets
//!   a banner (重新加载 / 比较 / 保留我的). A file deleted on disk keeps its buffer, marked 已删除.

use super::{
    DiffSource, DiffTab, Document, DocumentOwner, DocumentOwners, Pane, Workbench, language_for,
};
use crate::indent::{self, Indent};
use crate::replace;
use crate::save::{self, Answer, AutoSave, DiskState, OnDisk, SaveError};
use crate::theme;
use gpui_kit::{
    EntityInputHandler,
    assets::IconName,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{EditorState, InputEvent, TabSize},
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use workspace_editor_core::{DocumentId, FileIdentity};

gpui_kit::actions!(
    file,
    [
        Save,
        SaveAs,
        SaveAll,
        NewUntitled,
        CloseEditor,
        Quit,
        ToggleLineEnding,
        AutoSaveOff,
        AutoSaveAfterDelay,
        AutoSaveOnFocusChange
    ]
);

// VS Code's 查看: 切换自动换行.
gpui_kit::actions!(view, [ToggleSoftWrap]);

/// All open documents of all windows, for ownership and quit confirmation.
pub struct OpenDocuments(pub DocumentOwners);
impl Global for OpenDocuments {}

#[derive(Default)]
struct SaveTargets(Arc<Mutex<HashMap<PathBuf, Option<FileIdentity>>>>);
impl Global for SaveTargets {}

struct SaveTarget {
    path: PathBuf,
    targets: Arc<Mutex<HashMap<PathBuf, Option<FileIdentity>>>>,
}

impl Drop for SaveTarget {
    fn drop(&mut self) {
        self.targets.lock().unwrap().remove(&self.path);
    }
}

pub(super) fn target_is_saving(path: &Path, identity: FileIdentity, cx: &App) -> bool {
    cx.try_global::<SaveTargets>().is_some_and(|targets| {
        let targets = targets.0.lock().unwrap();
        targets.contains_key(path) || targets.values().any(|id| *id == Some(identity))
    })
}

pub(super) fn saving_under(paths: &[PathBuf], cx: &App) -> bool {
    cx.try_global::<SaveTargets>().is_some_and(|targets| {
        targets
            .0
            .lock()
            .unwrap()
            .keys()
            .any(|target| paths.iter().any(|source| target.starts_with(source)))
    })
}

fn canonical_save_target(path: &Path) -> std::io::Result<(PathBuf, Option<FileIdentity>)> {
    let path = match std::fs::canonicalize(path) {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .ok_or_else(|| std::io::Error::other("保存路径没有父目录"))?;
            let name = path
                .file_name()
                .ok_or_else(|| std::io::Error::other("保存路径没有文件名"))?;
            Ok(std::fs::canonicalize(parent)?.join(name))
        }
        Err(error) => Err(error),
    }?;
    let identity = match crate::files::FileStamp::read(&path) {
        Ok(stamp) => Some(stamp.identity()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok((path, identity))
}

/// 不保存 only authorizes discarding the versions named by this particular prompt.
#[derive(Default)]
pub(super) struct CloseApproval {
    discarded: HashMap<DocumentId, u64>,
}

impl CloseApproval {
    pub(super) fn allows(&self, doc: &Document) -> bool {
        !doc.dirty || self.discarded.get(&doc.id) == Some(&doc.version)
    }
}

pub(super) fn quit_is_approved(approvals: &HashMap<EntityId, CloseApproval>, cx: &App) -> bool {
    cx.global::<OpenDocuments>()
        .0
        .borrow()
        .values()
        .all(|owner| {
            owner.view.upgrade().is_none_or(|view| {
                view.read(cx).documents.iter().all(|doc| {
                    !doc.dirty
                        || approvals
                            .get(&view.entity_id())
                            .is_some_and(|approval| approval.allows(doc))
                })
            })
        })
}

/// The file on disk changed while its buffer has edits: the banner offers these.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Banner {
    Changed(DiskState),
}

/// ⌘Q and the menu's 退出: every window with unsaved changes asks in turn, then the app
/// quits. (A quit that the system starts, such as logging out, cannot be held up yet.)
pub fn quit(cx: &mut App) {
    crate::session::begin_quit(cx);
    let owners = cx.global::<OpenDocuments>().0.clone();
    let mut seen = HashSet::new();
    let windows: Vec<(AnyWindowHandle, WeakEntity<Workbench>)> = owners
        .borrow()
        .values()
        .filter(|owner| seen.insert(owner.view.entity_id()))
        .filter(|owner| {
            owner
                .view
                .upgrade()
                .is_some_and(|view| view.read(cx).documents.iter().any(|doc| doc.dirty))
        })
        .map(|owner| (owner.window, owner.view.clone()))
        .collect();
    cx.spawn(async move |cx| {
        let mut flow = save::QuitFlow::new(windows);
        let mut approvals = HashMap::new();
        while let Some((handle, view)) = flow.next() {
            let ask = handle.update(cx, |_, window, cx| {
                window.activate_window();
                view.update(cx, |this, cx| {
                    let ids = this.documents.iter().map(|doc| doc.id).collect();
                    this.confirm_close_approval(ids, window, cx)
                })
            });
            match ask {
                Ok(Ok(task)) => {
                    let approval = task.await;
                    flow.answered(approval.is_some());
                    if let Some(approval) = approval {
                        approvals.insert(view.entity_id(), approval);
                    }
                }
                // The window is already gone: nothing left to ask.
                _ => flow.answered(true),
            }
        }
        if flow.should_quit() {
            cx.update(|cx| {
                // Other windows remain editable while each prompt/save is pending.
                if !quit_is_approved(&approvals, cx) {
                    crate::session::cancel_quit(cx);
                    return;
                }
                // Every unsaved buffer was saved or discarded: no snapshot should outlive us.
                super::recovery::forget_everything(cx);
                cx.quit();
            });
        } else {
            cx.update(crate::session::cancel_quit);
        }
    })
    .detach();
}

impl Workbench {
    pub(super) fn document(&self, id: DocumentId) -> Option<&Document> {
        self.documents.iter().find(|doc| doc.id == id)
    }

    pub(super) fn document_mut(&mut self, id: DocumentId) -> Option<&mut Document> {
        self.documents.iter_mut().find(|doc| doc.id == id)
    }

    pub(super) fn active_document_id(&self) -> Option<DocumentId> {
        match self.active {
            Pane::Document(id) => Some(id),
            _ => None,
        }
    }

    /// Every edit: mark the buffer edited (unless it is a reload) and restart auto-save.
    pub(super) fn document_changed(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reloaded = self.reloading.remove(&id);
        let auto_save = cx.global::<crate::settings::Settings>().auto_save;
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        doc.version += 1;
        // The cursor observer may have run before this edit was counted.
        self.schedule_blame(cx);
        self.scan_conflicts(cx);
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        if reloaded {
            return;
        }
        doc.dirty = true;
        let completion = doc.settings_completion_version == Some(doc.version);
        if !completion {
            doc.settings_completion_version = None;
        }
        if !completion && auto_save == AutoSave::AfterDelay && !doc.untitled {
            let ticket = doc.auto_save.poke();
            doc.auto_save_task = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(save::AUTO_SAVE_DELAY).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    // The delay may outlive the setting: 文件 → 自动保存 can be switched to
                    // Off or 失去焦点时 while this timer is waiting.
                    let due = cx.global::<crate::settings::Settings>().auto_save
                        == AutoSave::AfterDelay
                        && this.document(id).is_some_and(|doc| {
                            doc.dirty && !doc.deleted && doc.auto_save.fire(ticket)
                        });
                    if due {
                        this.save_automatically(id, window, cx).detach();
                    }
                });
            }));
        }
        self.schedule_snapshot(id, window, cx);
    }

    /// files.autoSave = onFocusChange: the editor or window lost focus, or another tab was chosen.
    pub(super) fn auto_save_on_focus_change(
        &mut self,
        only: Option<DocumentId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cx.global::<crate::settings::Settings>().auto_save != AutoSave::OnFocusChange {
            return;
        }
        let ids: Vec<DocumentId> = self
            .documents
            .iter()
            // A file deleted on disk is only recreated by an explicit save.
            .filter(|doc| doc.dirty && !doc.untitled && !doc.saving && !doc.deleted)
            .filter(|doc| doc.settings_completion_version != Some(doc.version))
            .filter(|doc| only.is_none_or(|id| doc.id == id))
            .map(|doc| doc.id)
            .collect();
        for id in ids {
            self.save_automatically(id, window, cx).detach();
        }
    }

    /// An automatic save. A failure waits in the status bar instead of a dialog: the user
    /// did not ask for this write and may be typing when it fails.
    pub(super) fn save_automatically(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        self.save_document_inner(id, false, true, window, cx)
    }

    pub(super) fn set_auto_save(
        &mut self,
        mode: AutoSave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_settings(window, cx, |settings| settings.auto_save = mode);
        self.message = match mode {
            AutoSave::Off => "自动保存：关闭",
            AutoSave::AfterDelay => "自动保存：编辑后 1 秒",
            AutoSave::OnFocusChange => "自动保存：失去焦点时",
        }
        .into();
        cx.notify();
    }

    /// The editor and its subscription for a document's text.
    pub(super) fn document_editor(
        &mut self,
        id: DocumentId,
        path: &Path,
        text: String,
        indent: Indent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<EditorState>, Subscription) {
        let (language, _) = language_for(path);
        let view = cx.weak_entity();
        let editor = cx.new(|cx| {
            // The workbench's own find widget takes ⌘F (find_widget.rs).
            let mut state = EditorState::new(window, cx)
                .language(language)
                .searchable(false)
                .tab_size(tab_size(indent))
                .soft_wrap(soft_wrap_default(language))
                .default_value(text);
            if path.is_absolute() {
                super::navigation::attach(&mut state, path, view);
            }
            state
        });
        let subscription = cx.subscribe_in(
            &editor,
            window,
            move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.document_changed(id, window, cx);
                    this.markdown_buffer_changed(id, cx);
                    if this.active == Pane::Document(id) {
                        this.find_document_changed(cx);
                    }
                    cx.notify();
                }
                InputEvent::Blur => this.auto_save_on_focus_change(Some(id), window, cx),
                _ => {}
            },
        );
        (editor, subscription)
    }

    /// ⌘N: an empty Untitled-N buffer; saving it asks where.
    pub(super) fn new_untitled(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocumentId {
        let id = DocumentId::allocate();
        let path = save::untitled_name(
            self.owners
                .borrow()
                .values()
                .filter(|owner| owner.path.is_relative())
                .map(|owner| owner.path.clone()),
        );
        let indent = indent::language_default(&path);
        let (editor, subscription) =
            self.document_editor(id, &path, String::new(), indent, window, cx);
        self.documents
            .push(Document::new(id, path.clone(), editor, subscription));
        self.owners.borrow_mut().insert(
            id,
            DocumentOwner {
                path,
                view: cx.weak_entity(),
                window: window.window_handle(),
            },
        );
        self.select_pane(Pane::Document(id), window, cx);
        id
    }

    /// ⌘W: closes the active tab (asking first when it has unsaved edits); with no tab
    /// open, the window.
    pub(super) fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active {
            Pane::Document(id) => self.close_document(id, window, cx),
            Pane::Diff => self.close_preview(window, cx),
            Pane::Graph => self.close_graph(window, cx),
            Pane::Combined => self.close_combined(window, cx),
            Pane::Large => self.close_large(window, cx),
            Pane::Image(id) => self.close_image(id, window, cx),
            Pane::SavedDiff(id) => self.close_saved_diff(id, window, cx),
            Pane::Settings => self.close_settings(window, cx),
            Pane::Welcome => self.close_window_after_confirm(window, cx),
        }
    }

    /// ⌘S on the active tab.
    pub(super) fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document_id() {
            self.save_document(id, false, window, cx).detach();
        }
    }

    /// ⇧⌘S on the active tab.
    pub(super) fn save_active_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document_id() {
            self.save_as(id, window, cx).detach();
        }
    }

    /// ⌥⌘S: every edited buffer of this window, one after another. Resolves to whether all
    /// were saved.
    pub(super) fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let ids: Vec<DocumentId> = self
            .documents
            .iter()
            .filter(|doc| doc.dirty)
            .map(|doc| doc.id)
            .collect();
        self.save_each(ids, window, cx)
    }

    fn save_each(
        &mut self,
        ids: Vec<DocumentId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        cx.spawn_in(window, async move |this, cx| {
            let mut all = true;
            for id in ids {
                let Ok(task) = this.update_in(cx, |this, window, cx| {
                    this.save_document(id, false, window, cx)
                }) else {
                    return false;
                };
                all &= task.await;
            }
            all
        })
    }

    /// Writes one buffer. `overwrite` skips the check for changes on disk (覆盖). Resolves
    /// to whether the buffer was saved.
    pub(super) fn save_document(
        &mut self,
        id: DocumentId,
        overwrite: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        self.save_document_inner(id, overwrite, false, window, cx)
    }

    /// The write itself. `auto_save` travels with this request through the wait for another
    /// save, so its own result — not whichever save happened to finish first — decides
    /// whether a failure may take the keyboard.
    fn save_document_inner(
        &mut self,
        id: DocumentId,
        overwrite: bool,
        auto_save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(doc) = self.document(id) else {
            return Task::ready(false);
        };
        if doc.encoding.is_some() {
            self.message = "编码只读视图不能保存，请在外部工具中转换编码后重新打开".into();
            cx.notify();
            return Task::ready(false);
        }
        if doc.saving || super::explorer_ops::file_is_moving(&doc.path, cx) {
            // A save or move is in flight: wait, then save at the current path.
            // Quitting with 保存 must not fail just because the two met.
            return cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(20))
                        .await;
                    match this.update(cx, |this, cx| {
                        this.document(id).map(|doc| {
                            (
                                doc.saving || super::explorer_ops::file_is_moving(&doc.path, cx),
                                doc.dirty,
                            )
                        })
                    }) {
                        Ok(Some((true, _))) => {}
                        Ok(Some((false, false))) => return true,
                        Ok(Some((false, true))) => break,
                        _ => return false,
                    }
                }
                match this.update_in(cx, |this, window, cx| {
                    this.save_document_inner(id, overwrite, auto_save, window, cx)
                }) {
                    Ok(task) => task.await,
                    Err(_) => false,
                }
            });
        }
        if doc.untitled {
            return self.save_as(id, window, cx);
        }
        let text = doc.editor.read(cx).text().to_string();
        let bytes = save::encode(&text, doc.crlf, doc.bom);
        let expected = if overwrite { None } else { doc.disk };
        let path = doc.path.clone();
        let version = doc.version;
        if let Some(doc) = self.document_mut(id) {
            doc.saving = true;
        }
        let target = path.clone();
        let work =
            cx.background_spawn(async move { save::write(&target, &bytes, expected.as_ref()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let next = this.update_in(cx, |this, window, cx| {
                if let Some(doc) = this.document_mut(id) {
                    doc.saving = false;
                }
                let next = match result {
                    Ok(state) => {
                        let saved = this.saved(id, &path, state, version, window, cx);
                        if saved {
                            this.apply_saved_settings(id, auto_save, window, cx);
                        }
                        Task::ready(saved)
                    }
                    Err(error) => this.save_failed(id, error, auto_save, window, cx),
                };
                this.recheck_after_save(id, window, cx);
                next
            });
            match next {
                Ok(task) => task.await,
                Err(_) => false,
            }
        })
    }

    fn saved(
        &mut self,
        id: DocumentId,
        path: &Path,
        state: DiskState,
        version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(doc) = self.document_mut(id) else {
            return false;
        };
        if doc.path != path {
            doc.dirty = true;
            self.message = "保存期间文件路径已改变，已保留当前修改，请重新保存".into();
            cx.notify();
            return false;
        }
        let was_deleted = self.document(id).is_some_and(|doc| doc.deleted);
        if let Some(doc) = self.document_mut(id) {
            doc.disk = Some(state);
            doc.banner = None;
            doc.deleted = false;
            // Edits made while the write was running keep the tab edited.
            doc.dirty = doc.version != version;
            if !doc.dirty {
                doc.settings_completion_version = None;
            }
        }
        if self.document(id).is_some_and(|doc| !doc.dirty) {
            self.forget_snapshot(id, cx);
        }
        eprintln!("event=document_saved bytes={}", state.stamp.len);
        self.message = format!(
            "已保存 {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        // Git status of the repository that holds the file; a new file also needs its folder
        // listed again (the watcher does both too, but not for files outside the workspace).
        let repos: HashSet<_> = self
            .groups
            .iter()
            .filter(|group| path.starts_with(&group.repo.worktree))
            .map(|group| group.repo.id.clone())
            .collect();
        if !repos.is_empty() {
            self.refresh_repos(Some(repos), false, window, cx);
        }
        if was_deleted && let Some(parent) = path.parent() {
            self.relist_folder(parent.to_path_buf(), window, cx);
        }
        self.schedule_blame(cx);
        cx.notify();
        true
    }

    fn save_failed(
        &mut self,
        id: DocumentId,
        error: SaveError,
        auto_save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(doc) = self.document(id) else {
            return Task::ready(false);
        };
        let name = doc.name();
        let path = doc.path.clone();
        match error {
            // Auto-save never interrupts typing with a native prompt: it leaves the reason
            // in the status bar, and the next save by hand asks again.
            SaveError::Conflict if auto_save => {
                self.report_save_failure(
                    format!("无法保存「{name}」"),
                    format!(
                        "文件：{}\n\n文件已在磁盘上更改；下次手动保存时会再次确认。",
                        path.display()
                    ),
                    false,
                    window,
                    cx,
                );
                Task::ready(false)
            }
            SaveError::ReadOnly(why) if auto_save => {
                self.report_save_failure(
                    format!("无法保存「{name}」"),
                    format!(
                        "文件：{}\n\n{why}。下次手动保存时可以另存为。",
                        path.display()
                    ),
                    false,
                    window,
                    cx,
                );
                Task::ready(false)
            }
            SaveError::Conflict => {
                let answer = window.prompt(
                    PromptLevel::Warning,
                    "文件已在磁盘上更改",
                    Some(&format!("「{name}」已被其他程序修改。")),
                    // Both 覆盖 and 重新加载 lose work, so neither sits on Return.
                    &crate::workbench::prompt_buttons(&[
                        "取消",
                        "覆盖",
                        "重新加载（丢弃我的修改）",
                        "比较",
                    ]),
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    let choice = answer.await.ok();
                    let next = this.update_in(cx, |this, window, cx| match choice {
                        Some(1) => Some(this.save_document(id, true, window, cx)),
                        Some(2) => {
                            this.reload_from_disk(id, window, cx);
                            None
                        }
                        Some(3) => {
                            this.compare_with_disk(id, window, cx);
                            None
                        }
                        _ => None,
                    });
                    match next {
                        Ok(Some(task)) => task.await,
                        _ => false,
                    }
                })
            }
            SaveError::ReadOnly(why) => {
                let answer = window.prompt(
                    PromptLevel::Warning,
                    &format!("无法保存「{name}」"),
                    Some(&format!("{why}。可以另存为其他文件。")),
                    &crate::workbench::prompt_buttons(&["另存为…", "取消"]),
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    if answer.await != Ok(0) {
                        return false;
                    }
                    match this.update_in(cx, |this, window, cx| this.save_as(id, window, cx)) {
                        Ok(task) => task.await,
                        Err(_) => false,
                    }
                })
            }
            SaveError::Io(error) => {
                self.report_save_failure(
                    format!("无法保存「{name}」"),
                    format!("文件：{}\n\n{error}", path.display()),
                    !auto_save,
                    window,
                    cx,
                );
                Task::ready(false)
            }
        }
    }

    /// ⇧⌘S (and saving an untitled buffer): asks for a path with the system panel.
    pub(super) fn save_as(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(doc) = self.document(id) else {
            return Task::ready(false);
        };
        if doc.encoding.is_some() {
            self.message = "编码只读视图不能另存为，请在外部工具中转换编码后重新打开".into();
            cx.notify();
            return Task::ready(false);
        }
        let directory = doc
            .path
            .parent()
            .filter(|dir| dir.is_absolute())
            .map(Path::to_path_buf)
            .or_else(|| self.root.clone())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        let name = doc.name();
        let chosen = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.message = format!("无法打开保存面板：{error}");
                        cx.notify();
                    });
                    return false;
                }
                _ => return false,
            };
            let Ok(task) =
                this.update_in(cx, |this, window, cx| this.write_as(id, path, window, cx))
            else {
                return false;
            };
            task.await
        })
    }

    /// Refreshes state derived from a buffer's path without replacing its editor or undo history.
    pub(super) fn document_path_changed(&mut self, id: DocumentId, cx: &mut Context<Self>) {
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        let path = doc.path.clone();
        let (language, name) = language_for(&path);
        doc.language = name;
        let editor = doc.editor.clone();
        let view = cx.weak_entity();
        editor.update(cx, |state, cx| {
            state.set_highlighter(language, cx);
            super::navigation::attach(state, &path, view);
        });
        if let Some(owner) = self.owners.borrow_mut().get_mut(&id) {
            owner.path = path;
        }
        self.recent_file_path_changed(id);
        self.markdown_path_changed(id, language, cx);
        self.markdown_refresh(id, cx);
        self.schedule_blame(cx);
    }

    /// Writes the buffer to a new `path` and makes the tab that file.
    pub(super) fn write_as(
        &mut self,
        id: DocumentId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(doc) = self.document(id) else {
            return Task::ready(false);
        };
        if doc.encoding.is_some() {
            self.message = "编码只读视图不能保存，请在外部工具中转换编码后重新打开".into();
            cx.notify();
            return Task::ready(false);
        }
        if doc.saving || super::explorer_ops::file_is_moving(&doc.path, cx) {
            return cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(20))
                        .await;
                    match this.update(cx, |this, cx| {
                        this.document(id).map(|doc| {
                            doc.saving || super::explorer_ops::file_is_moving(&doc.path, cx)
                        })
                    }) {
                        Ok(Some(true)) => {}
                        Ok(Some(false)) => break,
                        _ => return false,
                    }
                }
                match this.update_in(cx, |this, window, cx| this.write_as(id, path, window, cx)) {
                    Ok(task) => task.await,
                    Err(_) => false,
                }
            });
        }
        let text = doc.editor.read(cx).text().to_string();
        let bytes = save::encode(&text, doc.crlf, doc.bom);
        let version = doc.version;
        let indent_version = doc.indent_version;
        let root = self.root.clone();
        self.document_mut(id).unwrap().saving = true;
        let resolve = cx.background_spawn(async move { canonical_save_target(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let resolved = resolve.await;
            let reservation = this.update_in(cx, |this, window, cx| {
                let attempt = (|| {
                    this.document(id).ok_or_else(|| "标签已关闭".to_string())?;
                    let (path, identity) = resolved.map_err(|error| error.to_string())?;
                    if super::explorer_ops::file_is_moving(&path, cx) {
                        return Err("目标文件正在移动，请稍后重试".into());
                    }
                    let same_file = |doc: &Document| {
                        doc.path == path
                            || identity.is_some_and(|identity| {
                                doc.disk
                                    .is_some_and(|disk| disk.stamp.identity() == identity)
                            })
                    };
                    let in_this_window = this
                        .documents
                        .iter()
                        .any(|doc| doc.id != id && same_file(doc));
                    let in_other_window = this
                        .owners
                        .borrow()
                        .iter()
                        .filter(|(_, owner)| owner.view.entity_id() != cx.entity_id())
                        .any(|(id, owner)| {
                            owner.path == path
                                || owner.view.upgrade().is_some_and(|view| {
                                    view.read(cx).document(*id).is_some_and(same_file)
                                })
                        });
                    if in_this_window || in_other_window {
                        return Err(format!("「{}」已在其他标签或窗口中打开", path.display()));
                    }
                    let targets = cx.default_global::<SaveTargets>().0.clone();
                    let mut pending = targets.lock().unwrap();
                    if pending.contains_key(&path)
                        || identity
                            .is_some_and(|id| pending.values().any(|other| *other == Some(id)))
                    {
                        return Err(format!("「{}」正在另存为", path.display()));
                    }
                    pending.insert(path.clone(), identity);
                    drop(pending);
                    Ok(Arc::new(SaveTarget { path, targets }))
                })();
                if let Err(error) = &attempt {
                    if let Some(doc) = this.document_mut(id) {
                        doc.saving = false;
                    }
                    this.report_save_failure(
                        "另存为失败".into(),
                        error.to_string(),
                        true,
                        window,
                        cx,
                    );
                    this.recheck_after_save(id, window, cx);
                    cx.notify();
                }
                attempt
            });
            let Ok(Ok(reservation)) = reservation else {
                return false;
            };
            let path = reservation.path.clone();
            // Keep the reservation until both the writer and the UI completion are done,
            // including when the caller or window disappears while filesystem I/O runs.
            let writer = reservation.clone();
            let work = cx.background_executor().spawn(async move {
                let state = save::write(&writer.path, &bytes, None)?;
                let root = root.filter(|root| writer.path.starts_with(root));
                let indent = indent::resolve(&writer.path, root.as_deref(), &text);
                Ok::<_, save::SaveError>((state, indent))
            });
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                let Some(doc) = this.document_mut(id) else {
                    return false;
                };
                doc.saving = false;
                let saved = match result {
                    Ok((state, indent)) => {
                        let (language, language_name) = language_for(&path);
                        let old_path = this.document(id).unwrap().path.clone();
                        this.pending_tabs.retain(|tab| *tab != path);
                        if old_path != path {
                            this.tab_order.retain(|tab| *tab != path);
                            for tab in &mut this.tab_order {
                                if *tab == old_path {
                                    *tab = path.clone();
                                }
                            }
                        }
                        let mut was_untitled = false;
                        if let Some(doc) = this.document_mut(id) {
                            was_untitled = doc.untitled;
                            doc.path = path.clone();
                            doc.untitled = false;
                            doc.language = language_name;
                        }
                        if this.document(id).is_some_and(|doc| {
                            doc.path == path
                                && doc.version == version
                                && doc.indent_version == indent_version
                        }) {
                            this.set_indent(id, indent, cx);
                        }
                        if was_untitled {
                            this.set_soft_wrap(id, soft_wrap_default(language), window, cx);
                        }
                        this.document_path_changed(id, cx);
                        if this.saved(id, &path, state, version, window, cx) {
                            this.apply_saved_settings(id, false, window, cx);
                        }
                        if this.document(id).is_some_and(|doc| doc.dirty) {
                            this.schedule_snapshot(id, window, cx);
                        }
                        this.remember_tabs(true, window, cx);
                        if let Some(parent) = path.parent() {
                            this.relist_folder(parent.to_path_buf(), window, cx);
                        }
                        true
                    }
                    Err(error) => {
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        this.report_save_failure(
                            format!("无法另存为「{name}」"),
                            format!("文件：{}\n\n{error}", path.display()),
                            true,
                            window,
                            cx,
                        );
                        cx.notify();
                        false
                    }
                };
                this.recheck_after_save(id, window, cx);
                saved
            })
            .unwrap_or(false)
        })
    }

    /// Closing `ids` (a tab, or all tabs of a window when `remove` is false and the window
    /// closes itself): asks about the edited ones and saves on 保存. Resolves to whether the
    /// close may go ahead; with `remove`, the tabs are closed then.
    pub(super) fn confirm_close(
        &mut self,
        ids: Vec<DocumentId>,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if ids
            .iter()
            .all(|id| self.document(*id).is_none_or(|doc| !doc.dirty))
        {
            if remove {
                for id in ids {
                    self.remove_document(id, window, cx);
                }
            }
            return Task::ready(true);
        }
        let ask = self.confirm_close_approval(ids.clone(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(approval) = ask.await else {
                return false;
            };
            this.update_in(cx, |this, window, cx| {
                if ids
                    .iter()
                    .any(|id| this.document(*id).is_some_and(|doc| !approval.allows(doc)))
                {
                    return false;
                }
                if remove {
                    for id in ids {
                        this.remove_document(id, window, cx);
                    }
                }
                true
            })
            .unwrap_or(false)
        })
    }

    pub(super) fn confirm_close_approval(
        &mut self,
        ids: Vec<DocumentId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<CloseApproval>> {
        let dirty: Vec<DocumentId> = ids
            .iter()
            .copied()
            .filter(|id| self.document(*id).is_some_and(|doc| doc.dirty))
            .collect();
        if dirty.is_empty() {
            return Task::ready(Some(CloseApproval::default()));
        }
        let discarded = dirty
            .iter()
            .filter_map(|id| self.document(*id).map(|doc| (*id, doc.version)))
            .collect();
        let names: Vec<String> = dirty
            .iter()
            .filter_map(|id| self.document(*id).map(Document::name))
            .collect();
        if dirty.len() == 1 {
            self.select_pane(Pane::Document(dirty[0]), window, cx);
        }
        let (title, detail, buttons) = if names.len() == 1 {
            (
                format!("要保存对“{}”的更改吗？", names[0]),
                "如果不保存，你的更改将丢失。".to_string(),
                ["保存", "不保存", "取消"],
            )
        } else {
            (
                format!("要保存对以下 {} 个文件的更改吗？", names.len()),
                format!("{}\n\n如果不保存，你的更改将丢失。", names.join("\n")),
                ["全部保存", "全部不保存", "取消"],
            )
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&detail),
            &crate::workbench::prompt_buttons(&buttons),
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = Answer::from_button(answer.await.ok());
            let approval = match answer {
                Answer::Cancel => return None,
                Answer::DontSave => CloseApproval { discarded },
                Answer::Save => {
                    let Ok(task) =
                        this.update_in(cx, |this, window, cx| this.save_each(dirty, window, cx))
                    else {
                        return None;
                    };
                    if !task.await {
                        return None;
                    }
                    CloseApproval::default()
                }
            };
            this.update(cx, |this, _| {
                ids.iter()
                    .all(|id| this.document(*id).is_none_or(|doc| approval.allows(doc)))
            })
            .unwrap_or(false)
            .then_some(approval)
        })
    }

    /// The window's close button / ⌘W on the last tab: ask, then close the window.
    pub(super) fn close_window_after_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing {
            return;
        }
        self.closing = true;
        let ids = self.documents.iter().map(|doc| doc.id).collect();
        let ask = self.confirm_close_approval(ids, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let close = ask.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.closing = false;
                if close
                    .is_some_and(|approval| this.documents.iter().all(|doc| approval.allows(doc)))
                {
                    // Answered: the window closes without asking again, and nothing of it
                    // needs recovering.
                    let ids: Vec<DocumentId> = this.documents.iter().map(|doc| doc.id).collect();
                    for id in ids {
                        this.forget_snapshot(id, cx);
                    }
                    for doc in &mut this.documents {
                        doc.dirty = false;
                    }
                    window.remove_window();
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Replaces a buffer's text as one edit that does not mark it edited, keeping the cursor
    /// where it was (reloads from disk, Search view replaces in unedited files).
    pub(super) fn set_buffer_text(
        &mut self,
        id: DocumentId,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.document(id).map(|doc| doc.editor.clone()) else {
            return;
        };
        let changed = editor.update(cx, |state, cx| {
            let old = state.text().to_string();
            if old == text {
                return false;
            }
            let (start, end, new_end) = replace::changed_span(&old, text);
            let selection = state.selected_range();
            let utf16 = replace::utf16_offset(&old, start)..replace::utf16_offset(&old, end);
            state.replace_text_in_range(Some(utf16), &text[start..new_end], window, cx);
            let keep = |offset: usize| {
                let offset = offset.min(text.len());
                (0..=offset)
                    .rev()
                    .find(|i| text.is_char_boundary(*i))
                    .unwrap_or(0)
            };
            state.set_selected_range(keep(selection.start)..keep(selection.end), cx);
            true
        });
        if changed {
            self.reloading.insert(id);
        }
    }

    /// Looks at the files of open tabs (those in `paths`, or all) and follows changes made by
    /// other programs. Our own saves are not changes: their state is recorded when written.
    pub(super) fn check_disk(
        &mut self,
        paths: Option<&BTreeSet<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.large_check_disk(paths, cx);
        self.refresh_images(paths, window, cx);
        self.refresh_encoded(paths, window, cx);
        let review_paths = paths.map(|paths| paths.iter().cloned().collect::<Vec<_>>());
        self.refresh_review(review_paths.as_deref(), window, cx);
        // A tab being saved is looked at once the save is done.
        for doc in self.documents.iter_mut() {
            if doc.saving && paths.is_none_or(|paths| paths.contains(&doc.path)) {
                doc.recheck = true;
            }
        }
        let jobs: Vec<(DocumentId, PathBuf, DiskState)> = self
            .documents
            .iter()
            .filter(|doc| !doc.untitled && !doc.saving && doc.encoding.is_none())
            .filter(|doc| paths.is_none_or(|paths| paths.contains(&doc.path)))
            .filter_map(|doc| Some((doc.id, doc.path.clone(), doc.disk?)))
            .collect();
        if jobs.is_empty() {
            return;
        }
        let work = cx.background_spawn(async move {
            jobs.into_iter()
                .map(|(id, path, known)| {
                    let result = save::check(&path, &known);
                    (id, path, known, result)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let results = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                for (id, path, known, result) in results {
                    // A save (or another check) finished meanwhile: this answer compares the
                    // disk with a state that is no longer the tab's.
                    let current = this.document(id).is_some_and(|doc| {
                        doc.path == path
                            && doc.disk == Some(known)
                            && !doc.saving
                            && !super::explorer_ops::file_is_moving(&doc.path, cx)
                    });
                    if !current {
                        continue;
                    }
                    match result {
                        Ok(on_disk) => this.on_disk_changed(id, on_disk, window, cx),
                        Err(error) => eprintln!("event=disk_check_failed error={error}"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The file changed on disk while it was being saved: compare it again now.
    pub(super) fn recheck_after_save(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document_mut(id).filter(|doc| doc.recheck) else {
            return;
        };
        doc.recheck = false;
        let paths = BTreeSet::from([doc.path.clone()]);
        self.check_disk(Some(&paths), window, cx);
    }

    fn on_disk_changed(
        &mut self,
        id: DocumentId,
        on_disk: OnDisk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        if doc.saving {
            return;
        }
        let mut snapshot = false;
        let mut forget = false;
        // Back with the very bytes it had (a branch switched away and back): a tab that was
        // not edited meanwhile is clean again.
        if matches!(on_disk, OnDisk::Same | OnDisk::Touched(_)) && doc.deleted {
            doc.deleted = false;
            if doc.unedited_when_deleted == Some(doc.version) {
                doc.dirty = false;
                forget = true;
            }
        }
        match on_disk {
            OnDisk::Same => {}
            OnDisk::Touched(state) => doc.disk = Some(state),
            OnDisk::TooLarge => {
                // Not read into memory; a save will report the conflict.
                self.message = format!(
                    "「{}」在磁盘上已超过 8 MiB，不再跟随磁盘；可以关闭后以只读方式查看",
                    doc.name()
                );
                cx.notify();
            }
            OnDisk::Deleted => {
                if !doc.deleted {
                    doc.deleted = true;
                    doc.unedited_when_deleted = (!doc.dirty).then_some(doc.version);
                    // The buffer is now the only copy: closing it asks first, and it is
                    // snapshotted like an edit.
                    doc.dirty = true;
                    snapshot = true;
                }
            }
            OnDisk::Changed { state, bytes } => {
                if doc.deleted && doc.unedited_when_deleted == Some(doc.version) {
                    doc.dirty = false;
                    doc.snapshot.poke();
                    if let Some(key) = doc.snapshot_on_disk.take() {
                        super::recovery::remove_snapshot(key, cx);
                    }
                }
                doc.deleted = false;
                if doc.dirty
                    && save::encode(&doc.editor.read(cx).text().to_string(), doc.crlf, doc.bom)
                        == bytes
                {
                    // The disk now holds what the buffer has: nothing is unsaved any more.
                    doc.dirty = false;
                    doc.disk = Some(state);
                    doc.banner = None;
                    self.forget_snapshot(id, cx);
                    return;
                }
                if doc.dirty {
                    doc.banner = Some(Banner::Changed(state));
                    return;
                }
                let Some((text, crlf, bom)) = decode(&bytes) else {
                    doc.banner = Some(Banner::Changed(state));
                    return;
                };
                doc.disk = Some(state);
                doc.crlf = crlf;
                doc.bom = bom;
                self.set_buffer_text(id, &text, window, cx);
            }
        }
        if snapshot {
            self.schedule_snapshot(id, window, cx);
        }
        if forget {
            self.forget_snapshot(id, cx);
            cx.notify();
        }
    }

    /// 重新加载: the file on disk replaces the buffer, which is then unedited.
    pub(super) fn reload_from_disk(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document(id) else {
            return;
        };
        if doc.encoding.is_some() {
            let paths = BTreeSet::from([doc.path.clone()]);
            self.refresh_encoded(Some(&paths), window, cx);
            return;
        }
        if doc.saving || super::explorer_ops::file_is_moving(&doc.path, cx) {
            self.message = "文件正在保存或移动，请稍后重新加载".into();
            cx.notify();
            return;
        }
        let (path, version, known) = (doc.path.clone(), doc.version, doc.disk);
        let requested = path.clone();
        let work = cx.background_spawn(async move {
            refuse_too_large(&path)?;
            let bytes = std::fs::read(&path)?;
            let stamp = crate::files::FileStamp::read(&path)?;
            Ok::<_, std::io::Error>((DiskState::of(stamp, &bytes), bytes))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(doc) = this.document(id) else {
                    return;
                };
                if doc.path != requested
                    || doc.version != version
                    || doc.disk != known
                    || doc.saving
                    || super::explorer_ops::file_is_moving(&doc.path, cx)
                {
                    let paths = BTreeSet::from([doc.path.clone()]);
                    this.check_disk(Some(&paths), window, cx);
                    this.message = "重新加载期间内容或路径已改变，已保留修改，请重试".into();
                    cx.notify();
                    return;
                }
                match result.map(|(state, bytes)| (state, decode(&bytes))) {
                    Ok((state, Some((text, crlf, bom)))) => {
                        this.set_buffer_text(id, &text, window, cx);
                        if let Some(doc) = this.document_mut(id) {
                            doc.disk = Some(state);
                            doc.crlf = crlf;
                            doc.bom = bom;
                            doc.dirty = false;
                            doc.banner = None;
                            doc.deleted = false;
                        }
                        this.forget_snapshot(id, cx);
                    }
                    Ok((_, None)) => {
                        this.message = "磁盘上的文件不是 UTF-8 文本，未重新加载".into()
                    }
                    Err(error) => this.message = format!("重新加载失败：{error}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 保留我的: keep the buffer; the next save overwrites the file on disk.
    pub(super) fn keep_mine(&mut self, id: DocumentId, cx: &mut Context<Self>) {
        if let Some(doc) = self.document_mut(id)
            && let Some(Banner::Changed(state)) = doc.banner.take()
        {
            doc.disk = Some(state);
        }
        cx.notify();
    }

    /// 比较: the diff editor with the file on disk on the left and the buffer on the right.
    pub(super) fn compare_with_disk(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document(id) else {
            return;
        };
        let path = doc.path.clone();
        let name = doc.name();
        let mine = doc.editor.read(cx).text().to_string();
        let work = cx.background_spawn({
            let path = path.clone();
            async move {
                refuse_too_large(&path)?;
                let bytes = std::fs::read(&path)?;
                let (disk, ..) =
                    decode(&bytes).ok_or_else(|| std::io::Error::other("不是 UTF-8 文本"))?;
                Ok::<_, std::io::Error>(save::text_patch(&disk, &mine))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(patch) => {
                    let tab = DiffTab {
                        checkpoint: None,
                        label: format!("{name}（磁盘上 ↔ 我的）"),
                        tooltip: format!("{} · 磁盘上的文件 ↔ 未保存的修改", path.display()),
                        path,
                        source: DiffSource::Local(patch.into(), "磁盘版本 → 未保存的修改"),
                    };
                    this.show_diff_tab(tab, window, cx);
                }
                Err(error) => {
                    this.message = format!("无法比较：{error}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The status bar's LF / CRLF: converts the buffer's line breaks (one undoable edit);
    /// the next save writes them.
    pub(super) fn toggle_line_ending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_document_id() else {
            return;
        };
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        if doc.encoding.is_some() {
            return;
        }
        doc.crlf = !doc.crlf;
        let crlf = doc.crlf;
        let editor = doc.editor.clone();
        editor.update(cx, |state, cx| {
            let old = state.text().to_string();
            let new = save::convert_line_endings(&old, crlf);
            if new != old {
                let all = 0..replace::utf16_offset(&old, old.len());
                state.replace_text_in_range(Some(all), &new, window, cx);
            }
        });
        if let Some(doc) = self.document_mut(id) {
            doc.dirty = true;
        }
        cx.notify();
    }

    /// The status bar's indentation menu: changes how this buffer indents, not its text.
    pub(super) fn set_indent(&mut self, id: DocumentId, indent: Indent, cx: &mut Context<Self>) {
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        doc.indent = indent;
        doc.indent_version += 1;
        doc.editor
            .update(cx, |state, cx| state.set_tab_size(tab_size(indent), cx));
        eprintln!(
            "event=indent_changed hard_tabs={} width={}",
            indent.hard_tabs, indent.width
        );
        cx.notify();
    }

    /// ⌥Z: wraps long lines of the active buffer or stops wrapping them (not remembered).
    pub(super) fn toggle_soft_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = self.active_document_id().and_then(|id| self.document(id)) {
            self.set_soft_wrap(doc.id, !doc.soft_wrap, window, cx);
        }
    }

    fn set_soft_wrap(
        &mut self,
        id: DocumentId,
        wrap: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        doc.soft_wrap = wrap;
        doc.editor
            .update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
        eprintln!("event=soft_wrap_changed enabled={wrap}");
        cx.notify();
    }

    fn relist_folder(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.explorer.expanded.contains(&dir) || self.root.as_deref() == Some(dir.as_path()) {
            self.reload_directory(dir, window, cx);
        }
    }

    /// The banner over an edited tab whose file changed on disk.
    pub(super) fn render_disk_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.active_document_id()?;
        let doc = self.document(id)?;
        let colors = theme::colors(cx);
        let recovered = doc.recovered && doc.banner.is_none() && !doc.deleted;
        let (text, actions): (&str, bool) = if doc.banner.is_some() {
            ("磁盘上的文件已更改。", true)
        } else if doc.deleted {
            ("磁盘上的文件已删除。保存会重新创建它。", false)
        } else if recovered {
            ("已恢复上次异常退出前未保存的修改。", false)
        } else {
            return None;
        };
        let can_discard = recovered && !doc.untitled;
        let button =
            |id: &'static str, label: &'static str| Button::new(id).xsmall().ghost().label(label);
        Some(
            h_flex()
                .id("disk-banner")
                .w_full()
                .h(theme::BANNER_HEIGHT)
                .px_3()
                .gap_2()
                .flex_shrink_0()
                .bg(colors.banner)
                .border_b_1()
                .border_color(colors.border)
                .text_size(theme::TEXT_CAPTION)
                .text_color(colors.foreground)
                .child(
                    gpui_kit::component::Icon::new(IconName::TriangleAlert)
                        .text_color(colors.modified),
                )
                .child(div().flex_1().min_w_0().child(text))
                .when(recovered, |banner| {
                    banner
                        .child(button("recovery-keep", "保留").on_click(
                            cx.listener(move |this, _, _, cx| this.keep_recovered(id, cx)),
                        ))
                        .when(can_discard, |banner| {
                            banner.child(
                                button("recovery-discard", "放弃，用磁盘上的版本").on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.reload_from_disk(id, window, cx)
                                    }),
                                ),
                            )
                        })
                })
                .when(actions, |banner| {
                    banner
                        .child(button("disk-reload", "重新加载").on_click(cx.listener(
                            move |this, _, window, cx| this.reload_from_disk(id, window, cx),
                        )))
                        .child(button("disk-compare", "比较").on_click(cx.listener(
                            move |this, _, window, cx| this.compare_with_disk(id, window, cx),
                        )))
                        .child(
                            button("disk-keep", "保留我的").on_click(
                                cx.listener(move |this, _, _, cx| this.keep_mine(id, cx)),
                            ),
                        )
                })
                .into_any_element(),
        )
    }
}

/// Reloading or comparing reads the whole file: not one the editor would not open.
fn refuse_too_large(path: &Path) -> std::io::Result<()> {
    if std::fs::metadata(path)?.len() > crate::files::MAX_FILE_BYTES as u64 {
        return Err(std::io::Error::other("磁盘上的文件超过 8 MiB，未读取"));
    }
    Ok(())
}

impl Document {
    /// A document whose text came from somewhere else than a file (an untitled buffer).
    pub(super) fn new(
        id: DocumentId,
        path: PathBuf,
        editor: Entity<EditorState>,
        subscription: Subscription,
    ) -> Self {
        let (language_id, language) = language_for(&path);
        let indent = indent::language_default(&path);
        Self {
            id,
            path,
            editor,
            dirty: false,
            readonly: false,
            encoding: None,
            encoding_generation: 0,
            bytes: 0,
            language,
            crlf: false,
            bom: false,
            indent,
            indent_version: 0,
            soft_wrap: soft_wrap_default(language_id),
            disk: None,
            untitled: true,
            version: 0,
            saving: false,
            recheck: false,
            deleted: false,
            unedited_when_deleted: None,
            banner: None,
            auto_save: Default::default(),
            auto_save_task: None,
            settings_completion_version: None,
            untitled_key: None,
            snapshot: Default::default(),
            snapshot_task: None,
            snapshot_on_disk: None,
            recovered: false,
            markdown: None,
            conflicts: Default::default(),
            _subscription: subscription,
        }
    }

    pub(super) fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

/// Prose wraps by default, code does not.
pub(super) fn soft_wrap_default(language: &str) -> bool {
    matches!(language, "markdown" | "plain")
}

fn tab_size(indent: Indent) -> TabSize {
    TabSize {
        tab_size: indent.width,
        hard_tabs: indent.hard_tabs,
    }
}

/// File bytes as buffer text: the byte order mark is taken off (and remembered), the line
/// ending style is detected from the first line break.
fn decode(bytes: &[u8]) -> Option<(String, bool, bool)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let bom = text.starts_with('\u{feff}');
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Some((text.to_string(), replace::eol_of(text) == "\r\n", bom))
}
