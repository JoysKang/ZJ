//! ⌘P "转到文件": a VS Code-style quick open over the workspace path index. A query starting
//! with `:` goes to a line of the active file (⌃G). The same panel lists symbols (⌘⇧O) and
//! definition / reference locations.

use super::SINGLE_LINE;
use super::Workbench;
use super::navigation::Target;
use crate::symbols::Kind;
use crate::{file_icons, theme};
use gpui_kit::{
    assets::IconName,
    component::{
        Sizable, h_flex,
        input::{Input, InputEvent, InputState, RopeExt},
        tooltip::Tooltip,
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use std::{path::PathBuf, time::Duration};
use workspace_editor_core::{DocumentId, RepoId};

/// Recently activated file paths survive closing their buffers. No filesystem work occurs here.
#[derive(Default)]
pub(super) struct RecentFiles {
    entries: Vec<RecentFile>,
}

struct RecentFile {
    document: Option<DocumentId>,
    path: PathBuf,
}

impl RecentFiles {
    const LIMIT: usize = 100;

    pub(super) fn activate(&mut self, id: DocumentId, path: PathBuf) {
        self.entries
            .retain(|entry| entry.document != Some(id) && entry.path != path);
        self.entries.insert(
            0,
            RecentFile {
                document: Some(id),
                path,
            },
        );
        self.entries.truncate(Self::LIMIT);
    }

    pub(super) fn close(&mut self, id: DocumentId, path: PathBuf) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.document == Some(id))
        {
            entry.path = path;
            entry.document = None;
        } else {
            self.activate(id, path);
            self.entries[0].document = None;
        }
        self.deduplicate();
    }

    fn deduplicate(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.entries.retain(|entry| seen.insert(entry.path.clone()));
    }

    pub(super) fn contains_under(&self, old: &std::path::Path) -> bool {
        self.entries.iter().any(|entry| entry.path.starts_with(old))
    }

    pub(super) fn move_paths(&mut self, old: &std::path::Path, new: &std::path::Path) {
        for entry in &mut self.entries {
            if let Ok(relative) = entry.path.strip_prefix(old) {
                entry.path = new.join(relative);
            }
        }
        self.deduplicate();
    }
}

#[cfg(test)]
#[path = "recent_files_tests.rs"]
mod recent_files_tests;

#[cfg(test)]
#[path = "quick_open_anchor_tests.rs"]
mod quick_open_anchor_tests;

/// A row of a symbol, location, command or branch list. `keys` are keycap labels of the
/// command's shortcut (empty when it has none or the row is not a command).
pub(super) struct PickItem {
    pub label: String,
    pub detail: String,
    pub icon: PickIcon,
    pub keys: Vec<String>,
    pub pick: Pick,
}

pub(super) enum PickIcon {
    File(&'static str),
    Symbol(Kind),
    Lucide(IconName),
    None,
}

/// What choosing a row does.
#[derive(Clone)]
pub(super) enum Pick {
    Jump(Target),
    Review {
        token: std::sync::Arc<std::sync::atomic::AtomicBool>,
        index: usize,
        hunk: Option<usize>,
    },
    Heading {
        outline: MarkdownOutline,
        block: usize,
        line: u32,
        depth: u8,
    },
    DiffJump {
        target: Target,
        origin: super::diff_navigation::Origin,
    },
    /// Switches the repository to a branch (`remote`: creates the tracking local branch).
    Checkout {
        repo: RepoId,
        branch: String,
        remote: bool,
    },
    /// A new branch named by the query. Listed whatever is typed, first.
    CreateBranch {
        repo: RepoId,
        start: Option<String>,
    },
    /// A new tag at `commit` named by the query; its message is asked for next.
    TagName {
        repo: RepoId,
        commit: String,
    },
    /// Creates tag `name` with the query as its message (annotated; lightweight when empty).
    CreateTag {
        repo: RepoId,
        commit: String,
        name: String,
        push: bool,
    },
    /// A branch chosen to fill one input of the revision comparison.
    Revision {
        slot: super::comparison::RevisionSlot,
        revision: String,
    },
    /// Stashes the repository's changes with the query as the message (optional).
    StashPush {
        repo: RepoId,
        untracked: bool,
    },
    /// A stash chosen for `action`.
    Stash {
        repo: RepoId,
        index: usize,
        oid: String,
        action: StashAction,
    },
    GitFlow {
        repo: RepoId,
        step: super::scm_actions::GitFlowStep,
    },
    /// The checked-out branch: nothing to do.
    Close,
    /// `:N:C` in the file search: 0-based line and column; `None` (no file, or the line is
    /// out of range) keeps the panel open, as in VS Code.
    Line(Option<(u32, u32)>),
    /// A `>` command palette row: the index into [`super::commands::COMMANDS`].
    Command(usize),
}

/// What a stash picker does with the chosen stash.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum StashAction {
    Apply,
    Pop,
    Drop,
}

/// The ⌘P panel's state: file search, command palette (`>`) or go to line (`:`).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum LauncherMode {
    Files,
    Commands,
    Line,
}

