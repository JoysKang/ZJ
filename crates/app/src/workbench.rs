use crate::files::{self, Entry, PathIndex};
use crate::theme;
use gpui_kit::{
    base::TestSupportExt,
    component::{
        input::{EditorState, InputEvent, InputState, TextareaState},
        resizable::{
            ResizablePanelEvent, ResizableState, h_resizable, resizable_panel, v_resizable,
        },
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use workspace_editor_core::{DocumentId, RepoId, Repository};
use workspace_editor_git::{
    ChangeKind, Commit, DiffSide, Discovery, GitService, Operation, Request, Status,
    WriteOperation, WriteRequest,
};

mod blame;
mod chrome;
mod combined;
mod commands;
mod conflict_bar;
pub use commands::ShowAllCommands;
#[cfg(test)]
#[path = "workbench/commands_ui_tests.rs"]
mod commands_ui_tests;
mod diff_files;
pub use diff_files::key_bindings as diff_file_key_bindings;
mod diff_navigation;
#[cfg(test)]
#[path = "workbench/diff_navigation_ui_tests.rs"]
mod diff_navigation_ui_tests;
mod diff_ops;
pub use diff_ops::{CopyDiff, SelectAllDiff};
mod diff_view;
mod documents;
pub use documents::{
    AutoSaveAfterDelay, AutoSaveOff, AutoSaveOnFocusChange, CloseEditor, NewUntitled,
    OpenDocuments, Quit, Save, SaveAll, SaveAs, ToggleLineEnding, ToggleSoftWrap, quit,
};
mod edit_commands;
pub use edit_commands::{
    CopyLinesDown, CopyLinesUp, MoveLinesDown, MoveLinesUp, SelectNextOccurrence,
    ToggleLineComment, key_bindings as edit_key_bindings,
};
#[cfg(test)]
#[path = "workbench/edit_commands_ui_tests.rs"]
mod edit_commands_ui_tests;
mod editor_area;
#[cfg(test)]
#[path = "workbench/editor_area_ui_tests.rs"]
mod editor_area_ui_tests;
mod explorer_ops;
#[cfg(test)]
#[path = "workbench/explorer_ui_tests.rs"]
mod explorer_ui_tests;
mod find_widget;
#[cfg(test)]
#[path = "workbench/go_to_line_ui_tests.rs"]
mod go_to_line_ui_tests;
mod graph_view;
mod input_area;
mod large_view;
mod layout;
pub use large_view::CopyLargeLines;
mod markdown_preview;
#[cfg(test)]
#[path = "workbench/markdown_ui_tests.rs"]
mod markdown_ui_tests;
mod menu_style;
pub use explorer_ops::key_bindings as explorer_key_bindings;
pub use explorer_ops::{
    CopyFiles, CopyPath, CopyRelativePath, CutFiles, Delete as DeleteFile, FindInFolder, NewFile,
    NewFolder, PasteFiles, Rename as RenameFile, RevealInFinder, SelectAllFiles,
};
pub use find_widget::{
    FindInFile, FindNext, FindPrevious, FindReplace, ReplaceAll, ReplaceOne, ToggleFindCase,
    ToggleFindInSelection, ToggleFindRegex, ToggleFindWord, TogglePreserveCase,
};
pub use markdown_preview::ToggleMarkdownPreview;
pub use scm::key_bindings as scm_key_bindings;
#[cfg(test)]
#[path = "workbench/auto_save_ui_tests.rs"]
mod auto_save_ui_tests;
mod comparison;
mod encoded_view;
mod feature_actions;
#[cfg(test)]
mod feature_ui_tests;
mod image_view;
pub mod navigation;
#[cfg(test)]
#[path = "workbench/navigation_ui_tests.rs"]
mod navigation_ui_tests;
mod quick_open;
pub(crate) mod recovery;
#[cfg(test)]
#[path = "workbench/reopen_ui_tests.rs"]
mod reopen_ui_tests;
mod scm;
mod scm_actions;
mod scm_feedback;
mod tab_interactions;
use feature_actions::*;
mod diff_tabs;
#[cfg(test)]
#[path = "workbench/image_ui_tests.rs"]
mod image_ui_tests;
mod reading_state;
mod scm_tree;
mod search_replace;
mod search_view;
pub use search_view::key_bindings as search_key_bindings;
#[cfg(test)]
#[path = "workbench/restore_ui_tests.rs"]
mod restore_ui_tests;
#[cfg(test)]
#[path = "workbench/session_ui_tests.rs"]
mod session_ui_tests;
mod settings_view;
mod sidebar;
mod switch_hud;
mod tab_menu;
mod terminal_panel;
pub use terminal_panel::{
    KillTerminal, NewTerminal, NextTerminalGroup, NextTerminalPane, PreviousTerminalGroup,
    PreviousTerminalPane, SplitTerminal, ToggleTerminal,
};
#[path = "../../../tools/native_wheel.rs"]
mod native_wheel;
#[cfg(test)]
#[path = "../../../tools/reading_bench.rs"]
mod reading_bench;
#[cfg(test)]
#[path = "workbench/terminal_ui_tests.rs"]
mod terminal_ui_tests;
mod terminal_view;
#[cfg(test)]
#[path = "workbench/test_support.rs"]
pub(crate) mod test_support;
pub use tab_menu::{
    CloseAllEditors, CloseOtherEditors, CopyActivePath, CopyActiveRelativePath, ReopenClosedEditor,
    RevealActiveInExplorer, RevealActiveInFinder,
};
#[cfg(test)]
#[path = "workbench/idle_ui_tests.rs"]
mod idle_ui_tests;
#[cfg(test)]
#[path = "workbench/indent_ui_tests.rs"]
mod indent_ui_tests;
#[cfg(test)]
#[path = "workbench/scrollbar_ui_tests.rs"]
mod scrollbar_ui_tests;
#[cfg(test)]
#[path = "workbench/search_ui_tests.rs"]
mod search_ui_tests;
#[cfg(test)]
#[path = "workbench/settings_ui_tests.rs"]
mod settings_ui_tests;
#[cfg(test)]
#[path = "workbench/soft_wrap_ui_tests.rs"]
mod soft_wrap_ui_tests;
#[cfg(test)]
#[path = "workbench/tab_menu_ui_tests.rs"]
mod tab_menu_ui_tests;
#[cfg(test)]
#[path = "workbench/welcome_ui_tests.rs"]
mod welcome_ui_tests;
mod workspace_refresh;

gpui_kit::actions!(
    workspace,
    [
        NewWindow,
        OpenFile,
        OpenFolder,
        QuickOpenFile,
        ToggleSidebar,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleHiddenFiles,
        FindInFiles,
        FocusSourceControl,
        OpenSettings,
        OpenSettingsFile
    ]
);

#[derive(Clone)]
pub struct DocumentOwner {
    path: PathBuf,
    view: WeakEntity<Workbench>,
    window: AnyWindowHandle,
}
pub type DocumentOwners = Rc<RefCell<HashMap<DocumentId, DocumentOwner>>>;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Sidebar {
    Explorer,
    Search,
    SourceControl,
}

impl Sidebar {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Explorer => "explorer",
            Self::Search => "search",
            Self::SourceControl => "source_control",
        }
    }

    /// The session value, or `None` when this version does not know the view.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "explorer" => Some(Self::Explorer),
            "search" => Some(Self::Search),
            "source_control" => Some(Self::SourceControl),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Pane {
    Welcome,
    Document(DocumentId),
    Image(DocumentId),
    SavedDiff(DocumentId),
    Diff,
    /// The Git Graph tab (one at a time, like the diff preview).
    Graph,
    Combined,
    /// The restricted viewer of a file too large (or not UTF-8) to edit, one at a time.
    Large,
    /// The Settings tab (one at a time): every setting from `settings.json`, changed in place.
    Settings,
}

struct Document {
    id: DocumentId,
    path: PathBuf,
    editor: Entity<EditorState>,
    dirty: bool,
    readonly: bool,
    encoding: Option<&'static str>,
    encoding_generation: u64,
    bytes: usize,
    /// Display name of the language shown in the status bar.
    language: &'static str,
    crlf: bool,
    bom: bool,
    /// Tab key and indent width of this buffer (the status bar can change it).
    indent: crate::indent::Indent,
    /// Indentation changes during Save As must win over its background result.
    indent_version: u64,
    /// Long lines wrap at the editor's width.
    soft_wrap: bool,
    /// The file as last loaded or saved (`None` for untitled buffers).
    disk: Option<crate::save::DiskState>,
    /// Untitled-N: saving asks for a path.
    untitled: bool,
    /// Counts edits, so a save that finishes after more typing keeps the tab edited.
    version: u64,
    saving: bool,
    /// The watcher saw the file change while it was being saved: look again afterwards.
    recheck: bool,
    /// The file was deleted on disk; the buffer is kept (and counts as edited).
    deleted: bool,
    /// The buffer's version when its file was deleted, if it had no edits then: a file that
    /// comes back (a branch switch) reloads silently.
    unedited_when_deleted: Option<u64>,
    /// The file changed on disk while the buffer had edits.
    banner: Option<documents::Banner>,
    auto_save: crate::save::Debounce,
    auto_save_task: Option<Task<()>>,
    /// Automatic settings completion stays unsaved until a user edit or explicit save.
    settings_completion_version: Option<u64>,
    /// The recovery snapshot key of an untitled buffer (made on its first snapshot, or kept
    /// from the snapshot it was restored from).
    untitled_key: Option<String>,
    /// Edits waiting for their recovery snapshot (`recovery::SNAPSHOT_DELAY`).
    snapshot: crate::save::Debounce,
    snapshot_task: Option<Task<()>>,
    /// The key of this buffer's snapshot on disk, if one was written.
    snapshot_on_disk: Option<String>,
    /// Restored from a snapshot at launch: the recovery banner shows until 保留 / a save.
    recovered: bool,
    /// Markdown files: the live preview (`None` for other languages).
    markdown: Option<markdown_preview::MarkdownPreview>,
    conflicts: conflict_bar::ConflictDoc,
    _subscription: Subscription,
}

#[derive(Clone)]
struct DiffTab {
    checkpoint: Option<crate::session::review_progress::ComparisonSource>,
    label: String,
    tooltip: String,
    path: PathBuf,
    source: DiffSource,
}

/// Where a diff tab's patch comes from.
#[derive(Clone)]
enum DiffSource {
    Git(Request),
    /// A full-context patch built locally, with an explicit left-to-right comparison label.
    Local(Arc<str>, &'static str),
    /// Complete read-only historical text, not patch syntax.
    Snapshot(Arc<str>),
}

impl DiffTab {
    /// The Git comparison, if this tab shows one (only those can be staged or reverted).
    fn request(&self) -> Option<&Request> {
        match &self.source {
            DiffSource::Git(request) => Some(request),
            DiffSource::Local(..) | DiffSource::Snapshot(_) => None,
        }
    }
}

struct TreeRow {
    entry: Entry,
    depth: usize,
    /// The inline name field of a new file or folder (`entry.path` is its parent).
    pending: bool,
}

struct Group {
    repo: Repository,
    status: Option<Result<Arc<Status>, String>>,
    expanded: bool,
    /// Collapsed resource groups ("暂存的更改" / "更改"), as in VS Code.
    staged_collapsed: bool,
    changes_collapsed: bool,
    staged_folders_collapsed: HashSet<PathBuf>,
    changes_folders_collapsed: HashSet<PathBuf>,
    commit_input: Entity<TextareaState>,
    _commit_subscription: Subscription,
    write_task: Option<Task<()>>,
    write_pending: bool,
    /// Commits the upstream does not have, loaded with the status (empty when none).
    outgoing: Result<Vec<Commit>, String>,
    outgoing_collapsed: bool,
    remote_error: Option<String>,
}
impl Group {
    /// Hide unchanged repositories unless there are incoming commits or remote-check errors.
    fn clean(&self) -> bool {
        matches!(&self.status, Some(Ok(status)) if status.changes.is_empty() && status.behind == 0)
            && self.remote_error.is_none()
            && !self.write_pending
    }

    /// Commits ahead of the upstream (0 without one).
    fn ahead(&self) -> usize {
        match &self.status {
            Some(Ok(status)) if status.upstream.is_some() => status.ahead,
            _ => 0,
        }
    }
}

/// Unpushed commits listed under a repository; older ones are counted, not listed.
const OUTGOING_LIMIT: usize = 100;

/// Line breaks in file names would break single-line rows; they are shown as ⏎.
const SINGLE_LINE: [char; 2] = ['\n', '\r'];

/// Highlighter language (only grammars compiled into Kit) and status bar display name.
/// Prompt buttons, the first label on the right (and on Return if it keeps that key
/// equivalent), and 取消 marked as the cancel button so Escape answers it; a plain "取消"
/// label is not recognized as one.
pub(crate) fn prompt_buttons(labels: &[impl AsRef<str>]) -> Vec<PromptButton> {
    labels
        .iter()
        .map(|label| match label.as_ref() {
            "取消" => PromptButton::cancel(label.as_ref()),
            _ => PromptButton::new(label.as_ref()),
        })
        .collect()
}

/// Confirmation buttons for an action that cannot be undone, and the index that runs it.
/// 取消 comes first, so it is the right-hand default and the button Space lands on; it also
/// carries Escape. Neither key can run the action: that takes Tab onto the action or a
/// click. macOS otherwise puts the first button on Return, which would make the
/// destructive action the one-key answer to every prompt.
pub(crate) fn destructive_prompt(action: impl Into<String>) -> (Vec<String>, usize) {
    (vec!["取消".to_owned(), action.into()], 1)
}

fn language_for(path: &std::path::Path) -> (&'static str, &'static str) {
    crate::languages::for_path(path)
}

/// Explorer git decoration, VS Code style: colored name plus a letter (files) or dot (folders).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum DecorationKind {
    Untracked,
    Added,
    Modified,
    Deleted,
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Decoration {
    kind: DecorationKind,
    letter: char,
}

/// Unmerged XY codes describe a single conflict. Keep group actions in sync with
/// the rows shown in Source Control and in the repository review.
fn in_change_group(change: &workspace_editor_git::Change, side: DiffSide) -> bool {
    match side {
        DiffSide::Staged => change.kind != ChangeKind::Conflict && change.staged(),
        DiffSide::Worktree => change.kind == ChangeKind::Conflict || change.unstaged(),
    }
}

fn decoration(change: &workspace_editor_git::Change) -> Decoration {
    let code = if change.worktree != b'.' {
        change.worktree
    } else {
        change.index
    };
    let (kind, letter) = match (change.kind, code) {
        (ChangeKind::Conflict, _) => (DecorationKind::Conflict, '!'),
        (ChangeKind::Untracked, _) => (DecorationKind::Untracked, 'U'),
        (_, b'A') => (DecorationKind::Added, 'A'),
        (_, b'D') => (DecorationKind::Deleted, 'D'),
        (ChangeKind::Renamed, _) => (DecorationKind::Modified, 'R'),
        _ => (DecorationKind::Modified, 'M'),
    };
    Decoration { kind, letter }
}

#[derive(Clone)]
enum Row {
    Group(usize),
    /// The repository's commit message box, under its header.
    Commit(usize),
    Heading(usize, DiffSide, usize),
    File(usize, usize, DiffSide, usize),
    Folder(usize, scm_tree::FolderRow, DiffSide),
    /// "未推送的提交" with the push button.
    Outgoing(usize),
    OutgoingCommit(usize, usize),
    /// Under the commits: why they could not be listed, or how many older ones are not.
    OutgoingNote(usize),
}
enum Event {
    Repo(Repository),
    Status(RepoId, Result<Status, String>, Result<Vec<Commit>, String>),
    RemoteChecked(RepoId, Option<String>),
    Issue(String),
    /// A repository added by hand that cannot be opened: shown like an issue, but it says
    /// nothing about discovery, so it does not keep vanished repositories listed.
    ExtraIssue(String),
    Excluded,
    Done,
}

pub struct Workbench {
    focus_handle: FocusHandle,
    sidebar_focus: FocusHandle,
    /// A failed Git write or the repository errors a scan could not read; the dialog owns
    /// the keyboard while it is open. Failures that arrive while it is open wait here, so
    /// two repositories failing at once do not lose the first reason.
    notice: Option<scm_feedback::Notice>,
    queued_notices: VecDeque<scm_feedback::Notice>,
    /// Where the keyboard was before the dialog took it, given back when the last one closes.
    notice_return_focus: Option<FocusHandle>,
    notice_focus: FocusHandle,
    /// Failures of writes the user did not ask for (auto-save). A dialog would take the
    /// keyboard in the middle of typing, so they wait in the status bar until opened.
    deferred_notices: Vec<scm_feedback::Notice>,
    /// Where the keyboard was when the first of those arrived. Opening them happens by
    /// clicking the status bar, so the click's own focus is not where the user was.
    deferred_return_focus: Option<FocusHandle>,
    /// Results of writes that finished while another repository's 「正在…」 line held the
    /// status bar; released together so a slow push cannot hide a commit.
    deferred_results: Vec<String>,
    root: Option<PathBuf>,
    service: GitService,
    groups: Vec<Group>,
    rows: Vec<Row>,
    scm_repo: Option<RepoId>,
    scm_filter_open: bool,
    write_generation: u64,
    /// The generation of the write whose 「正在…」 line the status bar is showing; only that
    /// write may clear it or replace it with its result.
    write_progress: Option<u64>,
    sidebar: Sidebar,
    sidebar_visible: bool,
    /// The width the user last chose; the layout clamps it to leave the editor usable.
    sidebar_width: Pixels,
    sidebar_resize: Entity<ResizableState>,
    window_id: WindowId,
    quick_open: Option<quick_open::QuickOpen>,
    /// 命令面板里最近执行的命令名称，新的在前（只在内存，不持久化）。
    command_history: Vec<&'static str>,
    active: Pane,
    documents: Vec<Document>,
    images: Vec<image_view::ImageTab>,
    image_diff: Option<image_view::ImageComparison>,
    archived_diffs: Vec<diff_tabs::SavedDiff>,
    diff_pinned: bool,
    reading: reading_state::ReadingState,
    /// Most recently activated first; IDs follow Save As and moves without reordering tabs.
    recent_documents: Vec<DocumentId>,
    recent_files: quick_open::RecentFiles,
    tabs: editor_area::Tabs,
    owners: DocumentOwners,
    /// The Explorer: the visible tree, expanded folders, selection and inline rename, and its folder listings.
    explorer: sidebar::Explorer,
    /// Source Control lists only repositories with changes (settings).
    hide_clean_repos: bool,
    /// Search skips .gitignore'd files (settings): a change re-runs the shown results.
    search_excludes: bool,
    /// Source Control rows vary in height (a failed repository status adds a red line
    /// under its header), so they use a measured list instead of `uniform_list`.
    scm_list: ListState,
    /// The file row the Source Control keyboard acts on (↑ / ↓, Return, Space, ⌘⌫).
    scm_selected: Option<scm::ScmSelection>,
    scm_focus: FocusHandle,
    /// The Source Control sidebar's repository filter, and its trimmed, lower-cased text
    /// (`fill_rows` has no `cx`, so it reads this cache instead of the input).
    scm_filter: Entity<InputState>,
    scm_filter_query: String,
    _scm_filter_subscription: Subscription,
    search: search_view::SearchState,
    find: find_widget::FindState,
    /// The Settings tab's inputs; `Some` while the tab is open.
    settings_pane: Option<settings_view::SettingsPane>,
    /// The selection ⌘D made from the word under the cursor: the next ⌘D matches whole words.
    whole_word_selection: Option<(DocumentId, std::ops::Range<usize>)>,
    /// Buffers being reloaded after a replace in the Search view: their next change event
    /// does not mark them edited.
    reloading: std::collections::HashSet<DocumentId>,
    index: Option<Arc<PathIndex>>,
    index_task: Option<Task<()>>,
    index_cancel: Arc<AtomicBool>,
    index_generation: u64,
    file_task: Option<Task<()>>,
    file_generation: u64,
    path_prompt_open: bool,
    closing: bool,
    /// What the window's "edited" mark currently shows.
    window_edited: bool,
    /// Cursor (line, column) of the active editor, 0-based, for the status bar.
    cursor: Option<(u32, u32)>,
    _cursor_observer: Option<Subscription>,
    blame: blame::BlameState,
    /// The diff tab: what it shows, the parsed document, selection and scrolling, and its loading task.
    diff: diff_view::DiffPane,
    /// Go to definition, references and back / forward: the symbol index and the navigation history.
    nav: navigation::NavState,
    /// The Git Graph tab's state (opened from a repository's header).
    graph: Option<graph_view::GitGraph>,
    combined: Option<combined::Combined>,
    review_nav: combined::Navigation,
    large: Option<large_view::LargeView>,
    /// The last tab right-click menu; tab tooltips stay hidden while it has focus.
    tab_menu_focus: Option<FocusHandle>,
    /// ⇧⌘T reopens these, most recent first.
    closed_tabs: tab_menu::ClosedTabs,
    /// Tabs restored from the last session that have not been opened yet: shown in the tab
    /// bar, read only when chosen (开发说明: clean tabs load on demand).
    pending_tabs: Vec<PathBuf>,
    /// The last session's tab order: restored tabs keep their places although only some of
    /// them are open yet. Files opened since follow the restored ones.
    tab_order: Vec<PathBuf>,
    /// The workspace name flashed when coming from another ZJ window.
    switch_hud: switch_hud::SwitchHud,
    terminals: terminal_panel::Terminals,
    generation: u64,
    cancel: Arc<AtomicBool>,
    loading: bool,
    refresh_completed: bool,
    excluded: usize,
    issues: Vec<String>,
    message: String,
    refresh_task: Option<Task<()>>,
    /// File watching: the shared subscription, the debounce task and refreshes waiting for a quiet moment.
    watch: workspace_refresh::WatchState,
    _subscriptions: Vec<Subscription>,
}

impl Drop for Workbench {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.diff.cancel.store(true, Ordering::Relaxed);
        self.index_cancel.store(true, Ordering::Relaxed);
        for document in &self.documents {
            self.owners.borrow_mut().remove(&document.id);
        }
        eprintln!(
            "event=window_closed generation={} groups={}",
            self.generation,
            self.groups.len()
        );
    }
}

impl Workbench {
    pub fn new(
        root: Option<PathBuf>,
        service: GitService,
        owners: DocumentOwners,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        theme::follow_appearance(Some(window), cx);
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            theme::follow_appearance(Some(window), cx);
            // Diff colors and syntax spans are baked into the document; rebuild them.
            if this.diff.tab.is_some() {
                this.load_diff(window, cx);
            }
        });
        // Another window (or this one) changed a setting that changes what is listed.
        let settings =
            cx.observe_global_in::<crate::settings::Settings>(window, |this, window, cx| {
                let hide_clean = cx.global::<crate::settings::Settings>().hide_clean_repos;
                if hide_clean != this.hide_clean_repos {
                    this.hide_clean_repos = hide_clean;
                    this.rebuild_rows();
                    cx.notify();
                }
                let settings = cx.global::<crate::settings::Settings>();
                let show_hidden = settings.show_hidden;
                let hidden_files = settings.hidden_files.clone();
                let diff_inline = settings.diff_inline;
                let search_excludes = settings.search_use_excludes;
                if show_hidden != this.explorer.show_hidden
                    || hidden_files != this.explorer.hidden_files
                {
                    this.explorer.show_hidden = show_hidden;
                    this.explorer.hidden_files = hidden_files;
                    this.reload_tree(window, cx);
                    if !this.search.query.read(cx).value().is_empty() {
                        this.schedule_search(Duration::ZERO, window, cx);
                    }
                    this.update_quick_open(window, cx);
                }
                if search_excludes != this.search_excludes {
                    this.search_excludes = search_excludes;
                    if !this.search.query.read(cx).value().is_empty() {
                        this.schedule_search(Duration::ZERO, window, cx);
                    }
                }
                // The Settings tab may be open here; its textarea follows outside edits.
                this.sync_hidden_rules(window, cx);
                if this.diff.tab.is_some() && this.diff.inline != diff_inline {
                    this.follow_saved_diff_layout(diff_inline, cx);
                }
            });
        if !cx.has_global::<reading_state::ReviewStoreChanged>() {
            cx.set_global(reading_state::ReviewStoreChanged);
        }
        let review_store = cx.observe_global_in::<reading_state::ReviewStoreChanged>(
            window,
            |this, window, cx| {
                this.load_review_progress(window, cx);
            },
        );
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.switch_hud_activation(window, cx);
            this.input_area_activation(window, cx);
            if window.is_window_active() {
                // Files opened from outside the workspace are not watched: look on activation.
                this.cancel_symbol_index_release();
                this.check_disk(None, window, cx);
                if this.root.is_some() {
                    this.refresh_on_activation(window, cx);
                    this.request_remote_check(false, window, cx);
                }
            } else {
                this.auto_save_on_focus_change(None, window, cx);
                this.schedule_symbol_index_release(cx);
            }
        });
        crate::session::remember(window, root.as_deref(), true, cx);
        let frame = cx.observe_window_bounds(window, |this, window, cx| {
            crate::session::remember(window, this.root.as_deref(), false, cx);
        });
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| {
                if this.groups.iter().any(|g| g.write_pending) {
                    this.message = "Git 操作尚未结束，请稍后关闭窗口".into();
                    cx.notify();
                    return false;
                }
                if !this.documents.iter().any(|document| document.dirty) {
                    return true;
                }
                // 「要保存对 X 的更改吗？」, then the window closes itself.
                this.close_window_after_confirm(window, cx);
                false
            })
            .unwrap_or(true)
        });
        let name = root
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("新窗口 {number}"));
        window.set_window_title(&format!("ZJ · {name}"));
        let search = search_view::SearchState::new(window, cx);
        let scm_filter = cx.new(|cx| InputState::new(window, cx).placeholder("筛选仓库"));
        let scm_filter_subscription = cx.subscribe(
            &scm_filter,
            |this: &mut Workbench, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.scm_filter_query = input.read(cx).value().trim().to_lowercase();
                    this.rebuild_rows();
                    cx.notify();
                }
            },
        );
        let find = find_widget::FindState::new(window, cx);
        let sidebar_resize = cx.new(|_| ResizableState::default());
        let sidebar_resize_subscription = cx.subscribe(
            &sidebar_resize,
            |this: &mut Self, state, _: &ResizablePanelEvent, cx| {
                let Some(width) = state.read(cx).sizes().first().copied() else {
                    return;
                };
                if width <= px(0.) {
                    return;
                }
                this.sidebar_width = width;
                this.remember_layout(true, cx);
            },
        );
        let window_id = window.window_handle().window_id();
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            sidebar_focus: cx.focus_handle(),
            notice: None,
            queued_notices: VecDeque::new(),
            notice_return_focus: None,
            notice_focus: cx.focus_handle(),
            deferred_notices: Vec::new(),
            deferred_return_focus: None,
            deferred_results: Vec::new(),
            root,
            service,
            groups: vec![],
            rows: vec![],
            scm_repo: None,
            scm_filter_open: false,
            write_generation: 0,
            write_progress: None,
            sidebar: Sidebar::Explorer,
            sidebar_visible: true,
            sidebar_width: theme::SIDEBAR_WIDTH,
            sidebar_resize,
            window_id,
            quick_open: None,
            command_history: Vec::new(),
            active: Pane::Welcome,
            documents: Vec::new(),
            images: Vec::new(),
            image_diff: None,
            archived_diffs: Vec::new(),
            diff_pinned: false,
            reading: Default::default(),
            recent_documents: Vec::new(),
            recent_files: Default::default(),
            tabs: editor_area::Tabs::default(),
            owners,
            explorer: sidebar::Explorer {
                rows: Vec::new(),
                collapsed: false,
                decorations: HashMap::new(),
                scroll: UniformListScrollHandle::new(),
                show_hidden: cx.global::<crate::settings::Settings>().show_hidden,
                hidden_files: cx
                    .global::<crate::settings::Settings>()
                    .hidden_files
                    .clone(),
                selection: None,
                selected: Default::default(),
                anchor: None,
                focus: cx.focus_handle(),
                edit: None,
                focus_on_open: false,
                reveal_pending: None,
                expanded: HashSet::new(),
                restore_expanded: HashSet::new(),
                tasks: HashMap::new(),
                generation: 0,
                message: String::new(),
            },
            hide_clean_repos: cx.global::<crate::settings::Settings>().hide_clean_repos,
            search_excludes: cx.global::<crate::settings::Settings>().search_use_excludes,
            scm_list: ListState::new(0, ListAlignment::Top, theme::SCM_LIST_OVERDRAW),
            scm_selected: None,
            scm_focus: cx.focus_handle(),
            scm_filter,
            scm_filter_query: String::new(),
            _scm_filter_subscription: scm_filter_subscription,
            search,
            find,
            settings_pane: None,
            reloading: Default::default(),
            whole_word_selection: None,
            index: None,
            index_task: None,
            index_cancel: Arc::new(AtomicBool::new(false)),
            index_generation: 0,
            file_task: None,
            file_generation: 0,
            path_prompt_open: false,
            closing: false,
            window_edited: false,
            cursor: None,
            _cursor_observer: None,
            blame: Default::default(),
            diff: diff_view::DiffPane::new(window, cx),
            nav: navigation::NavState {
                symbols: None,
                symbols_task: None,
                symbols_cancel: Arc::new(AtomicBool::new(false)),
                symbols_requested: false,
                symbols_pending: Default::default(),
                symbols_rebuild: false,
                symbols_release_task: None,
                symbols_release_generation: 0,
                generation: 0,
                targets: (0, Vec::new()),
                back: Vec::new(),
                forward: Vec::new(),
                task: None,
                pending_place: None,
            },
            graph: None,
            combined: None,
            review_nav: Default::default(),
            large: None,
            tab_menu_focus: None,
            closed_tabs: Default::default(),
            pending_tabs: Vec::new(),
            tab_order: Vec::new(),
            switch_hud: Default::default(),
            terminals: Default::default(),
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            loading: false,
            refresh_completed: false,
            excluded: 0,
            issues: vec![],
            message: String::new(),
            refresh_task: None,
            watch: workspace_refresh::WatchState {
                subscription: None,
                task: None,
                error: None,
                debouncing: false,
                refresh_pending: false,
                pending_plan: None,
                ignore_cache: Default::default(),
                remote_pending: false,
                remote_active: false,
                remote_manual: false,
                last_remote_check: None,
            },
            _subscriptions: vec![
                appearance,
                activation,
                settings,
                frame,
                review_store,
                sidebar_resize_subscription,
            ],
        };
        this.load_review_progress(window, cx);
        this.start_watching(window, cx);
        this.refresh_tree(window, cx);
        this.focus_handle.focus(window, cx);
        this.refresh(window, cx);
        // Snapshots an abnormal exit left: first each window takes its folder's, then (one
        // round later, once every window has had its turn) the first takes the rest.
        crate::perf::first_frame(window);
        cx.defer_in(window, |this, window, cx| {
            this.claim_recovery(false, window, cx);
            cx.defer_in(window, |this, window, cx| {
                this.claim_recovery(true, window, cx)
            });
        });
        eprintln!("event=window_opened number={number}");
        this
    }

    fn refresh_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_tree(window, cx);
        if let Some(root) = self.root.clone() {
            self.build_index(root, window, cx);
        }
    }

    /// Lists the root and every expanded folder again, keeping what is expanded. Folders the
    /// user collapsed stay collapsed; only an explicit reveal expands them.
    fn reload_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer.generation += 1;
        self.explorer.tasks.clear();
        self.explorer.restore_expanded = std::mem::take(&mut self.explorer.expanded);
        self.explorer.rows.clear();
        self.explorer.edit = None;
        if let Some(root) = self.root.clone() {
            self.explorer.rows.push(TreeRow {
                entry: Entry {
                    path: root.clone(),
                    directory: true,
                    symlink: false,
                },
                depth: 0,
                pending: false,
            });
            self.load_directory(root, window, cx);
        } else {
            self.explorer.message = "点击顶部“打开文件夹”选择工作区；也可单独打开文件".into();
        }
        cx.notify();
    }

    fn load_directory(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer.expanded.insert(path.clone());
        self.explorer.message = "正在读取目录…".into();
        let generation = self.explorer.generation;
        let directory = path.clone();
        let show_hidden = self.explorer.show_hidden;
        let hidden_files = self.explorer.hidden_files.clone();
        let job =
            cx.background_spawn(
                async move { files::directory(&directory, show_hidden, &hidden_files) },
            );
        let key = path.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.explorer.generation != generation {
                    return;
                }
                this.explorer.tasks.remove(&path);
                if !this.explorer.expanded.contains(&path) {
                    return;
                }
                let Some(index) = this
                    .explorer
                    .rows
                    .iter()
                    .position(|row| row.entry.path == path)
                else {
                    return;
                };
                match result {
                    Ok((entries, _hidden)) => {
                        let restore: Vec<_> = entries
                            .iter()
                            .filter(|entry| {
                                entry.directory
                                    && this.explorer.restore_expanded.remove(&entry.path)
                            })
                            .map(|entry| entry.path.clone())
                            .collect();
                        let depth = this.explorer.rows[index].depth + 1;
                        // A new-entry field opened before the listing arrived stays on top.
                        let at = index
                            + 1
                            + usize::from(
                                this.explorer
                                    .rows
                                    .get(index + 1)
                                    .is_some_and(|row| row.pending),
                            );
                        this.explorer.rows.splice(
                            at..at,
                            entries.into_iter().map(|entry| TreeRow {
                                entry,
                                depth,
                                pending: false,
                            }),
                        );
                        this.explorer.message.clear();
                        this.reveal_tree_entry(window, cx);
                        for path in restore {
                            if !this.explorer.expanded.contains(&path) {
                                this.load_directory(path, window, cx);
                            }
                        }
                    }
                    Err(error) => {
                        this.explorer.expanded.remove(&path);
                        this.explorer.message = format!("{}: {error}", path.display());
                        if this
                            .explorer
                            .reveal_pending
                            .as_ref()
                            .is_some_and(|target| target.starts_with(&path))
                        {
                            this.explorer.reveal_pending = None;
                        }
                    }
                }
                this.flush_workspace_refresh(window, cx);
                cx.notify();
            });
        });
        self.explorer.tasks.insert(key, task);
    }

    fn toggle_directory(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer.reveal_pending = None;
        let path = self.explorer.rows[index].entry.path.clone();
        if self.explorer.expanded.remove(&path) {
            self.explorer
                .restore_expanded
                .retain(|restore| !restore.starts_with(&path));
            let depth = self.explorer.rows[index].depth;
            let end = self
                .explorer
                .rows
                .iter()
                .enumerate()
                .skip(index + 1)
                .find(|(_, row)| row.depth <= depth)
                .map(|(index, _)| index)
                .unwrap_or(self.explorer.rows.len());
            for row in self.explorer.rows.drain(index + 1..end) {
                self.explorer.expanded.remove(&row.entry.path);
                self.explorer.tasks.remove(&row.entry.path);
            }
            self.explorer.tasks.remove(&path);
        } else {
            self.load_directory(path, window, cx);
        }
        self.flush_workspace_refresh(window, cx);
        cx.notify();
    }

    /// Lists an expanded directory again (file watching), keeping expanded subdirectories.
    fn reload_directory(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self
            .explorer
            .rows
            .iter()
            .position(|row| row.entry.path == path)
        else {
            return;
        };
        let depth = self.explorer.rows[index].depth;
        let end = self
            .explorer
            .rows
            .iter()
            .enumerate()
            .skip(index + 1)
            .find(|(_, row)| row.depth <= depth)
            .map(|(index, _)| index)
            .unwrap_or(self.explorer.rows.len());
        let mut pending = None;
        for row in self.explorer.rows.drain(index + 1..end) {
            if row.pending {
                pending = Some(row);
                continue;
            }
            if self.explorer.expanded.remove(&row.entry.path) {
                self.explorer
                    .restore_expanded
                    .insert(row.entry.path.clone());
            }
            self.explorer.tasks.remove(&row.entry.path);
        }
        if let Some(row) = pending {
            self.explorer.rows.insert(index + 1, row);
        }
        self.load_directory(path, window, cx);
    }

    /// Builds the quick-open index in the background; events and manual refresh rebuild it.
    fn build_index(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.index_cancel.store(true, Ordering::Relaxed);
        self.index_cancel = Arc::new(AtomicBool::new(false));
        self.index_generation += 1;
        self.index = None;
        let generation = self.index_generation;
        let cancel = self.index_cancel.clone();
        let service = self.service.clone();
        let job = cx.background_spawn(async move {
            let started = Instant::now();
            let list = |dir: &std::path::Path, cancel: &AtomicBool| service.list_files(dir, cancel);
            let index = PathIndex::build(&root, &cancel, &list);
            eprintln!(
                "event=index_built entries={} incomplete={} heap_kb={} seconds={:.3}",
                index.len(),
                index.incomplete,
                index.heap_bytes() / 1024,
                started.elapsed().as_secs_f64()
            );
            index
        });
        self.index_task = Some(cx.spawn_in(window, async move |this, cx| {
            let index = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.index_generation != generation {
                    return;
                }
                this.index_task = None;
                this.index = Some(Arc::new(index));
                // A rebuilt file list rebuilds the symbol index if navigation has been used.
                if this.nav.symbols_requested {
                    this.build_symbol_index(cx);
                }
                this.resume_search(window, cx);
                this.update_quick_open(window, cx);
                this.flush_workspace_refresh(window, cx);
            });
        }));
    }

    /// Changes the settings for every window and reports a failed write in this one.
    fn change_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut crate::settings::Settings),
    ) {
        let saved = crate::settings::update(cx, change);
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = saved.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.report_failure(
                        "设置未能保存".into(),
                        "更改只在本次运行中生效；重启后会恢复设置文件里的值。",
                        error.to_string(),
                        true,
                        window,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// The settings file in a tab, written first if it does not exist yet. ⌘, now opens the
    /// Settings tab; this stays in the command palette and on that tab. Saving it puts it into
    /// effect (`apply_saved_settings`).
    fn open_settings_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = crate::settings::Settings::path() else {
            self.message = "找不到设置目录（HOME 未设置）".into();
            cx.notify();
            return;
        };
        let current = cx.global::<crate::settings::Settings>().clone();
        let target = path.clone();
        let written = cx.background_spawn(async move {
            if target.exists() {
                Ok(())
            } else {
                current.save_to(&target)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = written.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => this.open_file(path, None, window, cx),
                Err(error) => {
                    this.message = format!("没能创建设置文件：{error}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Expose newly added rules in an old settings buffer through an undoable edit.
    fn complete_settings_file(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document(id).filter(|doc| !doc.readonly) else {
            return;
        };
        let editor = doc.editor.clone();
        let text = editor.read(cx).text().to_string();
        let Some((at, insertion)) = cx
            .global::<crate::settings::Settings>()
            .hidden_files_insertion(&text)
        else {
            return;
        };
        let inserted = editor.update(cx, |input, cx| {
            input.insert_text_at_preserving_selections(at, &insertion, window, cx)
        });
        if inserted {
            if let Some(doc) = self.document_mut(id) {
                doc.settings_completion_version = Some(doc.version + 1);
                doc.auto_save_task = None;
                doc.auto_save.poke();
            }
            self.message = "已补充隐藏规则，保存后生效".into();
        } else {
            self.message = "请先完成输入，再重新打开设置补齐隐藏规则".into();
        }
        cx.notify();
    }

    /// A saved buffer that is the settings file: its text goes into effect in every window,
    /// or the status bar says why not.
    pub(super) fn apply_saved_settings(
        &mut self,
        id: DocumentId,
        auto_save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document(id) else {
            return;
        };
        let is_settings = crate::settings::Settings::path()
            .and_then(|path| std::fs::canonicalize(path).ok())
            .is_some_and(|path| path == doc.path);
        if !is_settings {
            return;
        }
        let text = doc.editor.read(cx).text().to_string();
        match crate::settings::Settings::parse(text.as_bytes()) {
            Ok(settings) => {
                crate::settings::apply(settings, cx);
                self.message = "设置已生效".into();
            }
            Err(error) => self.report_failure(
                "设置文件有误".into(),
                "仍在使用原来的设置；改正这一处后保存即可生效。",
                error.to_string(),
                !auto_save,
                window,
                cx,
            ),
        }
        cx.notify();
    }

    /// Shows or hides configured entries in every window's Explorer and quick open (⌘⇧.).
    fn toggle_hidden_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let show = !self.explorer.show_hidden;
        self.change_settings(window, cx, |settings| settings.show_hidden = show);
        self.message = if show {
            "已显示隐藏文件".into()
        } else {
            "已隐藏设置中匹配的文件和文件夹".into()
        };
        cx.notify();
    }

    /// Editor font size: one pixel per step, `None` resets (⌘= / ⌘- / ⌘0).
    fn zoom(&mut self, step: Option<f32>, window: &mut Window, cx: &mut Context<Self>) {
        use crate::settings::{EDITOR_FONT_DEFAULT, EDITOR_FONT_MAX, EDITOR_FONT_MIN};
        let current = cx.global::<crate::settings::Settings>().editor_font_size;
        let next = step.map_or(EDITOR_FONT_DEFAULT, |step| {
            (current + step).clamp(EDITOR_FONT_MIN, EDITOR_FONT_MAX)
        });
        if next != current {
            self.change_settings(window, cx, |settings| settings.editor_font_size = next);
            self.message = format!("编辑器字号 {next} px");
        }
        cx.notify();
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_hides_sidebar(window) {
            self.restore_review_sidebar(window, cx);
            if self.sidebar_visible {
                return;
            }
        }
        if self.sidebar_visible && self.sidebar_focus.contains_focused(window, cx) {
            self.focus_active_editor(window, cx);
        }
        self.sidebar_visible = !self.sidebar_visible;
        if self.sidebar_visible {
            self.request_remote_check(false, window, cx);
        }
        self.remember_layout(true, cx);
        cx.notify();
    }

    fn active_editor(&self) -> Option<Entity<EditorState>> {
        match self.active {
            Pane::Document(id) => self
                .documents
                .iter()
                .find(|doc| doc.id == id)
                .map(|doc| doc.editor.clone()),
            Pane::Diff => self
                .diff
                .review
                .comparison
                .snapshot
                .clone()
                .or_else(|| self.diff.fallback.clone()),
            Pane::Welcome
            | Pane::Graph
            | Pane::Combined
            | Pane::Large
            | Pane::Settings
            | Pane::Image(_)
            | Pane::SavedDiff(_) => None,
        }
    }

    /// Tracks the active editor's cursor. The editor also notifies on caret blink, so the
    /// workbench only re-renders when the position actually changed.
    fn observe_cursor(&mut self, cx: &mut Context<Self>) {
        let editor = self.active_editor();
        self.cursor = editor.as_ref().map(|editor| {
            let position = editor.read(cx).cursor_position();
            (position.line, position.character)
        });
        self._cursor_observer = editor.map(|editor| {
            cx.observe(&editor, |this: &mut Self, editor, cx| {
                let position = editor.read(cx).cursor_position();
                let cursor = Some((position.line, position.character));
                if this.cursor != cursor {
                    this.cursor = cursor;
                    cx.notify();
                }
                this.schedule_blame(cx);
            })
        });
        self.schedule_blame(cx);
    }

    fn focus_active_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_preview(window, cx) {
            return;
        }
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        } else if self.active == Pane::Combined {
            self.focus_review(window, cx);
        } else if self.active == Pane::Diff {
            self.diff.focus.focus(window, cx);
        } else if self.active == Pane::Large
            && let Some(large) = &self.large
        {
            large.focus.focus(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
    }

    /// A later navigation choice makes an unfinished user open obsolete.
    fn cancel_file_open(&mut self) {
        self.file_generation += 1;
        if self.file_task.take().is_some() && self.message.starts_with("正在打开") {
            self.message.clear();
        }
    }

    /// The user chose a tab: a file still being opened is not wanted any more.
    fn select_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if let Pane::SavedDiff(id) = pane {
            self.activate_saved_diff(id, window, cx);
            return;
        }
        self.cancel_file_open();
        self.show_pane(pane, window, cx);
    }

    /// Shows a tab without cancelling an open the user asked for (a file another request
    /// opened in the background).
    fn show_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if let Pane::Document(previous) = self.active
            && pane != self.active
        {
            self.auto_save_on_focus_change(Some(previous), window, cx);
        }
        if pane != Pane::Combined {
            self.pause_combined();
        }
        // Returning via a tab also selects its repository for the shared composer.
        if self.active != pane {
            let repo = match pane {
                Pane::Combined => self.combined.as_ref().map(|r| &r.repo.id),
                Pane::Diff => self
                    .diff
                    .tab
                    .as_ref()
                    .and_then(DiffTab::request)
                    .map(|r| &r.repo.id),
                _ => None,
            };
            if let Some(id) = repo
                && self.group_of(id).is_some_and(|g| self.scm_group_visible(g))
            {
                self.scm_repo = Some(id.clone());
            }
        }
        self.active = pane;
        self.install_preview_tab(pane, window, cx);
        if let Pane::Image(id) = pane
            && let Some(image) = self.images.iter().find(|image| image.id == id)
        {
            self.recent_files.activate(id, image.path.clone());
        }
        self.tabs.reveal_selection();
        if let Pane::Document(id) = pane {
            self.recent_documents.retain(|recent| *recent != id);
            self.recent_documents.insert(0, id);
            self.remember_recent_file(id);
        }
        self.clear_tree_selection_for(pane);
        self.find_update(false, cx);
        if std::mem::take(&mut self.explorer.focus_on_open) {
            self.explorer.focus.focus(window, cx);
        } else {
            self.focus_active_editor(window, cx);
        }
        self.observe_cursor(cx);
        self.remember_tabs(false, window, cx);
        cx.notify();
    }

    fn reveal_tree_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.explorer.reveal_pending.clone() else {
            return;
        };
        let Some(root) = self.root.clone() else {
            return;
        };
        let Ok(relative) = path.strip_prefix(&root) else {
            return;
        };
        let mut parent = root;
        for component in relative.components() {
            if !self
                .explorer
                .rows
                .iter()
                .any(|row| row.entry.path == parent)
            {
                return;
            }
            if !self.explorer.expanded.contains(&parent) {
                self.load_directory(parent, window, cx);
                return;
            }
            parent.push(component.as_os_str());
        }
        if let Some(index) = self
            .explorer
            .rows
            .iter()
            .position(|row| row.entry.path == path)
        {
            if self.explorer.rows[index].entry.directory && !self.explorer.expanded.contains(&path)
            {
                self.load_directory(path, window, cx);
            }
            self.explorer
                .scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
            self.explorer.reveal_pending = None;
        }
    }

    fn open_directory(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.is_none() {
            window.set_window_title(&format!("ZJ · {}", path.display()));
            self.root = Some(path.clone());
            crate::session::remember(window, self.root.as_deref(), true, cx);
            self.load_review_progress(window, cx);
            self.start_watching(window, cx);
            self.refresh_tree(window, cx);
            self.refresh(window, cx);
            self.show_directory(path, window, cx);
        } else if let Err(error) = crate::open_workspace(
            Some(path),
            self.service.clone(),
            self.owners.clone(),
            cx.windows().len(),
            None,
            Default::default(),
            cx,
        ) {
            self.message = format!("无法打开工作区：{error}");
            cx.notify();
        }
    }

    fn show_directory(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = Sidebar::Explorer;
        self.sidebar_visible = true;
        self.remember_layout(true, cx);
        if !self.explorer.show_hidden
            && self
                .root
                .as_ref()
                .and_then(|root| path.strip_prefix(root).ok())
                .is_some_and(|relative| self.explorer.hidden_files.path_hidden(relative))
        {
            self.explorer.show_hidden = true;
            self.refresh_tree(window, cx);
        }
        self.select_tree_path(path.clone(), window, cx);
        self.explorer.reveal_pending = Some(path);
        self.reveal_tree_entry(window, cx);
    }

    fn new_window(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = crate::open_workspace(
            None,
            self.service.clone(),
            self.owners.clone(),
            cx.windows().len(),
            None,
            Default::default(),
            cx,
        ) {
            self.message = format!("无法新建窗口：{error}");
            cx.notify();
        }
    }

    fn choose_path(&mut self, directory: bool, window: &mut Window, cx: &mut Context<Self>) {
        if directory && self.groups.iter().any(|g| g.write_pending) {
            self.message = "Git 操作尚未结束，请稍后切换工作区".into();
            cx.notify();
            return;
        }
        if self.path_prompt_open {
            return;
        }
        self.path_prompt_open = true;
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: Some(
                if directory {
                    "打开文件夹"
                } else {
                    "打开文件"
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selected = match answer.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let selected = if directory {
                match selected {
                    Ok(Some(path)) => {
                        cx.background_spawn(async move {
                            let path = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
                            if !path.is_dir() {
                                return Err("所选路径不是目录".into());
                            }
                            Ok(Some(path))
                        })
                        .await
                    }
                    result => result,
                }
            } else {
                selected
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.path_prompt_open = false;
                match selected {
                    Ok(Some(path)) if directory => {
                        this.open_directory(path, window, cx);
                    }
                    Ok(Some(path)) => this.open_file(path, None, window, cx),
                    Ok(None) => {}
                    Err(error) => this.message = format!("选择失败：{error}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_file(
        &mut self,
        path: PathBuf,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::image_file::supported(&path) {
            self.open_image(path, root, window, cx);
            return;
        }
        self.open_text_file(path, root, window, cx);
    }

    fn open_text_file(
        &mut self,
        path: PathBuf,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_text_file_at(path, root, None, window, cx);
    }

    fn open_text_file_at(
        &mut self,
        path: PathBuf,
        root: Option<PathBuf>,
        location: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_generation += 1;
        let generation = self.file_generation;
        let complete_settings = crate::settings::Settings::path().is_some_and(|p| p == path);
        self.message = format!("正在打开 {}", path.display());
        let requested = path.clone();
        let job = cx.background_spawn(async move {
            let loaded = files::text_file(root.as_deref(), &path)?;
            let root = root.and_then(|root| std::fs::canonicalize(root).ok());
            let indent = crate::indent::resolve(&loaded.path, root.as_deref(), &loaded.text);
            Ok::<_, std::io::Error>((loaded, indent))
        });
        self.file_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.file_generation != generation {
                    return;
                }
                let (loaded, indent) = match result {
                    Ok(loaded) => loaded,
                    Err(error) if let Some(reason) = files::Restricted::of(&error) => {
                        this.open_large(requested, reason, window, cx);
                        if let Some((line, _)) = location {
                            this.large_go_to(line as usize, cx);
                        }
                        return;
                    }
                    Err(error) => {
                        this.message = format!("打开失败：{error}");
                        cx.notify();
                        return;
                    }
                };
                let destination = location.map(|place| (loaded.path.clone(), place));
                if this
                    .install_loaded(loaded, indent, complete_settings, window, cx)
                    .is_some()
                {
                    this.apply_pending_place(window, cx);
                }
                if let Some((path, (line, column))) = destination
                    && let Pane::Document(id) = this.active
                    && this.document(id).is_some_and(|doc| doc.path == path)
                {
                    this.go_to_line(line, column, window, cx);
                }
            });
        }));
        cx.notify();
    }

    /// Opens `path` without the newest-request-wins rule of `open_file` (restoring several
    /// tabs at launch must not cancel each other), then runs `then` with the new tab.
    fn open_in_background(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<DocumentId, String>, &mut Window, &mut Context<Self>)
        + 'static,
    ) {
        if crate::image_file::supported(&path) {
            let root = self.root_for(&path);
            self.read_image(path, root, None, window, cx, then).detach();
            return;
        }
        let workspace = self.root.clone();
        let requested = path.clone();
        let job = cx.background_spawn(async move {
            // These paths were named explicitly (command line, snapshot, last session): a file
            // outside the folder is read like a file-picker choice, inside it through the
            // folder's confined walk.
            let inside = workspace.as_ref().is_some_and(|root| {
                std::fs::canonicalize(&path).is_ok_and(|path| path.starts_with(root))
            });
            let root = workspace.filter(|_| inside);
            let loaded = files::text_file(root.as_deref(), &path)?;
            let root = root.and_then(|root| std::fs::canonicalize(root).ok());
            let indent = crate::indent::resolve(&loaded.path, root.as_deref(), &loaded.text);
            Ok::<_, std::io::Error>((loaded, indent))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let opened = match result {
                    Ok((loaded, indent)) => {
                        let path = loaded.path.clone();
                        let identity = loaded.identity;
                        // Opened meanwhile (a restored tab and a crash snapshot of the same
                        // file at launch): the callers want that tab.
                        this.install_loaded(loaded, indent, false, window, cx)
                            .or_else(|| {
                                this.documents
                                    .iter()
                                    .find(|doc| {
                                        doc.path == path
                                            || doc.disk.is_some_and(|disk| {
                                                disk.stamp.identity() == identity
                                            })
                                    })
                                    .map(|doc| doc.id)
                            })
                            .ok_or_else(|| "已达到打开文件的上限".to_string())
                    }
                    // Not editable: shown in the viewer, and the caller still hears why.
                    Err(error) if let Some(reason) = files::Restricted::of(&error) => {
                        this.open_large(requested, reason, window, cx);
                        Err(format!("{error}，已以只读方式打开"))
                    }
                    Err(error) => Err(error.to_string()),
                };
                then(this, opened, window, cx);
            });
        })
        .detach();
    }

    /// Reopens the last session's tabs: the active one now, the others when chosen.
    pub(crate) fn restore_tabs(
        &mut self,
        tabs: Vec<PathBuf>,
        active: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_order = tabs.clone();
        self.pending_tabs = tabs
            .into_iter()
            .filter(|tab| Some(tab) != active.as_ref())
            .collect();
        if let Some(active) = active {
            self.open_in_background(active, window, cx, |this, opened, _, cx| {
                if let Err(error) = opened {
                    this.message = format!("没能重新打开上次的标签：{error}");
                    cx.notify();
                }
            });
        }
        cx.notify();
    }

    pub(crate) fn open_target(
        &mut self,
        target: crate::cli::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::cli::Target;
        match target {
            Target::File(path) => self.open_now(path, window, cx),
            Target::Location(path, line, column) => {
                let root = self.root_for(&path);
                self.open_text_file_at(path, root, Some((line - 1, column - 1)), window, cx);
            }
            Target::Diff(left, right) => {
                self.select_for_comparison(left, cx);
                self.compare_with_selected(right, window, cx);
            }
        }
    }

    /// A file from the command line: opened now.
    pub(crate) fn open_now(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_in_background(path, window, cx, |this, opened, _, cx| {
            if let Err(error) = opened {
                this.message = format!("没能打开命令行中的文件：{error}");
                cx.notify();
            }
        });
    }

    /// A restored tab that was not open yet was chosen: read it now.
    pub(super) fn open_pending_tab(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.root_for(&path);
        self.open_file(path, root, window, cx);
    }

    /// The folder to read `path` through: the workspace when the file is in it; none for a
    /// file opened from elsewhere (⌘O, the command line), which is read like a picked file.
    pub(super) fn root_for(&self, path: &std::path::Path) -> Option<PathBuf> {
        self.root.clone().filter(|root| path.starts_with(root))
    }

    /// × on a restored tab that was never opened.
    pub(super) fn drop_pending_tab(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_pending_tab(path);
        self.remember_tabs(true, window, cx);
        cx.notify();
    }

    fn remove_pending_tab(&mut self, path: &std::path::Path) {
        if let Some(index) = self.pending_tabs.iter().position(|tab| tab == path) {
            let path = self.pending_tabs.remove(index);
            self.tab_order.retain(|tab| *tab != path);
            self.closed_tabs
                .push(tab_menu::ClosedTab { path, offset: 0 });
        }
    }

    /// Where a file's tab sits among the restored ones; files opened since come last.
    pub(super) fn tab_rank(&self, path: &std::path::Path) -> usize {
        self.tab_order
            .iter()
            .position(|tab| tab == path)
            .unwrap_or(usize::MAX)
    }

    /// Records the sidebar's width, visibility and view for the next launch.
    fn remember_layout(&self, persist: bool, cx: &mut App) {
        crate::session::remember_layout(
            self.window_id,
            crate::session::SidebarLayout {
                width: Some(f32::from(self.sidebar_width)),
                visible: Some(self.sidebar_visible),
                view: Some(self.sidebar.as_str().to_string()),
            },
            persist,
            cx,
        );
    }

    /// Applies the sidebar from the previous session before the first render.
    pub(crate) fn restore_layout(&mut self, saved: &crate::session::SavedWindow) {
        if let Some(width) = saved.sidebar.width {
            self.sidebar_width = px(width);
        }
        self.sidebar_visible = saved.sidebar.visible.unwrap_or(true);
        self.sidebar = saved
            .sidebar
            .view
            .as_deref()
            .and_then(Sidebar::parse)
            .unwrap_or(Sidebar::Explorer);
    }

    /// Updates the session record of this window's tabs (written when `persist`).
    fn remember_tabs(&self, persist: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut tabs: Vec<PathBuf> = self
            .documents
            .iter()
            .filter(|doc| !doc.untitled)
            .map(|doc| doc.path.clone())
            .collect();
        tabs.extend(self.images.iter().map(|image| image.path.clone()));
        for pending in &self.pending_tabs {
            if !tabs.contains(pending) {
                tabs.push(pending.clone());
            }
        }
        tabs.sort_by_key(|path| self.tab_rank(path));
        let active = self.saved_active();
        self.remember_reading(false, window, cx);
        crate::session::remember_tabs(window, tabs, active, persist, cx);
        self.remember_layout(false, cx);
    }

    /// The file the session should restore as active.
    pub(super) fn saved_active(&self) -> Option<PathBuf> {
        match self.active {
            Pane::Image(id) => self
                .images
                .iter()
                .find(|image| image.id == id)
                .map(|image| image.path.clone()),
            Pane::Document(id) => self
                .document(id)
                .filter(|doc| !doc.untitled)
                .map(|doc| doc.path.clone()),
            // Settings has no file; restoring the file seen before it is more useful than
            // reopening every tab as a pending one.
            Pane::Settings => self
                .recent_documents
                .iter()
                .find_map(|id| self.document(*id))
                .filter(|doc| !doc.untitled)
                .map(|doc| doc.path.clone()),
            _ => None,
        }
    }

    /// A file read in the background becomes a tab (or focuses the tab that already has it,
    /// here or in another window). Returns the new tab's document, `None` when the file was
    /// already open or the open-file limit is reached.
    fn install_loaded(
        &mut self,
        loaded: files::TextFile,
        indent: crate::indent::Indent,
        complete_settings: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DocumentId> {
        let this = self;
        let identity = loaded.identity;
        if documents::target_is_saving(&loaded.path, identity, cx) {
            this.message = "该文件正在另存为，请完成后再打开".into();
            cx.notify();
            return None;
        }
        // The same file: by path, or (a hard link) by the file the tab now has on disk. Not by
        // the id a tab was opened with: Save As and atomic saves move a tab to another inode.
        let same_file = |doc: &Document| {
            doc.path == loaded.path
                || doc
                    .disk
                    .is_some_and(|disk| disk.stamp.identity() == identity)
        };
        if let Some(existing) = this
            .documents
            .iter()
            .find(|doc| same_file(doc))
            .map(|doc| doc.id)
        {
            this.select_pane(Pane::Document(existing), window, cx);
            this.message = "已定位到打开的标签；保留缓冲区内容".into();
            this.apply_pending_place(window, cx);
            if complete_settings {
                this.complete_settings_file(existing, window, cx);
            }
            return None;
        }
        let owner = this
            .owners
            .borrow()
            .iter()
            .filter(|(_, owner)| owner.view.entity_id() != cx.entity_id())
            .find(|(id, owner)| {
                owner.path == loaded.path
                    || owner
                        .view
                        .upgrade()
                        .is_some_and(|view| view.read(cx).document(**id).is_some_and(same_file))
            })
            .map(|(id, owner)| (*id, owner.clone()));
        if let Some((existing, owner)) = owner {
            if cx
                .update_window(owner.window, |_, window, cx| {
                    owner
                        .view
                        .update(cx, |this, cx| {
                            this.select_pane(Pane::Document(existing), window, cx);
                            if complete_settings {
                                this.complete_settings_file(existing, window, cx);
                            }
                        })
                        .map(|_| window.activate_window())
                })
                .is_ok_and(|result| result.is_ok())
            {
                this.message = "文件已在另一窗口打开，已定位到原窗口".into();
                cx.notify();
                return None;
            }
            this.owners.borrow_mut().remove(&existing);
        }
        let replaced = this
            .preview_replacement(&loaded.path)
            .and_then(|pane| match pane {
                Pane::Document(id) => this.document(id),
                _ => None,
            });
        if this.documents.len() - usize::from(replaced.is_some()) >= 20
            || this.documents.iter().map(|doc| doc.bytes).sum::<usize>()
                - replaced.map_or(0, |doc| doc.bytes)
                + loaded.bytes
                > files::MAX_OPEN_BYTES
        {
            this.message = "已达到 20 个文件 / 20 MiB 原文的原型上限，请先关闭标签".into();
            cx.notify();
            return None;
        }
        let id = DocumentId::allocate();
        let path_for_pending = loaded.path.clone();
        let (language, language_name) = language_for(&loaded.path);
        let path = loaded.path.clone();
        let (editor, subscription) =
            this.document_editor(id, &path, loaded.text, indent, window, cx);
        if loaded.encoding.is_some() {
            editor.update(cx, |state, cx| state.set_readonly(true, cx));
        }
        this.documents.push(Document {
            indent,
            encoding: loaded.encoding,
            readonly: loaded.readonly || loaded.encoding.is_some(),
            bytes: loaded.bytes,
            language: language_name,
            crlf: loaded.crlf,
            bom: loaded.bom,
            disk: Some(loaded.disk),
            untitled: false,
            markdown: if loaded.encoding.is_some() {
                None
            } else {
                markdown_preview::MarkdownPreview::for_language(language, false, cx)
            },
            ..Document::new(id, path, editor, subscription)
        });
        this.owners.borrow_mut().insert(
            id,
            DocumentOwner {
                path: loaded.path,
                view: cx.weak_entity(),
                window: window.window_handle(),
            },
        );
        this.restore_document_reading_position(id, window, cx);
        this.message.clear();
        this.markdown_refresh(id, cx);
        this.scan_conflicts(cx);
        this.pending_tabs.retain(|tab| *tab != path_for_pending);
        eprintln!("event=document_opened");
        this.show_pane(Pane::Document(id), window, cx);
        this.remember_tabs(true, window, cx);
        if complete_settings {
            this.complete_settings_file(id, window, cx);
        }
        Some(id)
    }

    fn remove_document(&mut self, id: DocumentId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_recent_file(id);
        // ⇧⌘T reopens closed files; untitled buffers have nothing to reopen.
        if let Some(doc) = self.documents.iter().find(|doc| doc.id == id)
            && !doc.untitled
        {
            self.tab_order.retain(|tab| *tab != doc.path);
            let offset = doc.editor.read(cx).cursor();
            self.closed_tabs.push(tab_menu::ClosedTab {
                path: doc.path.clone(),
                offset,
            });
        }
        // Closed after its edits were saved or discarded: nothing to recover.
        self.forget_snapshot(id, cx);
        self.documents.retain(|doc| doc.id != id);
        self.recent_documents.retain(|recent| *recent != id);
        self.owners.borrow_mut().remove(&id);
        self.remember_tabs(true, window, cx);
        if self.active == Pane::Document(id) {
            self.show_remaining_tab(window, cx);
        }
        cx.notify();
    }

    /// The tab's ×: asks 「要保存对 X 的更改吗？」 for an edited buffer.
    fn close_document(&mut self, id: DocumentId, window: &mut Window, cx: &mut Context<Self>) {
        let closed = self.confirm_close(vec![id], true, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if closed.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    // The last open tab is gone but restored tabs are still in the bar:
                    // show the next one instead of the welcome page.
                    if this.active == Pane::Welcome
                        && this.documents.is_empty()
                        && let Some(next) = this.pending_tabs.first().cloned()
                    {
                        this.open_pending_tab(next, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_review(None, window, cx);
        self.refresh_repos(None, false, window, cx);
    }

    /// `targets` limits the refresh to a status query of these known repositories (file
    /// watching); `None` rediscovers repositories under the root.
    fn refresh_repos(
        &mut self,
        targets: Option<HashSet<RepoId>>,
        check_remotes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let full = targets.is_none();
        let extras = self.extra_repos(cx);
        let known: Option<Vec<Repository>> = targets.as_ref().map(|ids| {
            self.groups
                .iter()
                .filter(|g| ids.contains(&g.repo.id))
                .map(|g| g.repo.clone())
                .collect()
        });
        if known.as_ref().is_some_and(Vec::is_empty) {
            return;
        }
        if self.watch.remote_active && !check_remotes {
            // Saving or completing a write may replace this job. Keep the remote request,
            // including its manual error reporting, until the local refresh has finished.
            self.watch.remote_pending = true;
        }
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation += 1;
        let generation = self.generation;
        let cancel = self.cancel.clone();
        let service = self.service.clone();
        let watch = self.watch.subscription.clone();
        let (sender, receiver) = mpsc::sync_channel(64);
        self.loading = true;
        self.watch.remote_active = check_remotes;
        self.excluded = 0;
        // A queued refresh of another repository must not consume this diff's pending reload.
        self.diff.stale |= self.diff.tab.as_ref().is_some_and(|diff| {
            diff.request().is_some_and(|request| {
                targets
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&request.repo.id))
            })
        });
        std::thread::spawn(move || {
            let started = Instant::now();
            let mut repos = Vec::new();
            let mut discovery_failed = false;
            if let Some(known) = known {
                repos = known;
            } else {
                service.discover(&[root], &cancel, |event| match event {
                    Discovery::Repository(repo) => {
                        // External Git metadata must be watched before its first status query.
                        if let Some(watch) = &watch
                            && let Err(error) = watch.add_repository(&repo)
                        {
                            let _ = sender.send(Event::Issue(format!("Git 目录监听失败：{error}")));
                        }
                        let _ = sender.send(Event::Repo(repo.clone()));
                        repos.push(repo);
                    }
                    Discovery::Issue(path, e) => {
                        discovery_failed = true;
                        let _ = sender.send(Event::Issue(format!("{}: {e}", path.display())));
                    }
                    Discovery::Excluded(_) => {
                        let _ = sender.send(Event::Excluded);
                    }
                    Discovery::Cancelled => {}
                });
                // Repositories added by hand (R03): a broken one is reported, not dropped.
                for extra in extras {
                    match service.identify(&extra, &cancel) {
                        Ok(repo) if repos.iter().any(|r: &Repository| r.id == repo.id) => {}
                        Ok(repo) => {
                            if let Some(watch) = &watch
                                && let Err(error) = watch.add_repository(&repo)
                            {
                                let _ =
                                    sender.send(Event::Issue(format!("Git 目录监听失败：{error}")));
                            }
                            let _ = sender.send(Event::Repo(repo.clone()));
                            repos.push(repo);
                        }
                        Err(error) => {
                            let _ = sender.send(Event::ExtraIssue(format!(
                                "手动添加的仓库 {}：{error}",
                                extra.display()
                            )));
                        }
                    }
                }
                if !discovery_failed
                    && !cancel.load(Ordering::Relaxed)
                    && let Some(watch) = &watch
                {
                    watch.retain_repositories(&repos);
                }
            }
            let count = repos.len();
            let queue = Mutex::new(repos.into_iter());
            let remote_repos = Mutex::new(Vec::new());
            let read_status = |repo: &Repository| {
                let result = service
                    .status(repo, generation, &cancel)
                    .map_err(|e| e.to_string());
                let upstream = result.as_ref().is_ok_and(|s| s.upstream.is_some());
                let outgoing = match &result {
                    Ok(status) if status.upstream.is_some() && status.ahead > 0 => service
                        .outgoing(repo, OUTGOING_LIMIT, &cancel)
                        .map_err(|e| e.to_string()),
                    _ => Ok(Vec::new()),
                };
                sender
                    .send(Event::Status(repo.id.clone(), result, outgoing))
                    .is_ok()
                    && upstream
            };
            // Publish every local status before a slow remote can occupy either worker.
            std::thread::scope(|scope| {
                for _ in 0..2 {
                    let queue = &queue;
                    let remote_repos = &remote_repos;
                    let read_status = &read_status;
                    let cancel = &cancel;
                    scope.spawn(move || {
                        loop {
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            let Some(repo) = queue.lock().unwrap().next() else {
                                break;
                            };
                            if read_status(&repo) && check_remotes {
                                remote_repos.lock().unwrap().push(repo);
                            }
                        }
                    });
                }
            });
            if check_remotes {
                let remote_queue = Mutex::new(remote_repos.into_inner().unwrap().into_iter());
                std::thread::scope(|scope| {
                    for _ in 0..2 {
                        let queue = &remote_queue;
                        let service = &service;
                        let sender = &sender;
                        let read_status = &read_status;
                        let cancel = &cancel;
                        scope.spawn(move || {
                            loop {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                let Some(repo) = queue.lock().unwrap().next() else {
                                    break;
                                };
                                let error = service
                                    .fetch(&repo, generation, cancel)
                                    .err()
                                    .map(|e| e.to_string());
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                // Fetch --all can update some refs even when another remote fails.
                                read_status(&repo);
                                let _ = sender.send(Event::RemoteChecked(repo.id, error));
                            }
                        });
                    }
                });
            }
            let _ = sender.send(Event::Done);
            eprintln!(
                "event=refresh_finished generation={generation} full={full} repos={count} seconds={:.3}",
                started.elapsed().as_secs_f64()
            );
        });
        // Only poll while a bounded job is in flight; idle windows have no refresh timer.
        self.refresh_task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut seen = std::collections::HashSet::new();
            let mut issues = Vec::new();
            let mut discovery_issues = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut done = false;
                let events: Vec<_> = (0..64)
                    .filter_map(|_| match receiver.try_recv() {
                        Ok(e) => Some(e),
                        Err(mpsc::TryRecvError::Disconnected) => {
                            done = true;
                            None
                        }
                        Err(mpsc::TryRecvError::Empty) => None,
                    })
                    .collect();
                let changed = !events.is_empty();
                if this
                    .update_in(cx, |this, window, cx| {
                        if this.generation != generation {
                            done = true;
                            return;
                        }
                        for event in events {
                            match event {
                                Event::Repo(repo) => {
                                    seen.insert(repo.id.clone());
                                    if !this.groups.iter().any(|g| g.repo.id == repo.id) {
                                        let commit_input = cx.new(|cx| {
                                            TextareaState::new(window, cx)
                                                .auto_grow(1, 6)
                                                .placeholder("提交信息（⌘Enter）")
                                        });
                                        let subscription = cx.subscribe_in(
                                            &commit_input,
                                            window,
                                            move |_, _, _: &InputEvent, _, cx| {
                                                cx.notify();
                                            },
                                        );
                                        if this.scm_repo.is_none() {
                                            this.scm_repo = Some(repo.id.clone());
                                        }
                                        this.groups.push(Group {
                                            repo,
                                            status: None,
                                            expanded: true,
                                            staged_collapsed: false,
                                            changes_collapsed: false,
                                            staged_folders_collapsed: HashSet::new(),
                                            changes_folders_collapsed: HashSet::new(),
                                            commit_input,
                                            _commit_subscription: subscription,
                                            write_task: None,
                                            write_pending: false,
                                            outgoing: Ok(Vec::new()),
                                            outgoing_collapsed: false,
                                            remote_error: None,
                                        });
                                    }
                                }
                                Event::Status(id, status, outgoing) => {
                                    if let Some(group) =
                                        this.groups.iter_mut().find(|g| g.repo.id == id)
                                    {
                                        group.status = Some(status.map(Arc::new));
                                        if group.status.as_ref().is_some_and(|s| {
                                            s.as_ref().is_ok_and(|s| s.upstream.is_none())
                                        }) {
                                            group.remote_error = None;
                                        }
                                        group.outgoing = outgoing;
                                        // Blame and the graph check their own repository and
                                        // leave others idle; a status can only create or clear
                                        // conflicts in this repository's open buffers.
                                        this.refresh_blame(&id, cx);
                                        this.graph_follow_head(&id, window, cx);
                                        if this.combined.as_ref().is_some_and(|r| r.repo.id == id) {
                                            this.refresh_combined();
                                        }
                                        if this.has_open_documents_in(&id) {
                                            this.scan_conflicts(cx);
                                        }
                                    }
                                }
                                Event::RemoteChecked(id, error) => {
                                    if let Some(group) =
                                        this.groups.iter_mut().find(|g| g.repo.id == id)
                                    {
                                        group.remote_error = error;
                                    }
                                }
                                Event::Issue(issue) => {
                                    discovery_issues = true;
                                    if issues.len() < 100 {
                                        issues.push(issue);
                                    }
                                }
                                Event::ExtraIssue(issue) => {
                                    if issues.len() < 100 {
                                        issues.push(issue);
                                    }
                                }
                                Event::Excluded => this.excluded += 1,
                                Event::Done => {
                                    if full
                                        && !discovery_issues
                                        && !this.cancel.load(Ordering::Relaxed)
                                    {
                                        this.groups.retain(|g| {
                                            g.write_pending || seen.contains(&g.repo.id)
                                        });
                                        if this
                                            .combined
                                            .as_ref()
                                            .is_some_and(|r| this.group_of(&r.repo.id).is_none())
                                        {
                                            this.refresh_combined();
                                        }
                                    }
                                    done = true;
                                }
                            }
                        }
                        if done {
                            if full || !issues.is_empty() {
                                this.issues = std::mem::take(&mut issues);
                            }
                            this.loading = false;
                            this.refresh_completed = true;
                            if check_remotes {
                                this.watch.remote_active = false;
                                this.finish_remote_check(window, cx);
                            }
                        }
                        if changed || done {
                            this.rebuild_rows();
                        }
                        if done {
                            this.finish_review_entry(window, cx);
                            this.flush_workspace_refresh(window, cx);
                            if this.diff.stale && !this.loading {
                                this.load_diff(window, cx);
                            }
                        }
                        if changed || done {
                            cx.notify();
                        }
                    })
                    .is_err()
                    || done
                {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Whether a status update for `repo` can matter to merge conflicts: only buffers in that
    /// repository can gain or lose markers. A scan is global by design, so this keeps a full
    /// refresh from re-scanning every open buffer once per repository.
    fn has_open_documents_in(&self, repo: &RepoId) -> bool {
        let Some(group) = self.groups.iter().find(|g| &g.repo.id == repo) else {
            return false;
        };
        self.documents
            .iter()
            .any(|doc| !doc.untitled && doc.path.starts_with(&group.repo.worktree))
    }

    fn rebuild_rows(&mut self) {
        self.rebuild_decorations();
        self.refill_scm_rows();
    }

    fn refill_scm_rows(&mut self) {
        self.fill_rows();
        self.diff.files = self.diff_neighbors();
        // Keep the scroll position: resize at the tail, then remeasure every row in place.
        let (old, new) = (self.scm_list.item_count(), self.rows.len());
        let kept = old.min(new);
        self.scm_list.splice(kept..old, new - kept);
        self.scm_list.remeasure_items(0..new);
        // The keyboard's row follows its file to the other group, and goes away with it.
        self.scm_selected = self
            .scm_selected_index()
            .and_then(|index| self.scm_target(index));
    }

    fn scm_group_visible(&self, g: usize) -> bool {
        let group = &self.groups[g];
        let query = self.scm_filter_query.as_str();
        (!self.hide_clean_repos || !group.clean())
            && (query.is_empty()
                || group
                    .repo
                    .worktree
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(query))
    }

    fn fill_rows(&mut self) {
        self.refresh_review_counts();
        self.review_nav.followed = None;
        self.rows.clear();
        let mut order: Vec<usize> = (0..self.groups.len())
            .filter(|&g| self.scm_group_visible(g))
            .collect();
        // Status updates must not move repositories; full paths only break name ties.
        order.sort_by_key(|g| {
            let path = &self.groups[*g].repo.worktree;
            (path.file_name().unwrap_or(path.as_os_str()), path)
        });
        // A filtered-out repository must not remain the current repository.
        if !order
            .iter()
            .any(|&g| Some(&self.groups[g].repo.id) == self.scm_repo.as_ref())
        {
            self.scm_repo = order.first().map(|&g| self.groups[g].repo.id.clone());
        }
        for g in order {
            let group = &mut self.groups[g];
            let hidden = self.review_nav.hidden(g);
            self.rows.push(Row::Group(g));
            if !group.expanded {
                continue;
            }
            self.rows.push(Row::Commit(g));
            if let Some(Ok(status)) = &group.status {
                for side in [DiffSide::Staged, DiffSide::Worktree] {
                    let changes: Vec<_> = status
                        .changes
                        .iter()
                        .enumerate()
                        .filter(|(i, c)| {
                            in_change_group(c, side) && !hidden.is_some_and(|set| set.contains(i))
                        })
                        .map(|(i, _)| i)
                        .collect();
                    if !changes.is_empty() {
                        self.rows.push(Row::Heading(g, side, changes.len()));
                    }
                    let collapsed = match side {
                        DiffSide::Staged => group.staged_collapsed,
                        DiffSide::Worktree => group.changes_collapsed,
                    };
                    let folders = match side {
                        DiffSide::Staged => &mut group.staged_folders_collapsed,
                        DiffSide::Worktree => &mut group.changes_folders_collapsed,
                    };
                    // A review filter must not erase fold state for hidden directories.
                    let tree = if hidden.is_some() {
                        scm_tree::ChangeTree::new(status, &changes, &mut HashSet::new())
                    } else {
                        scm_tree::ChangeTree::new(status, &changes, folders)
                    };
                    if !collapsed {
                        tree.append_rows(g, side, folders, &mut self.rows);
                    }
                }
            }
            let ahead = group.ahead();
            if ahead > 0 {
                self.rows.push(Row::Outgoing(g));
                if !group.outgoing_collapsed {
                    let listed = group.outgoing.as_ref().map_or(0, Vec::len);
                    self.rows
                        .extend((0..listed).map(|i| Row::OutgoingCommit(g, i)));
                    if group.outgoing.is_err() || listed < ahead {
                        self.rows.push(Row::OutgoingNote(g));
                    }
                }
            }
        }
    }

    /// Files keep their own decoration; each ancestor folder up to the workspace root takes the
    /// most severe decoration below it, as VS Code does.
    fn rebuild_decorations(&mut self) {
        self.explorer.decorations.clear();
        let root = self.root.clone();
        for group in &self.groups {
            let Some(Ok(status)) = &group.status else {
                continue;
            };
            for change in &status.changes {
                let decoration = decoration(change);
                let path = group.repo.worktree.join(&change.path);
                let mut ancestor = path.parent();
                self.explorer.decorations.insert(path.clone(), decoration);
                while let Some(folder) = ancestor {
                    if root.as_ref().is_some_and(|root| !folder.starts_with(root)) {
                        break;
                    }
                    let entry = self
                        .explorer
                        .decorations
                        .entry(folder.to_path_buf())
                        .or_insert(decoration);
                    if decoration.kind > entry.kind {
                        *entry = decoration;
                    }
                    if root.as_deref() == Some(folder) {
                        break;
                    }
                    ancestor = folder.parent();
                }
            }
        }
    }

    fn collapse_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer.reveal_pending = None;
        let Some(root) = self.explorer.rows.first().map(|row| row.entry.path.clone()) else {
            return;
        };
        self.explorer.rows.retain(|row| row.depth <= 1);
        let selected = self
            .explorer
            .rows
            .iter()
            .filter(|row| self.explorer.selected.contains(&row.entry.path))
            .map(|row| row.entry.path.clone())
            .collect();
        self.explorer.set_selected(selected);
        self.explorer.expanded.retain(|path| *path == root);
        self.explorer.restore_expanded.clear();
        self.explorer.tasks.clear();
        self.flush_workspace_refresh(window, cx);
        cx.notify();
    }

    fn close_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_generation += 1;
        self.file_task = None;
        self.dismiss_preview(window, cx);
    }

    /// Clears a completed preview without cancelling a newer request to open a file.
    fn dismiss_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_image_diff(window);
        self.diff.review.comparison.close_worktree();
        self.diff_pinned = false;
        self.diff.cancel.store(true, Ordering::Relaxed);
        self.diff.generation += 1;
        self.diff.task = None;
        self.diff.fallback = None;
        self.diff.doc = None;
        self.diff.raw = None;
        self.diff.selection = None;
        self.diff.caret = None;
        self.diff.source = None;
        self.diff.change = None;
        self.diff.scroll = UniformListScrollHandle::new();
        self.diff.title.clear();
        self.diff.tab = None;
        self.diff.stale = false;
        self.diff_review_changed(window, cx);
        if self.active == Pane::Diff {
            self.show_remaining_tab(window, cx);
        }
        cx.notify();
    }

    fn open_diff(
        &mut self,
        group: usize,
        index: usize,
        side: DiffSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let timing = crate::perf::DiffTiming::start("open");
        let Some(g) = self.groups.get(group) else {
            timing.mark("skipped");
            return;
        };
        let Some(Ok(status)) = &g.status else {
            timing.mark("skipped");
            return;
        };
        let Some(change) = status.changes.get(index) else {
            timing.mark("skipped");
            return;
        };
        self.scm_repo = Some(g.repo.id.clone());
        if change.kind == ChangeKind::Conflict {
            let path = g.repo.worktree.join(&change.path);
            let folder = Some(g.repo.worktree.clone());
            self.open_file(path, folder, window, cx);
            timing.mark("conflict");
            return;
        }
        let request = Request {
            repo: g.repo.clone(),
            generation: self.generation,
            operation: combined::operation(change, side),
        };
        let diff_tab = DiffTab {
            checkpoint: Some(
                crate::session::review_progress::ComparisonSource::GitChange {
                    repo: g.repo.worktree.clone(),
                    path: change.path.clone(),
                    original_path: change.original_path.clone(),
                    staged: matches!(side, DiffSide::Staged),
                    untracked: change.kind == ChangeKind::Untracked,
                },
            ),
            label: format!(
                "{} ({})",
                change
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                match side {
                    DiffSide::Staged => "索引",
                    DiffSide::Worktree => "工作树",
                }
            ),
            tooltip: g.repo.worktree.join(&change.path).display().to_string(),
            path: g.repo.worktree.join(&change.path),
            source: DiffSource::Git(request),
        };
        self.prepare_new_diff(window, cx);
        self.diff.review.comparison.snapshot = None;
        self.message.clear();
        self.diff.tab = Some(diff_tab);
        self.active = Pane::Diff;
        self.focus_handle.focus(window, cx);
        self.load_diff_timed(window, cx, timing);
    }

    /// Requery the selected comparison without discarding its last completed view.
    fn load_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_diff_timed(window, cx, crate::perf::DiffTiming::start("refresh"));
    }

    fn load_diff_timed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        timing: crate::perf::DiffTiming,
    ) {
        let Some(diff) = self.diff.tab.clone() else {
            timing.mark("skipped");
            return;
        };
        self.diff.files = self.diff_neighbors();
        if crate::image_file::supported(&diff.path)
            && let DiffSource::Git(request) = &diff.source
        {
            self.load_image_diff(request.clone(), window, cx);
            return;
        }
        if crate::image_file::supported(&diff.path) && self.reload_image_checkpoint(window, cx) {
            return;
        }
        self.clear_image_diff(window);
        if let DiffSource::Snapshot(text) = &diff.source {
            self.diff.cancel.store(true, Ordering::Relaxed);
            self.diff.generation += 1;
            self.diff.task = None;
            self.diff.loading = false;
            self.diff.stale = false;
            self.diff.doc = None;
            self.diff.raw = None;
            self.diff.source = None;
            self.diff.title = diff.label;
            self.diff.review.comparison.snapshot =
                Some(cx.new(|cx| EditorState::new(window, cx).default_value(text.to_string())));
            self.diff_review_changed(window, cx);
            cx.notify();
            return;
        }
        let mut source = diff.source.clone();
        let title = diff.label.clone();
        self.diff.cancel.store(true, Ordering::Relaxed);
        self.diff.generation += 1;
        if let DiffSource::Git(request) = &mut source {
            request.generation = self.diff.generation;
        }
        self.diff.stale = false;
        self.diff.loading = true;
        self.diff.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.diff.cancel.clone();
        let service = self.service.clone();
        let version = self.diff.generation;
        let previous = self.diff.source.clone();
        self.diff.title = format!("正在加载 {title}");
        let highlight = gpui_kit::component::Theme::global(cx)
            .highlight_theme
            .clone();
        let dark = gpui_kit::component::Theme::global(cx).is_dark();
        let colors = theme::colors(cx);
        let change_colors = crate::diff_doc::ChangeColors {
            inserted_text: colors.diff_added_text,
            removed_text: colors.diff_deleted_text,
        };
        let language = match language_for(&diff.path).0 {
            "plain" => None,
            language => Some(language),
        };
        timing.mark("queued");
        let job = cx.background_spawn(async move {
            timing.mark("background");
            let text: Arc<str> = match source {
                DiffSource::Git(request) => {
                    let reply = service.execute(&request, &cancel);
                    timing.mark("git");
                    let reply = reply?;
                    if reply.repo != request.repo.id || reply.generation != request.generation {
                        return Err(std::io::Error::other("Diff 结果的仓库或版本不匹配"));
                    }
                    String::from_utf8(reply.output)
                        .map_err(std::io::Error::other)?
                        .into()
                }
                DiffSource::Local(patch, _) => {
                    timing.mark("local");
                    patch
                }
                DiffSource::Snapshot(_) => unreachable!("snapshot installed before patch parsing"),
            };
            if cancel.load(Ordering::Relaxed) {
                timing.mark("cancelled");
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "操作已取消",
                ));
            }
            // A status refresh often leaves the patch unchanged; keep its completed document.
            if previous
                .as_ref()
                .is_some_and(|(old, was_dark)| *old == text && *was_dark == dark)
            {
                timing.mark("cache");
                return Ok((text, None, None));
            }
            let doc = crate::diff_doc::DiffDoc::parse(&text, language, &highlight, change_colors)
                .map(Arc::new);
            if cancel.load(Ordering::Relaxed) {
                timing.mark("cancelled");
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "操作已取消",
                ));
            }
            let raw = crate::partial_patch::parse(&text).map(Arc::new);
            timing.mark("parsed");
            Ok::<_, std::io::Error>((text, doc, raw))
        });
        self.diff.task =
            Some(cx.spawn_in(window, async move |this, cx| {
                let result = job.await;
                let _ =
                    this.update_in(cx, |this, window, cx| {
                        if this.diff.generation != version {
                            timing.mark("superseded");
                            return;
                        }
                        this.diff.loading = false;
                        let restore_focus = this.active == Pane::Diff
                            && (this.focus_handle.is_focused(window)
                                || this.diff.fallback.as_ref().is_some_and(|editor| {
                                    editor
                                        .read(cx)
                                        .focus_handle(cx)
                                        .contains_focused(window, cx)
                                }));
                        match result {
                            Ok((text, ..)) if text.is_empty() => {
                                this.diff.fallback = None;
                                this.diff.doc = None;
                                this.diff.source = None;
                                this.diff.title = "当前没有差异".into();
                            }
                            Ok((text, doc, raw)) => {
                                // Equal patches keep the scroll position through a refresh.
                                if this.diff.source.as_ref().is_some_and(|(old, was_dark)| {
                                    *old == text && *was_dark == dark
                                }) {
                                    this.diff.title = title;
                                    cx.notify();
                                    timing.mark("reused");
                                    timing.mark("applied");
                                    timing.frame_upper(window);
                                    return;
                                }
                                let fresh = this.diff.source.is_none();
                                this.diff.source = Some((text.clone(), dark));
                                this.diff.raw = raw;
                                this.diff.selection = None;
                                this.diff.caret = None;
                                this.diff.title = title;
                                match doc {
                                    Some(doc) => {
                                        this.diff.fallback = None;
                                        this.diff.doc = Some(doc);
                                        if fresh && this.diff.pending_scroll.is_none() {
                                            this.reveal_first_change();
                                        }
                                    }
                                    None => {
                                        this.diff.doc = None;
                                        this.diff.fallback = Some(cx.new(|cx| {
                                            EditorState::new(window, cx)
                                                .language(crate::diff_syntax::LANGUAGE)
                                                .default_value(text.to_string())
                                        }));
                                    }
                                }
                            }
                            Err(e) => {
                                timing.mark(if e.kind() == std::io::ErrorKind::Interrupted {
                                    "cancelled"
                                } else {
                                    "error"
                                });
                                this.diff.fallback = None;
                                this.diff.doc = None;
                                this.diff.source = None;
                                this.diff.title = format!("Diff 加载失败: {e}");
                            }
                        }
                        this.diff_review_changed(window, cx);
                        this.restore_diff_reading_position(cx);
                        if this.active == Pane::Diff {
                            this.observe_cursor(cx);
                            if restore_focus {
                                this.focus_active_editor(window, cx);
                            }
                        }
                        cx.notify();
                        timing.mark("applied");
                        timing.frame_upper(window);
                        if timing.is_measured_open() {
                            native_wheel::start(this, window, cx);
                        }
                    });
            }));
        cx.notify();
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.promote_edited_preview();
        self.follow_review_in_scm(window);
        self.remember_reading(false, window, cx);
        window.set_rem_size(theme::SPACING_REM);
        let colors = theme::colors(cx);
        // macOS: the dot in the window's close button.
        let edited = self.documents.iter().any(|doc| doc.dirty);
        if edited != self.window_edited {
            self.window_edited = edited;
            window.set_window_edited(edited);
        }
        let mut editor = self.render_editor_area(window, cx);
        if self.terminals.is_shown() {
            let viewport_height = window.viewport_size().height;
            editor = v_resizable("editor-terminal")
                .child(resizable_panel().child(editor))
                .child(
                    resizable_panel()
                        .size(layout::terminal_height(
                            theme::TERMINAL_HEIGHT,
                            viewport_height,
                        ))
                        .size_range(
                            theme::TERMINAL_MIN..layout::max_terminal_height(viewport_height),
                        )
                        .child(
                            div()
                                .id("terminal-pane")
                                .size_full()
                                .test_support()
                                .child(self.render_terminal_panel(cx)),
                        ),
                )
                .into_any_element();
        }
        let editor = div()
            .id("workbench-editor")
            .size_full()
            .min_w_0()
            .min_h_0()
            .rounded(theme::WORKBENCH_RADIUS)
            .bg(colors.editor)
            .overflow_hidden()
            .child(editor)
            .test_support()
            .into_any_element();
        // Padding belongs inside each panel, so resizing still measures the whole group.
        let inset = |content: AnyElement| {
            div()
                .size_full()
                .min_w_0()
                .min_h_0()
                .px(theme::WORKBENCH_INSET)
                .child(content)
                .into_any_element()
        };
        let workbench = if self.sidebar_visible && !self.review_hides_sidebar(window) {
            let viewport_width = window.viewport_size().width;
            let max_sidebar = layout::max_sidebar_width(viewport_width);
            let mut group = h_resizable("workbench-panels")
                .with_state(&self.sidebar_resize)
                .with_handle_appearance(Rc::new(|handle, _, cx| {
                    // None restores Kit's full divider; an empty element keeps it quiet.
                    Some(
                        div()
                            .h_full()
                            .w(theme::INDICATOR)
                            .flex()
                            .items_center()
                            .when(
                                handle.state() != gpui_kit::base::ResizeHandleState::Idle,
                                |divider| {
                                    divider.child(
                                        div()
                                            .w(theme::INDICATOR)
                                            .h(theme::TAB_HEIGHT)
                                            .rounded_full()
                                            .bg(theme::colors(cx).muted),
                                    )
                                },
                            )
                            .into_any_element(),
                    )
                }));
            group = group.child(
                resizable_panel()
                    .size(layout::sidebar_width(self.sidebar_width, viewport_width))
                    .size_range(theme::SIDEBAR_MIN..max_sidebar)
                    .child(inset(self.render_sidebar(cx))),
            );
            group = group.child(
                resizable_panel()
                    .size_range(theme::EDITOR_MIN..theme::EDITOR_MAX)
                    .child(inset(editor)),
            );
            group.into_any_element()
        } else {
            inset(editor)
        };
        v_flex()
            .size_full()
            .relative()
            .text_size(theme::TEXT_BODY)
            .key_context("WorkspaceEditor")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NewWindow, _, cx| this.new_window(cx)))
            .on_action(cx.listener(|this, _: &diff_files::PreviousFile, window, cx| this.step_diff_file(false, window, cx)))
            .on_action(cx.listener(|this, _: &diff_files::NextFile, window, cx| this.step_diff_file(true, window, cx)))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| {
                this.choose_path(false, window, cx);
            }))
            .on_action(cx.listener(|this, action: &SelectForComparison, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, action: &CompareWithSelected, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, action: &CompareWithClipboard, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, action: &FileHistory, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, action: &CompareRevisions, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, action: &ReviewChanges, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, action: &ImportPatch, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, action: &ExportPatch, window, cx| this.run_reading_action(action, window, cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| {
                this.choose_path(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettingsFile, window, cx| {
                this.open_settings_file(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save_active(window, cx)))
            .on_action(cx.listener(|this, _: &SaveAs, window, cx| this.save_active_as(window, cx)))
            .on_action(cx.listener(|this, _: &SaveAll, window, cx| {
                this.save_all(window, cx).detach()
            }))
            .on_action(cx.listener(|this, _: &NewUntitled, window, cx| {
                this.new_untitled(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseEditor, window, cx| this.close_editor(window, cx)))
            .on_action(cx.listener(|this, _: &ReopenClosedEditor, window, cx| {
                this.reopen_closed_tab(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleTerminal, window, cx| {
                this.toggle_terminal(window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| this.new_terminal(window, cx)))
            .on_action(cx.listener(|this, _: &SplitTerminal, window, cx| {
                this.split_terminal(window, cx)
            }))
            .on_action(cx.listener(|this, _: &KillTerminal, window, cx| {
                this.kill_terminal(window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousTerminalGroup, window, cx| this.cycle_terminal_group(false, window, cx)))
            .on_action(cx.listener(|this, _: &NextTerminalGroup, window, cx| this.cycle_terminal_group(true, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTerminalPane, window, cx| this.cycle_terminal_pane(false, window, cx)))
            .on_action(cx.listener(|this, _: &NextTerminalPane, window, cx| this.cycle_terminal_pane(true, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleMarkdownPreview, window, cx| {
                this.toggle_markdown_preview(window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseOtherEditors, window, cx| {
                this.active_pane_action(Workbench::close_other_panes, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseAllEditors, window, cx| {
                this.close_all_panes(window, cx)
            }))
            .on_action(cx.listener(|this, _: &CopyActivePath, window, cx| {
                this.active_pane_action(|this, pane, _, cx| this.copy_pane_path(pane, false, cx), window, cx)
            }))
            .on_action(cx.listener(|this, _: &CopyActiveRelativePath, window, cx| {
                this.active_pane_action(|this, pane, _, cx| this.copy_pane_path(pane, true, cx), window, cx)
            }))
            .on_action(cx.listener(|this, _: &RevealActiveInFinder, window, cx| {
                this.active_pane_action(|this, pane, _, cx| this.reveal_pane_in_finder(pane, cx), window, cx)
            }))
            .on_action(cx.listener(|this, _: &RevealActiveInExplorer, window, cx| {
                this.active_pane_action(Workbench::reveal_pane_in_explorer, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleLineEnding, window, cx| {
                this.toggle_line_ending(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSoftWrap, window, cx| {
                this.toggle_soft_wrap(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleLineComment, window, cx| {
                this.toggle_line_comment(window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveLinesUp, window, cx| {
                this.move_lines(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveLinesDown, window, cx| {
                this.move_lines(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CopyLinesUp, window, cx| {
                this.copy_lines(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CopyLinesDown, window, cx| {
                this.copy_lines(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectNextOccurrence, _, cx| {
                this.select_next_occurrence(cx)
            }))
            .on_action(cx.listener(|this, _: &AutoSaveOff, window, cx| {
                this.set_auto_save(crate::save::AutoSave::Off, window, cx)
            }))
            .on_action(cx.listener(|this, _: &AutoSaveAfterDelay, window, cx| {
                this.set_auto_save(crate::save::AutoSave::AfterDelay, window, cx)
            }))
            .on_action(cx.listener(|this, _: &AutoSaveOnFocusChange, window, cx| {
                this.set_auto_save(crate::save::AutoSave::OnFocusChange, window, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickOpenFile, window, cx| {
                this.open_quick_open(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowAllCommands, window, cx| {
                this.open_quick_open_with(">", window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)))
            .on_action(cx.listener(|this, _: &FocusSourceControl, window, cx| {
                this.focus_source_control(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| this.zoom(Some(1.), window, cx)))
            .on_action(
                cx.listener(|this, _: &ZoomOut, window, cx| this.zoom(Some(-1.), window, cx)),
            )
            .on_action(cx.listener(|this, _: &ZoomReset, window, cx| this.zoom(None, window, cx)))
            .on_action(
                cx.listener(|this, _: &FindInFiles, window, cx| {
                    this.find_in_files(window, cx);
                }),
            )
            // Kit's editor leaves ⌘F to its host when it is not `searchable`.
            .on_action(cx.listener(|this, _: &gpui_kit::component::input::Search, window, cx| {
                this.open_find(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &gpui_kit::component::input::Replace, window, cx| {
                this.open_find(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &find_widget::FindInFile, window, cx| {
                this.open_find(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &find_widget::FindReplace, window, cx| {
                this.open_find(true, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &find_widget::FindNext, _, cx| this.find_step(true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &find_widget::FindPrevious, _, cx| this.find_step(false, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleHiddenFiles, window, cx| {
                this.toggle_hidden_files(window, cx)
            }))
            .on_action(cx.listener(|this, _: &navigation::GoToSymbol, window, cx| {
                this.go_to_symbol(window, cx)
            }))
            .on_action(cx.listener(|this, _: &navigation::GoToLine, window, cx| {
                this.open_quick_open_with(":", window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &navigation::FindReferences, window, cx| {
                    this.find_references(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &navigation::NavigateBack, window, cx| {
                    this.navigate_back(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &navigation::NavigateForward, window, cx| {
                    this.navigate_forward(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &navigation::NextConflict, window, cx| {
                    this.jump_to_conflict(true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &navigation::PreviousConflict, window, cx| {
                    this.jump_to_conflict(false, window, cx)
                }),
            )
            .bg(colors.title)
            .text_color(colors.foreground)
            .child(self.render_title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pb(theme::CHROME_GAP)
                    .child(workbench),
            )
            .child(self.render_status_bar(cx))
            .children(self.render_quick_open(window, cx))
            .children(self.render_switch_hud(cx))
            .children(self.render_notice(cx))
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::{destructive_prompt, prompt_buttons};

    #[test]
    fn irreversible_prompts_put_cancel_first() {
        let (labels, proceed) = destructive_prompt("删除文件");
        assert_eq!(labels, ["取消", "删除文件"]);
        let buttons = prompt_buttons(&labels);
        assert!(
            buttons[0].is_cancel(),
            "the default button must be the one Escape answers"
        );
        assert!(!buttons[1].is_cancel());
        assert_eq!(proceed, 1, "only the chosen action runs the write");
    }
}