#[derive(Clone, Copy)]
pub(super) struct MarkdownOutline {
    id: DocumentId,
    version: u64,
    source: bool,
    file_generation: u64,
}

impl MarkdownOutline {
    fn current(self, view: &Workbench) -> bool {
        self.file_generation == view.file_generation
            && view.active_document_id() == Some(self.id)
            && view.document(self.id).is_some_and(|doc| {
                doc.version == self.version
                    && doc
                        .markdown
                        .as_ref()
                        .is_some_and(|md| md.source == self.source)
            })
    }

    fn rows(self, headings: &[crate::markdown_blocks::Heading]) -> Vec<PickItem> {
        headings
            .iter()
            .map(|heading| PickItem {
                label: heading.title.clone(),
                detail: format!("H{} · 第 {} 行", heading.depth, heading.line + 1),
                icon: PickIcon::None,
                keys: Vec::new(),
                pick: Pick::Heading {
                    outline: self,
                    block: heading.block,
                    line: heading.line,
                    depth: heading.depth,
                },
            })
            .collect()
    }
}

pub(super) struct QuickOpen {
    pub(super) input: Entity<InputState>,
    /// Opened as the file search (⌘P), where a `>` / `:` prefix switches to commands / lines.
    launcher: bool,
    /// The launcher's prefix state (always `Files` for pickers over a fixed list).
    mode: LauncherMode,
    /// Keycap labels of each command's shortcut, resolved when the panel opened.
    command_keys: Vec<Vec<String>>,
    /// Restored on cancellation or before command dispatch, preserved across picker steps.
    previous_focus: Option<FocusHandle>,
    pub(super) results: Vec<PathBuf>,
    /// `Some` for a symbol / location / command list: the items and the matching indexes.
    pub(super) items: Option<(Vec<PickItem>, Vec<usize>)>,
    empty_note: &'static str,
    /// Window bounds of the button a picker drops down from; `None` centers the panel.
    anchor: Option<Bounds<Pixels>>,
    selected: usize,
    generation: u64,
    task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
    outline_watch: Option<Subscription>,
}

impl Workbench {
    pub(super) fn remember_recent_file(&mut self, id: DocumentId) {
        if let Some(doc) = self
            .documents
            .iter()
            .find(|doc| doc.id == id && !doc.untitled)
        {
            self.recent_files.activate(id, doc.path.clone());
        }
    }

    pub(super) fn close_recent_file(&mut self, id: DocumentId) {
        if let Some(doc) = self
            .documents
            .iter()
            .find(|doc| doc.id == id && !doc.untitled)
        {
            self.recent_files.close(id, doc.path.clone());
        }
    }

    /// Follow Save As without promoting an inactive document in the activation order.
    pub(super) fn recent_file_path_changed(&mut self, id: DocumentId) {
        if let Some(doc) = self
            .documents
            .iter()
            .find(|doc| doc.id == id && !doc.untitled)
        {
            if let Some(entry) = self
                .recent_files
                .entries
                .iter_mut()
                .find(|entry| entry.document == Some(id))
            {
                entry.path = doc.path.clone();
                self.recent_files.deduplicate();
            } else {
                self.remember_recent_file(id);
            }
        }
    }

    pub(super) fn open_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_open.as_ref().is_some_and(|quick| quick.launcher) {
            return;
        }
        self.open_quick_open_with("", window, cx);
    }

    /// Opens the file search with `prefix` typed (`:` for ⌃G), or retypes the query of the
    /// one already open.
    pub(super) fn open_quick_open_with(
        &mut self,
        prefix: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_navigation();
        if let Some(quick) = self.quick_open.as_ref().filter(|quick| quick.launcher) {
            let input = quick.input.clone();
            input.update(cx, |input, cx| {
                input.set_value(prefix.to_string(), window, cx);
                input.focus(window, cx);
            });
            self.update_quick_open(window, cx);
            return;
        }
        // Shortcut labels and command dispatch need the focus the panel takes away.
        let previous_focus = match &self.quick_open {
            Some(quick) => quick.previous_focus.clone(),
            None => window.focused(cx),
        };
        let command_keys = super::commands::shortcut_keys(window, cx);
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .placeholder("按名称搜索文件（输入 : 转到行，> 执行命令）");
            input.set_value(prefix.to_string(), window, cx);
            input
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.update_quick_open(window, cx);
                }
            },
        );
        self.quick_open = Some(QuickOpen {
            input,
            launcher: true,
            mode: LauncherMode::Files,
            command_keys,
            previous_focus,
            results: Vec::new(),
            items: None,
            empty_note: "",
            anchor: None,
            selected: 0,
            generation: 0,
            task: None,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
            outline_watch: None,
        });
        self.update_quick_open(window, cx);
    }

    /// Open immediately so typing and Esc work even while the preview's split is pending.
    pub(super) fn open_markdown_outline(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.document(id) else { return };
        let Some(md) = &doc.markdown else { return };
        let outline = MarkdownOutline {
            id,
            version: doc.version,
            source: md.source,
            file_generation: self.file_generation,
        };
        let rows = md
            .headings(doc.version)
            .map(|headings| outline.rows(headings));
        let mut wait_for_preview = rows.is_none() && !md.source;
        // Source edits don't refresh the preview. Parse the buffer only on demand.
        let source = (rows.is_none() && md.source).then(|| doc.editor.read(cx).text().clone());
        let note = match &rows {
            None => "正在读取标题…",
            Some(rows) if rows.is_empty() => "此文件没有标题",
            Some(_) => "没有匹配的标题",
        };
        self.cancel_navigation();
        self.open_picker(
            rows.unwrap_or_default(),
            "转到文件中的标题".into(),
            note,
            window,
            cx,
        );
        let quick = self.quick_open.as_mut().unwrap();
        let input = quick.input.entity_id();
        // Scoped to this picker. Switching tabs, changing modes or reloading invalidates
        // even an already displayed row. A new picker must never inherit the old result.
        quick.outline_watch =
            Some(
                cx.observe_in(&cx.entity(), window, move |this, _, window, cx| {
                    let Some(quick) = this
                        .quick_open
                        .as_ref()
                        .filter(|q| q.input.entity_id() == input)
                    else {
                        return;
                    };
                    if !outline.current(this) {
                        let focused = quick.input.read(cx).focus_handle(cx).is_focused(window);
                        this.quick_open = None;
                        if focused {
                            this.focus_active_editor(window, cx);
                        }
                        cx.notify();
                    } else if wait_for_preview
                        && let Some((_, md)) = this.active_preview()
                        && let Some(headings) = md.headings(outline.version)
                    {
                        wait_for_preview = false;
                        this.fill_markdown_outline(outline.rows(headings), window, cx);
                    }
                }),
            );
        if let Some(source) = source {
            let task = cx.background_spawn(async move {
                crate::markdown_blocks::split(&source.to_string()).headings
            });
            quick.task = Some(cx.spawn_in(window, async move |this, cx| {
                let headings = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if outline.current(this)
                        && this
                            .quick_open
                            .as_ref()
                            .is_some_and(|q| q.input.entity_id() == input)
                    {
                        this.fill_markdown_outline(outline.rows(&headings), window, cx);
                    }
                });
            }));
        }
    }

    fn fill_markdown_outline(
        &mut self,
        rows: Vec<PickItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(quick) = self.quick_open.as_mut() else {
            return;
        };
        quick.empty_note = if rows.is_empty() {
            "此文件没有标题"
        } else {
            "没有匹配的标题"
        };
        quick.items = Some((rows, Vec::new()));
        self.update_quick_open(window, cx);
    }

    /// Opens the panel over a fixed list (symbols or locations), filtered as the user types.
    pub(super) fn open_picker(
        &mut self,
        items: Vec<PickItem>,
        placeholder: String,
        empty_note: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_picker_with(
            items,
            placeholder,
            empty_note,
            None,
            String::new(),
            window,
            cx,
        );
    }

    /// Like [`Self::open_picker`], with `initial` already in the field and selected so typing
    /// replaces it.
    pub(super) fn open_picker_prefilled(
        &mut self,
        items: Vec<PickItem>,
        placeholder: String,
        empty_note: &'static str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_picker_with(items, placeholder, empty_note, None, initial, window, cx);
    }

    /// Like [`Self::open_picker`], dropped down below (or above) the `anchor` button.
    pub(super) fn open_picker_at(
        &mut self,
        items: Vec<PickItem>,
        placeholder: String,
        empty_note: &'static str,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_picker_with(
            items,
            placeholder,
            empty_note,
            Some(anchor),
            String::new(),
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn open_picker_with(
        &mut self,
        items: Vec<PickItem>,
        placeholder: String,
        empty_note: &'static str,
        anchor: Option<Bounds<Pixels>>,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous_focus = match self.quick_open.take() {
            Some(quick) => quick.previous_focus,
            None => window.focused(cx),
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            if !initial.is_empty() {
                input.set_value(initial, window, cx);
                input.select_all(window, cx);
            }
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.update_quick_open(window, cx);
                }
            },
        );
        let all = (0..items.len()).collect();
        self.quick_open = Some(QuickOpen {
            input,
            launcher: false,
            mode: LauncherMode::Files,
            command_keys: Vec::new(),
            previous_focus,
            results: Vec::new(),
            items: Some((items, all)),
            empty_note,
            anchor,
            selected: 0,
            generation: 0,
            task: None,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
            outline_watch: None,
        });
        cx.notify();
    }

    /// The one row of `:N:C`: where Enter goes, or why it cannot go (VS Code's wording).
    fn line_item(&self, query: &str, cx: &App) -> PickItem {
        let row = |label: String, line| PickItem {
            label,
            detail: String::new(),
            icon: PickIcon::None,
            keys: Vec::new(),
            pick: Pick::Line(line),
        };
        if self.active == super::Pane::Large
            && let Some((lines, here)) = self.large_line_count()
        {
            let lines = lines as u32;
            return match super::navigation::parse_line_query(query) {
                Some((line, _)) if line <= lines => {
                    row(format!("转到第 {line} 行"), Some((line - 1, 0)))
                }
                _ => row(
                    format!("当前行: {}。请输入 1 到 {lines} 之间的行号。", here + 1),
                    None,
                ),
            };
        }
        let (lines, here_line, here_column) = if self.active == super::Pane::Diff {
            let Some(info) = self.diff_line_info() else {
                return row("当前 Diff 没有可跳转的行".into(), None);
            };
            info
        } else {
            let Some((_, editor)) = self.active_document() else {
                return row("请先打开一个文件".into(), None);
            };
            let state = editor.read(cx);
            let here = state.cursor_position();
            (state.text().lines_len() as u32, here.line, here.character)
        };
        match super::navigation::parse_line_query(query) {
            Some((line, column)) if line <= lines => {
                let label = match column {
                    Some(column) => format!("转到第 {line} 行第 {column} 个字符"),
                    None => format!("转到第 {line} 行"),
                };
                row(
                    label,
                    Some((line - 1, column.map_or(0, |column| column - 1))),
                )
            }
            _ => row(
                format!(
                    "当前行: {}，字符: {}。请输入 1 到 {lines} 之间的行号。",
                    here_line + 1,
                    here_column + 1
                ),
                None,
            ),
        }
    }

    fn quick_open_len(&self) -> usize {
        self.quick_open
            .as_ref()
            .map_or(0, |quick| match &quick.items {
                Some((_, filtered)) => filtered.len(),
                None => quick.results.len(),
            })
    }

    /// Empty query lists open files, most recent first; otherwise fuzzy results from the
    /// index. In the ⌘P launcher a `>` prefix lists commands and `:` goes to a line.
    pub(super) fn update_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(quick) = self.quick_open.as_ref().filter(|quick| quick.launcher) {
            let value = quick.input.read(cx).value().to_string();
            let mode = if value.starts_with('>') {
                LauncherMode::Commands
            } else if value.starts_with(':') {
                LauncherMode::Line
            } else {
                LauncherMode::Files
            };
            if mode != quick.mode {
                let input = quick.input.clone();
                input.update(cx, |input, cx| {
                    input.set_placeholder(
                        match mode {
                            LauncherMode::Files => "按名称搜索文件（输入 : 转到行，> 执行命令）",
                            LauncherMode::Commands => "输入命令名称",
                            LauncherMode::Line => "转到行（:行 或 :行:列）",
                        },
                        window,
                        cx,
                    );
                });
                if let Some(quick) = self.quick_open.as_mut() {
                    quick.mode = mode;
                }
            }
            match mode {
                LauncherMode::Line => {
                    let item = self.line_item(value.strip_prefix(':').unwrap_or_default(), cx);
                    if let Some(quick) = self.quick_open.as_mut() {
                        quick.generation += 1;
                        quick.task = None;
                        quick.selected = 0;
                        quick.items = Some((vec![item], vec![0]));
                    }
                    cx.notify();
                    return;
                }
                LauncherMode::Commands => {
                    let items = self
                        .quick_open
                        .as_ref()
                        .map(|quick| {
                            super::commands::COMMANDS
                                .iter()
                                .enumerate()
                                .map(|(i, command)| PickItem {
                                    label: command.name.into(),
                                    detail: String::new(),
                                    icon: PickIcon::None,
                                    keys: quick.command_keys.get(i).cloned().unwrap_or_default(),
                                    pick: Pick::Command(i),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some(quick) = self.quick_open.as_mut() {
                        quick.generation += 1;
                        quick.task = None;
                        quick.selected = 0;
                        quick.items = Some((items, Vec::new()));
                    }
                }
                LauncherMode::Files => {
                    if let Some(quick) = self.quick_open.as_mut() {
                        quick.items = None;
                    }
                }
            }
        }
        let history = self.command_history.clone();
        if let Some(quick) = self.quick_open.as_mut()
            && let Some((items, filtered)) = &mut quick.items
        {
            let value = quick.input.read(cx).value();
            let text: &str = &value;
            let text = if quick.launcher && quick.mode == LauncherMode::Commands {
                text.strip_prefix('>').unwrap_or(text)
            } else {
                text
            };
            let query = crate::fuzzy::query_chars(text);
            let mut scored: Vec<(i32, usize)> = items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    if matches!(&item.pick, Pick::GitFlow { step, .. } if step.accepts_text()) {
                        return Some((i32::MIN, i));
                    }
                    if let Pick::CreateBranch { .. }
                    | Pick::TagName { .. }
                    | Pick::CreateTag { .. }
                    | Pick::StashPush { .. } = item.pick
                    {
                        // First with an empty query (nothing is sorted then), after real
                        // matches otherwise, so Enter on a typed branch checks it out. The
                        // query is a name or a message here, never a filter.
                        return Some((i32::MIN, i));
                    }
                    let key = item.label.to_lowercase();
                    crate::fuzzy::score(&query, &key, 0).map(|score| (score, i))
                })
                .collect();
            if !query.is_empty() {
                scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            }
            *filtered = scored.into_iter().map(|(_, i)| i).collect();
            if query.is_empty() && quick.launcher && quick.mode == LauncherMode::Commands {
                // 空查询时最近用过的命令在前，其余按命令表顺序（稳定排序）。
                let rank = |i: usize| {
                    history
                        .iter()
                        .position(|name| *name == items[i].label)
                        .unwrap_or(usize::MAX)
                };
                filtered.sort_by_key(|i| rank(*i));
            }
            quick.selected = 0;
            cx.notify();
            return;
        }
        let mut recent: Vec<PathBuf> = self
            .recent_files
            .entries
            .iter()
            .map(|entry| {
                entry
                    .document
                    .and_then(|id| {
                        self.documents
                            .iter()
                            .find(|doc| doc.id == id && !doc.untitled)
                    })
                    .map_or_else(|| entry.path.clone(), |doc| doc.path.clone())
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        recent.retain(|path| seen.insert(path.clone()));
        recent.truncate(RecentFiles::LIMIT);
        let index = self.index.clone();
        let show_hidden = self.explorer.show_hidden;
        let hidden_files = self.explorer.hidden_files.clone();
        let Some(quick) = self.quick_open.as_mut() else {
            return;
        };
        quick.generation += 1;
        quick.selected = 0;
        let query = quick.input.read(cx).value().to_string();
        if query.trim().is_empty() {
            quick.results = recent;
            quick.task = None;
            cx.notify();
            return;
        }
        quick.results.clear();
        quick.task = None;
        let Some(index) = index else {
            // build_index re-runs this when the index is ready.
            cx.notify();
            return;
        };
        let generation = quick.generation;
        quick.task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let result = cx
                .background_spawn(async move { index.search(&query, show_hidden, &hidden_files) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(quick) = this.quick_open.as_mut()
                    && quick.generation == generation
                {
                    quick.results = result.paths;
                    quick.task = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn close_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(quick) = self.quick_open.take() {
            match quick.previous_focus {
                Some(focus) => focus.focus(window, cx),
                None => self.focus_active_editor(window, cx),
            }
            cx.notify();
        }
    }

    fn confirm_quick_open(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(quick) = self.quick_open.as_ref()
            && let Some((items, filtered)) = &quick.items
        {
            let pick = filtered
                .get(index.unwrap_or(quick.selected))
                .map(|i| items[*i].pick.clone());
            let query = quick.input.read(cx).value().trim().to_string();
            if let Some(Pick::CreateBranch { repo, start }) = &pick
                && query.is_empty()
            {
                // As in VS Code, the name is asked for next.
                let item = PickItem {
                    label: String::new(),
                    detail: String::new(),
                    icon: PickIcon::Lucide(IconName::Plus),
                    keys: Vec::new(),
                    pick: Pick::CreateBranch {
                        repo: repo.clone(),
                        start: start.clone(),
                    },
                };
                self.open_picker(vec![item], "新分支名称".into(), "", window, cx);
                return;
            }
            if let Some(Pick::TagName { repo, commit }) = &pick {
                if query.is_empty() {
                    return;
                }
                // As in VS Code's 创建标签: the name, then an optional message.
                let items = [false, true]
                    .into_iter()
                    .map(|push| PickItem {
                        label: String::new(),
                        detail: String::new(),
                        icon: PickIcon::Lucide(if push {
                            IconName::ArrowUp
                        } else {
                            IconName::Tag
                        }),
                        keys: Vec::new(),
                        pick: Pick::CreateTag {
                            repo: repo.clone(),
                            commit: commit.clone(),
                            name: query.clone(),
                            push,
                        },
                    })
                    .collect();
                self.open_picker(
                    items,
                    "标签说明（可选；填写后创建附注标签）".into(),
                    "",
                    window,
                    cx,
                );
                return;
            }
            if matches!(pick, Some(Pick::Line(None)))
                || (pick.is_none() && quick.outline_watch.is_some())
            {
                return;
            }
            let focus = self
                .quick_open
                .as_ref()
                .and_then(|quick| quick.previous_focus.clone());
            self.quick_open = None;
            match pick {
                Some(Pick::Review { token, index, hunk }) => {
                    self.choose_review(token, index, hunk, window, cx)
                }
                Some(Pick::Jump(target)) => self.jump_to(target, true, window, cx),
                Some(Pick::Heading {
                    outline,
                    block,
                    line,
                    ..
                }) => {
                    if outline.current(self) {
                        if outline.source {
                            self.go_to_line(line, 0, window, cx);
                        } else if let Some((_, md)) = self.active_preview()
                            && md.headings(outline.version).is_some()
                        {
                            md.scroll_to_heading(block);
                        }
                        self.focus_active_editor(window, cx);
                    }
                }
                Some(Pick::DiffJump { target, origin }) => {
                    self.diff_follow_target(origin, target, window, cx)
                }
                Some(Pick::Line(Some((line, column)))) => self.go_to_line(line, column, window, cx),
                Some(Pick::Command(index)) => {
                    let command = &super::commands::COMMANDS[index];
                    let action = (command.action)();
                    self.command_history.retain(|name| *name != command.name);
                    self.command_history.insert(0, command.name);
                    self.command_history.truncate(20);
                    // Restore the focus the panel took, so context-sensitive commands
                    // (editor commands) dispatch where the user was.
                    match focus {
                        Some(focus) => focus.focus(window, cx),
                        None => self.focus_active_editor(window, cx),
                    }
                    window.dispatch_action(action, cx);
                }
                Some(Pick::GitFlow { repo, step }) => {
                    self.focus_active_editor(window, cx);
                    self.scm_git_flow(&repo, step, query, window, cx);
                }
                Some(Pick::Checkout {
                    repo,
                    branch,
                    remote,
                }) => {
                    self.focus_active_editor(window, cx);
                    self.scm_checkout(&repo, branch, remote, window, cx);
                }
                Some(Pick::CreateBranch { repo, start }) => {
                    self.focus_active_editor(window, cx);
                    self.scm_create_branch(&repo, query, start, window, cx);
                }
                Some(Pick::CreateTag {
                    repo,
                    commit,
                    name,
                    push,
                }) => {
                    self.focus_active_editor(window, cx);
                    let operation = workspace_editor_git::WriteOperation::CreateTag {
                        name,
                        commit,
                        message: (!query.is_empty()).then_some(query),
                        push,
                    };
                    self.scm_request_for(&repo, operation, window, cx);
                }
                Some(Pick::StashPush { repo, untracked }) => {
                    self.focus_active_editor(window, cx);
                    let operation = workspace_editor_git::WriteOperation::StashPush {
                        message: query,
                        untracked,
                    };
                    self.scm_request_for(&repo, operation, window, cx);
                }
                Some(Pick::Stash {
                    repo,
                    index,
                    oid,
                    action,
                }) => {
                    self.focus_active_editor(window, cx);
                    self.scm_stash_action(&repo, index, oid, action, window, cx);
                }
                Some(Pick::Revision { slot, revision }) => {
                    // The picker took the keyboard from whatever had it; give that element back
                    // its focus before the comparison panel updates.
                    match focus {
                        Some(focus) => focus.focus(window, cx),
                        None => self.focus_active_editor(window, cx),
                    }
                    self.choose_comparison_revision(slot, revision, window, cx)
                }
                Some(Pick::TagName { .. }) | Some(Pick::Close) | Some(Pick::Line(None)) | None => {
                    self.focus_active_editor(window, cx)
                }
            }
            cx.notify();
            return;
        }
        let path = self
            .quick_open
            .as_ref()
            .and_then(|quick| quick.results.get(index.unwrap_or(quick.selected)).cloned());
        let Some(path) = path else {
            return;
        };
        self.quick_open = None;
        self.open_file(path, self.root.clone(), window, cx);
        cx.notify();
    }

    fn move_quick_open(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.quick_open_len();
        if let Some(quick) = self.quick_open.as_mut()
            && len > 0
        {
            let last = len - 1;
            quick.selected = quick.selected.saturating_add_signed(delta).min(last);
            quick
                .scroll
                .scroll_to_item(quick.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn quick_open_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let Some(quick) = self.quick_open.as_ref() else {
            return div().into_any_element();
        };
        if let Some((items, filtered)) = &quick.items {
            return self.pick_row(&items[filtered[index]], index, index == quick.selected, cx);
        }
        let path = &quick.results[index];
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(SINGLE_LINE, "⏎");
        let directory = path
            .parent()
            .map(|parent| {
                self.root
                    .as_ref()
                    .and_then(|root| parent.strip_prefix(root).ok())
                    .unwrap_or(parent)
                    .to_string_lossy()
                    .replace(SINGLE_LINE, "⏎")
            })
            .unwrap_or_default();
        let selected = index == quick.selected;
        h_flex()
            .id(("quick-open-row", index))
            .test_support()
            .h(theme::QUICK_OPEN_ROW_HEIGHT)
            .w_full()
            .px_2()
            .gap_2()
            .rounded(theme::RADIUS)
            .overflow_hidden()
            .text_size(theme::TEXT_BODY)
            .when(selected, |row| {
                row.bg(colors.selected).text_color(colors.selected_fg)
            })
            .when(!selected, |row| row.hover(|row| row.bg(colors.hover)))
            .child(
                div()
                    .flex_shrink_0()
                    .child(file_icons::icon(file_icons::for_file(&name))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(theme::TEXT_CAPTION)
                            .text_color(if selected {
                                colors.selected_fg
                            } else {
                                colors.muted
                            })
                            .child(directory),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_quick_open(Some(index), window, cx)
            }))
            .into_any_element()
    }

    pub(super) fn render_quick_open(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let quick = self.quick_open.as_ref()?;
        let colors = theme::colors(cx);
        let count = self.quick_open_len();
        let available = window.viewport_size().height
            - theme::TITLE_HEIGHT
            - theme::QUICK_OPEN_TOP
            - theme::QUICK_OPEN_INPUT_HEIGHT
            - theme::ROW_HEIGHT
            - theme::ROW_INSET * 2.;
        let layout = quick
            .anchor
            .map(|anchor| anchored_layout(anchor, window.viewport_size(), count));
        let visible = layout.map_or_else(
            || {
                count.min(
                    ((available / theme::QUICK_OPEN_ROW_HEIGHT).floor() as usize)
                        .clamp(1, theme::QUICK_OPEN_ROWS),
                )
            },
            |layout| layout.visible,
        );
        let query_empty = quick.input.read(cx).value().trim().is_empty();
        let note = if count > 0 {
            None
        } else if quick.items.is_some() {
            Some(quick.empty_note)
        } else if query_empty {
            Some("输入文件名或路径片段")
        } else if self.index.is_none() {
            Some("正在建立文件索引…")
        } else if quick.task.is_some() {
            Some("正在匹配文件…")
        } else {
            Some("没有匹配的文件")
        };
        let panel = v_flex()
            .id("quick-open")
            .test_support()
            .key_context("QuickOpen")
            .w_full()
            .max_w(theme::QUICK_OPEN_WIDTH)
            .min_w_0()
            .overflow_hidden()
            .rounded(theme::RADIUS_OVERLAY)
            .border_1()
            .border_color(colors.card_border)
            .bg(colors.card)
            .shadow(vec![theme::overlay_shadow(colors.shadow)])
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "up" => this.move_quick_open(-1, cx),
                    "down" => this.move_quick_open(1, cx),
                    "enter" => this.confirm_quick_open(None, window, cx),
                    "escape" => this.close_quick_open(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .h(theme::QUICK_OPEN_INPUT_HEIGHT)
                    .flex_shrink_0()
                    .p_2()
                    .border_b_1()
                    .border_color(colors.card_border)
                    .child(Input::new(&quick.input).text_size(theme::TEXT_BODY).small()),
            )
            .when_some(note, |panel, note| {
                panel.child(
                    div()
                        .id("quick-open-note")
                        .aria_label(note)
                        .test_support()
                        .px_3()
                        .h(theme::QUICK_OPEN_EMPTY_HEIGHT)
                        .flex()
                        .items_center()
                        .text_size(theme::TEXT_CAPTION)
                        .text_color(colors.muted)
                        .child(note),
                )
            })
            .when(count > 0, |panel| {
                panel.child(
                    uniform_list(
                        "quick-open-results",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|index| this.quick_open_row(index, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&quick.scroll)
                    .px_1()
                    .h(theme::QUICK_OPEN_ROW_HEIGHT * visible as f32),
                )
            })
            .child(
                h_flex()
                    .id("quick-open-footer")
                    .test_support()
                    .h(theme::ROW_HEIGHT)
                    .flex_shrink_0()
                    .px_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(colors.card_border)
                    .text_size(theme::TEXT_CAPTION)
                    .text_color(colors.muted)
                    .child(
                        div()
                            .id("quick-open-help")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .tooltip(|window, cx| {
                                Tooltip::new("↑↓ 选择 · Enter 打开 · Esc 关闭").build(window, cx)
                            })
                            .child("↑↓ 选择 · Enter 打开 · Esc 关闭"),
                    )
                    .child(
                        div()
                            .id("quick-open-count")
                            .test_support()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .child(format!("{count} 项")),
                    ),
            );
        if let Some(layout) = layout {
            // The backdrop spans the window, so the layout's window coordinates apply as is.
            return Some(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.close_quick_open(window, cx)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(layout.left)
                            .top(layout.top)
                            .w(layout.width)
                            .child(panel),
                    )
                    .into_any_element(),
            );
        }
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .pt(theme::TITLE_HEIGHT + theme::QUICK_OPEN_TOP)
                .px_2()
                .flex()
                .justify_center()
                .items_start()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_quick_open(window, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

/// Where a picker opened from a button lands, in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AnchoredLayout {
    left: Pixels,
    top: Pixels,
    width: Pixels,
    /// Rows of the result list shown (0 when the list is empty and a note is shown instead).
    visible: usize,
}

/// The element a click came from, as the bounds a picker drops down from. A keyboard click
/// knows its element; a pointer click only the point, which stands in for a tiny button.
pub(super) fn picker_anchor(event: &ClickEvent) -> Bounds<Pixels> {
    let point = |position| {
        Bounds::new(
            position,
            size(
                theme::QUICK_OPEN_ANCHOR_POINT,
                theme::QUICK_OPEN_ANCHOR_POINT,
            ),
        )
    };
    match event {
        ClickEvent::Keyboard(event) => event.bounds,
        ClickEvent::Mouse(event) => point(event.up.position),
        ClickEvent::Touch(event) => point(event.position),
    }
}

/// Right-aligns the panel with `anchor` and drops it below, keeping `QUICK_OPEN_EDGE` from the
/// window sides. Without room below for the input, two rows and the footer it opens above.
/// The panel is as wide as the anchor — the field it belongs to — capped at `QUICK_OPEN_WIDTH`.
fn anchored_layout(anchor: Bounds<Pixels>, viewport: Size<Pixels>, count: usize) -> AnchoredLayout {
    let edge = theme::QUICK_OPEN_EDGE;
    let widest = theme::QUICK_OPEN_WIDTH.min((viewport.width - edge * 2.).max(Pixels::ZERO));
    let width = anchor
        .size
        .width
        .max(theme::QUICK_OPEN_ANCHOR_MIN_WIDTH)
        .min(widest);
    let left = (anchor.right() - width)
        .min(viewport.width - width - edge)
        .max(edge);
    let chrome = theme::QUICK_OPEN_INPUT_HEIGHT + theme::ROW_HEIGHT + theme::ROW_INSET * 2.;
    let rows = |available: Pixels| {
        ((available / theme::QUICK_OPEN_ROW_HEIGHT).floor().max(0.) as usize)
            .clamp(1, theme::QUICK_OPEN_ROWS)
    };
    let below = anchor.bottom() + theme::ROW_INSET;
    let below_space = viewport.height - below - chrome;
    let (top, visible) = if below_space >= theme::QUICK_OPEN_ROW_HEIGHT * 2. {
        (below, count.min(rows(below_space)))
    } else {
        let above_space = anchor.top() - theme::ROW_INSET - edge - chrome;
        let visible = count.min(rows(above_space));
        let list = if count > 0 {
            theme::QUICK_OPEN_ROW_HEIGHT * visible as f32
        } else {
            theme::QUICK_OPEN_EMPTY_HEIGHT
        };
        let height = theme::QUICK_OPEN_INPUT_HEIGHT + list + theme::ROW_HEIGHT;
        (
            (anchor.top() - height - theme::ROW_INSET).max(edge),
            visible,
        )
    };
    AnchoredLayout {
        left,
        top,
        width,
        visible,
    }
}

impl Workbench {
    fn pick_row(
        &self,
        item: &PickItem,
        index: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let icon = match item.icon {
            PickIcon::File(icon) => Some(file_icons::icon(icon).into_any_element()),
            PickIcon::Symbol(kind) => {
                let (name, color) = super::navigation::kind_icon(kind, colors);
                Some(
                    gpui_kit::component::Icon::new(name)
                        .size(theme::ICON_SIZE)
                        .text_color(if selected { colors.selected_fg } else { color })
                        .into_any_element(),
                )
            }
            PickIcon::Lucide(name) => Some(
                gpui_kit::component::Icon::new(name)
                    .size(theme::ICON_SIZE)
                    .text_color(if selected {
                        colors.selected_fg
                    } else {
                        colors.muted
                    })
                    .into_any_element(),
            ),
            PickIcon::None => None,
        };
        let query = || {
            self.quick_open
                .as_ref()
                .map(|quick| quick.input.read(cx).value().trim().to_string())
                .unwrap_or_default()
        };
        let label = match &item.pick {
            Pick::CreateBranch { .. } => {
                let query = query();
                if query.is_empty() {
                    "创建新分支…".to_string()
                } else {
                    format!("创建新分支“{query}”")
                }
            }
            Pick::TagName { .. } => {
                let query = query();
                if query.is_empty() {
                    "输入新标签的名称".to_string()
                } else {
                    format!("添加标签“{query}”")
                }
            }
            Pick::CreateTag { name, push, .. } => {
                let kind = if query().is_empty() {
                    "轻量"
                } else {
                    "附注"
                };
                if *push {
                    format!("创建{kind}标签“{name}”并推送到远程")
                } else {
                    format!("创建{kind}标签“{name}”")
                }
            }
            Pick::StashPush { untracked, .. } => {
                let what = if *untracked {
                    "Stash 所有更改（含未跟踪文件）"
                } else {
                    "Stash 更改"
                };
                match query() {
                    query if query.is_empty() => what.to_string(),
                    query => format!("{what}：“{query}”"),
                }
            }
            _ => item.label.clone(),
        };
        let indent = match item.pick {
            Pick::Heading { depth, .. } => theme::TREE_STEP * f32::from(depth - 1),
            _ => Pixels::default(),
        };
        h_flex()
            .id(("pick-row", index))
            .test_support()
            .h(theme::QUICK_OPEN_ROW_HEIGHT)
            .w_full()
            .px_2()
            .gap_2()
            .rounded(theme::RADIUS)
            .overflow_hidden()
            .text_size(theme::TEXT_BODY)
            .when(selected, |row| {
                row.bg(colors.selected).text_color(colors.selected_fg)
            })
            .when(!selected, |row| row.hover(|row| row.bg(colors.hover)))
            .when_some(icon, |row, icon| {
                row.child(div().flex_shrink_0().child(icon))
            })
            .child(
                v_flex()
                    .ml(indent)
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(label.replace(SINGLE_LINE, "⏎")),
                    )
                    .when(!item.detail.is_empty(), |text| {
                        text.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(theme::TEXT_CAPTION)
                                .text_color(if selected {
                                    colors.selected_fg
                                } else {
                                    colors.muted
                                })
                                .child(item.detail.replace(SINGLE_LINE, "⏎")),
                        )
                    }),
            )
            .when(!item.keys.is_empty(), |row| {
                // The keycaps of the command's shortcut, the Welcome page's style.
                row.child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .children(item.keys.iter().map(|key| {
                            div()
                                .min_w(theme::KEYCAP)
                                .h(theme::KEYCAP)
                                .px_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(theme::RADIUS)
                                .bg(colors.keycap)
                                .text_size(theme::TEXT_SECTION)
                                .text_color(if selected {
                                    colors.selected_fg
                                } else {
                                    colors.muted
                                })
                                .child(key.clone())
                        })),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_quick_open(Some(index), window, cx)
            }))
            .into_any_element()
    }
}
