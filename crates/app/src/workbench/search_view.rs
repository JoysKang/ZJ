//! The Search view (⌘⇧F): full-text search across the workspace, laid out like VS Code's —
//! the query with Aa / ab / .* toggles, collapsible "包含的文件" / "排除的文件" globs with the
//! "使用排除设置和忽略文件" switch, then matches grouped by file. File-name search stays on ⌘P.

use super::find_widget::input_history::{HistoryNext, HistoryPrevious, InputHistory};
use super::{
    SINGLE_LINE, Workbench, navigation::Placement, search_replace::ReplaceState, sidebar::chevron,
};
use crate::replace::{Finder, Query};
use crate::text_search::{self, FileMatches, Matcher, Options, Progress};
use crate::{file_icons, theme};
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        switch::Switch,
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Typing settles for this long before a search starts.
const DEBOUNCE: Duration = Duration::from_millis(250);
/// The glob lists grow up to this many lines, then scroll.
const GLOB_ROWS: usize = 4;
/// Typing in 排除的文件 settles for this long before it is saved.
const EXCLUDE_SAVE_DELAY: Duration = Duration::from_secs(1);
/// How often a running search hands its results to the view.
const POLL: Duration = Duration::from_millis(100);

gpui_kit::actions!(
    search,
    [
        FocusSearchResults,
        SearchResultsNext,
        SearchResultsPrevious,
        SearchResultsOpen,
        SearchResultsExpand,
        SearchResultsCollapse,
        SearchQueryFocus
    ]
);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("alt-up", HistoryPrevious, Some("SearchQuery > Input")),
        KeyBinding::new("alt-down", HistoryNext, Some("SearchQuery > Input")),
        KeyBinding::new("alt-up", HistoryPrevious, Some("SearchReplace > Input")),
        KeyBinding::new("alt-down", HistoryNext, Some("SearchReplace > Input")),
        KeyBinding::new("alt-up", HistoryPrevious, Some("FindWidget > Input")),
        KeyBinding::new("alt-down", HistoryNext, Some("FindWidget > Input")),
        KeyBinding::new("down", FocusSearchResults, Some("SearchQuery > Input")),
        KeyBinding::new("down", SearchResultsNext, Some("SearchResults")),
        KeyBinding::new("up", SearchResultsPrevious, Some("SearchResults")),
        KeyBinding::new("enter", SearchResultsOpen, Some("SearchResults")),
        KeyBinding::new("right", SearchResultsExpand, Some("SearchResults")),
        KeyBinding::new("left", SearchResultsCollapse, Some("SearchResults")),
        KeyBinding::new("escape", SearchQueryFocus, Some("SearchResults")),
    ]
}

struct SearchSelection {
    path: PathBuf,
    line: Option<u32>,
}

#[derive(Clone, Copy)]
enum SearchRow {
    File(usize),
    Line(usize, usize),
}

pub(super) struct SearchState {
    pub query: Entity<InputState>,
    query_history: InputHistory,
    scope: Option<(PathBuf, Options)>,
    stats: text_search::SearchStats,
    details_open: bool,
    /// Glob lists: they wrap and grow to a few lines, ⏎ searches (⇧⏎ breaks the line, which
    /// separates like a comma).
    pub include: Entity<TextareaState>,
    pub exclude: Entity<TextareaState>,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub results: Vec<FileMatches>,
    pub collapsed: HashSet<PathBuf>,
    rows: Vec<SearchRow>,
    selection: Option<SearchSelection>,
    focus: FocusHandle,
    pub matches: usize,
    truncated: bool,
    /// Excludes off and too many ignored files: some were not searched.
    files_capped: bool,
    /// Saves 排除的文件 to the settings a moment after typing stops.
    exclude_save: Option<Task<()>>,
    error: Option<String>,
    running: bool,
    /// A search was asked for before the file index existed.
    waiting_for_index: bool,
    generation: u64,
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    pub replace: ReplaceState,
    /// The running search compiled for replacing (`finder`) and for searching a rewritten
    /// file again (`matcher`).
    pub finder: Option<Arc<Finder>>,
    pub matcher: Option<Arc<Matcher>>,
    _subscriptions: Vec<Subscription>,
}

impl SearchState {
    pub fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索"));
        let globs =
            |placeholder: &'static str, value: String, window: &mut Window, cx: &mut App| {
                cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(1, GLOB_ROWS)
                        .submit_on_enter(true)
                        .placeholder(placeholder)
                        .default_value(value)
                })
            };
        let include = globs("例如 *.py, ./src, **/tests", String::new(), window, cx);
        // Starts with the usual folders to skip (kept in the settings); the user edits it.
        let saved = cx
            .global::<crate::settings::Settings>()
            .search_exclude
            .clone();
        let exclude = globs("例如 .venv, *.min.js", saved, window, cx);
        fn rerun<T>(
            this: &mut Workbench,
            _: &Entity<T>,
            event: &InputEvent,
            window: &mut Window,
            cx: &mut Context<Workbench>,
        ) {
            match event {
                InputEvent::Change => {
                    this.search.replace.summary = None;
                    this.schedule_search(DEBOUNCE, window, cx)
                }
                InputEvent::PressEnter { .. } => this.schedule_search(Duration::ZERO, window, cx),
                _ => {}
            }
        }
        let subscriptions = vec![
            cx.subscribe(
                &query,
                |this: &mut Workbench, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.search.query_history.remember(&input.read(cx).value());
                    }
                },
            ),
            cx.subscribe_in(&query, window, rerun),
            cx.subscribe_in(&include, window, rerun),
            cx.subscribe_in(&exclude, window, rerun),
            cx.subscribe_in(&exclude, window, |this, input, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.save_exclude_later(input.read(cx).value().to_string(), window, cx);
                }
            }),
        ];
        Self {
            query,
            query_history: InputHistory::default(),
            scope: None,
            stats: text_search::SearchStats::default(),
            details_open: false,
            include,
            exclude,
            case_sensitive: false,
            whole_word: false,
            regex: false,
            results: Vec::new(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            selection: None,
            focus: cx.focus_handle(),
            matches: 0,
            truncated: false,
            files_capped: false,
            exclude_save: None,
            error: None,
            running: false,
            waiting_for_index: false,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            task: None,
            scroll: UniformListScrollHandle::new(),
            replace: ReplaceState::new(window, cx),
            finder: None,
            matcher: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn rebuild_rows(&mut self) {
        self.rows.clear();
        for (f, file) in self.results.iter().enumerate() {
            self.rows.push(SearchRow::File(f));
            if !self.collapsed.contains(&file.path) {
                self.rows
                    .extend((0..file.lines.len()).map(|l| SearchRow::Line(f, l)));
            }
        }
        if self.selected_row().is_none() {
            self.selection = None;
        }
    }

    fn row_is_selected(&self, row: SearchRow) -> bool {
        let Some(selected) = &self.selection else {
            return false;
        };
        let (file, line) = match row {
            SearchRow::File(file) => (file, None),
            SearchRow::Line(file, line) => (file, Some(self.results[file].lines[line].line)),
        };
        self.results[file].path == selected.path && line == selected.line
    }

    fn selected_row(&self) -> Option<usize> {
        self.selection.as_ref()?;
        self.rows.iter().position(|row| self.row_is_selected(*row))
    }

    fn select_row(&mut self, index: usize) {
        if let Some(row) = self.rows.get(index) {
            let (file, line) = match *row {
                SearchRow::File(file) => (file, None),
                SearchRow::Line(file, line) => (file, Some(self.results[file].lines[line].line)),
            };
            self.selection = Some(SearchSelection {
                path: self.results[file].path.clone(),
                line,
            });
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }
}

impl Drop for SearchState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Workbench {
    /// ⌘⇧F: the Search view with the query focused (and the selection, if any, as the query).
    /// Returns whether the query changed, so a caller that also changed the scope runs once.
    pub(super) fn find_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.search
            .query_history
            .remember(&self.search.query.read(cx).value());
        let selected = self
            .active_editor()
            .map(|editor| editor.read(cx).selected_text().to_string());
        let changed = if let Some(text) = selected.filter(|t| !t.is_empty() && !t.contains('\n')) {
            let changed = self.search.query.read(cx).value().as_ref() != text.as_str();
            self.search
                .query
                .update(cx, |input, cx| input.set_value(text, window, cx));
            changed
        } else {
            false
        };
        self.open_search(window, cx);
        if changed {
            // `set_value` does not emit Change; run the query that is now shown.
            self.schedule_search(Duration::ZERO, window, cx);
        }
        changed
    }

    /// Reopening ordinary search replaces the query on typing, without reusing replace mode.
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .query_history
            .remember(&self.search.query.read(cx).value());
        self.sidebar = super::Sidebar::Search;
        self.sidebar_visible = true;
        self.search.replace.expanded = false;
        self.search.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.remember_layout(true, cx);
        cx.notify();
    }

    /// The Explorer's 「在文件夹中查找」: the Search view limited to `folder` (all files for
    /// the root), the query focused.
    pub(super) fn find_in_folder(
        &mut self,
        folder: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let include = self
            .root
            .as_deref()
            .and_then(|root| folder.strip_prefix(root).ok())
            .filter(|relative| !relative.as_os_str().is_empty())
            .map(|relative| crate::text_search::folder_pattern(&relative.to_string_lossy()))
            .unwrap_or_default();
        self.search
            .include
            .update(cx, |input, cx| input.set_value(include, window, cx));
        // `set_value` emits no Change: run the search for the new scope even when the query
        // itself did not change (for example, finding in the workspace root clears the glob).
        if !self.find_in_files(window, cx) {
            self.schedule_search(Duration::ZERO, window, cx);
        }
    }

    fn recall_search_input(&mut self, previous: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .search
            .replace
            .input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            self.search
                .replace
                .history
                .recall(previous, &self.search.replace.input, window, cx);
        } else {
            self.search
                .query_history
                .recall(previous, &self.search.query, window, cx);
            // Invalidate old replace targets synchronously, before the Change event is delivered.
            self.schedule_search(DEBOUNCE, window, cx);
        }
    }

    /// Keeps 排除的文件 for the next session and new windows, once typing has paused.
    fn save_exclude_later(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search.exclude_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(EXCLUDE_SAVE_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if cx.global::<crate::settings::Settings>().search_exclude != value {
                    this.change_settings(window, cx, |s| s.search_exclude = value);
                }
            });
        }));
    }

    fn search_options(&self, cx: &App) -> Options {
        let search = &self.search;
        Options {
            pattern: search.query.read(cx).value().to_string(),
            case_sensitive: search.case_sensitive,
            whole_word: search.whole_word,
            regex: search.regex,
            include: search.include.read(cx).value().to_string(),
            exclude: search.exclude.read(cx).value().to_string(),
            use_excludes: cx.global::<crate::settings::Settings>().search_use_excludes,
            show_hidden: self.explorer.show_hidden,
            hidden_files: cx
                .global::<crate::settings::Settings>()
                .hidden_files
                .clone(),
        }
    }

    /// Starts a new search after `delay`, cancelling the running one.
    pub(super) fn schedule_search(
        &mut self,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = &mut self.search;
        search.cancel.store(true, Ordering::Relaxed);
        search.cancel = Arc::new(AtomicBool::new(false));
        search.generation += 1;
        search.task = None;
        search.error = None;
        search.waiting_for_index = false;
        // Results and replace targets must belong to the query currently shown, even if invalid.
        search.results.clear();
        search.rows.clear();
        search.selection = None;
        search.matches = 0;
        search.finder = None;
        search.matcher = None;
        search.truncated = false;
        search.files_capped = false;
        search.stats = text_search::SearchStats::default();
        search.scope = None;
        search.running = false;
        let options = self.search_options(cx);
        let Some(root) = self.root.clone() else {
            cx.notify();
            return;
        };
        if options.pattern.is_empty() {
            cx.notify();
            return;
        }
        self.search.scope = Some((root.clone(), options.clone()));
        let matcher = match Matcher::new(&options) {
            Ok(matcher) => Arc::new(matcher),
            Err(error) => {
                self.search.error = Some(error);
                self.search.running = false;
                cx.notify();
                return;
            }
        };
        self.search.matcher = Some(matcher.clone());
        self.search.finder = Finder::new(&Query {
            pattern: options.pattern.clone(),
            case_sensitive: options.case_sensitive,
            whole_word: options.whole_word,
            regex: options.regex,
        })
        .ok()
        .map(Arc::new);
        let index = self.index.clone();
        // The index lists the files to search (with excludes off, before the ignored ones).
        if index.is_none() {
            // build_index starts the search once the file list exists.
            self.search.waiting_for_index = true;
            self.search.running = true;
            cx.notify();
            return;
        }
        let generation = self.search.generation;
        let cancel = self.search.cancel.clone();
        let progress = Arc::new(Progress::default());
        self.search.running = true;
        self.search.task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let worker = progress.clone();
            let stop = cancel.clone();
            std::thread::spawn(move || {
                let indexed: Vec<PathBuf> = index
                    .iter()
                    .flat_map(|index| index.paths())
                    .filter_map(|p| p.strip_prefix(&root).ok().map(PathBuf::from))
                    .collect();
                worker.index_incomplete.store(
                    index.iter().any(|index| index.incomplete),
                    Ordering::Relaxed,
                );
                let files = if options.use_excludes {
                    text_search::filter_with_progress(indexed, &matcher, true, &worker)
                } else {
                    let (all, complete) =
                        text_search::walk_all(&root, indexed, text_search::MAX_WALK_FILES, &stop);
                    worker.files_capped.store(!complete, Ordering::Relaxed);
                    text_search::filter_with_progress(all, &matcher, false, &worker)
                };
                text_search::run(&root, files, &matcher, &worker, &stop);
            });
            let mut first = true;
            loop {
                cx.background_executor().timer(POLL).await;
                let done = progress.done.load(Ordering::Relaxed);
                let fresh: Vec<FileMatches> =
                    std::mem::take(&mut *progress.results.lock().unwrap());
                let alive = this
                    .update(cx, |this, cx| {
                        let search = &mut this.search;
                        if search.generation != generation {
                            return false;
                        }
                        if first {
                            search.results.clear();
                            search.collapsed.clear();
                            search.scroll = UniformListScrollHandle::new();
                            first = false;
                        }
                        search.results.extend(fresh);
                        search.results.sort_by(|a, b| a.relative.cmp(&b.relative));
                        search.matches = progress.matches.load(Ordering::Relaxed);
                        search.truncated = progress.truncated.load(Ordering::Relaxed);
                        search.files_capped = progress.files_capped.load(Ordering::Relaxed);
                        search.running = !done;
                        search.stats = progress.snapshot();
                        search.rebuild_rows();
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if done || !alive {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn search_scope_details(&self) -> Vec<String> {
        let Some((root, options)) = &self.search.scope else {
            return vec!["输入查询后可查看搜索范围。".into()];
        };
        let stats = &self.search.stats;
        let mut lines = vec![
            format!("根目录：{}", root.display()),
            format!("包含：{}", if options.include.is_empty() { "所有候选文件" } else { &options.include }),
            format!("排除：{}", if options.exclude.is_empty() { "无" } else { &options.exclude }),
            format!("忽略规则：{}；名称隐藏规则：{}", if options.use_excludes { ".gitignore 与默认目录排除" } else { "关闭" }, if options.use_excludes && !options.show_hidden { "启用" } else { "关闭" }),
            format!("候选 {}；范围过滤 {}；已搜索文本 {}；尚未处理 {}", stats.candidates, stats.filtered, stats.searched, stats.unprocessed()),
            format!("跳过 {}：无法打开 {}，读取或元数据失败 {}，非普通文件 {}，超过 2 MiB {}，二进制 {}", stats.skipped(), stats.open_failed, stats.read_failed, stats.not_regular, stats.too_large, stats.binary),
            "预算：每文件 2 MiB；最多 10,000 个匹配；关闭忽略规则时额外遍历最多 200,000 个文件。.git 与遍历中的符号链接不进入范围。".into(),
            "范围过滤计数只涵盖已枚举候选；索引已排除的目录、忽略文件和遍历失败的目录不计数。大文件可单独打开后查找。".into(),
        ];
        if stats.index_incomplete {
            lines.push("路径索引已达上限，搜索范围不完整。".into());
        }
        if self.search.files_capped {
            lines.push("额外遍历已达文件上限，搜索范围不完整。".into());
        }
        if self.search.truncated {
            lines.push("匹配已达结果上限，剩余候选未完成搜索。".into());
        }
        lines
    }

    /// The file index arrived after a search was asked for.
    pub(super) fn resume_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.waiting_for_index {
            self.schedule_search(Duration::ZERO, window, cx);
        }
    }

    pub(super) fn open_match(
        &mut self,
        file: usize,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.search.results.get(file) else {
            return;
        };
        let path = found.path.clone();
        let Some(line) = found.lines.get(line) else {
            return;
        };
        let place = Placement::Point {
            line: line.line,
            column: line.column,
            len: line.len,
            viewport_y: Some(theme::SEARCH_RESULT_TOP),
            center: false,
        };
        self.remember(cx);
        self.go(path, place, window, cx);
    }

    fn focus_search_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.rows.is_empty() {
            return;
        }
        let index = self.search.selected_row().unwrap_or(0);
        self.search.select_row(index);
        self.search.focus.focus(window, cx);
        cx.notify();
    }

    fn move_search_result(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.search.rows.is_empty() {
            let index = self
                .search
                .selected_row()
                .unwrap_or(0)
                .saturating_add_signed(delta)
                .min(self.search.rows.len() - 1);
            self.search.select_row(index);
            cx.notify();
        }
    }

    fn expand_search_result(&mut self, expand: bool, cx: &mut Context<Self>) {
        let Some(index) = self.search.selected_row() else {
            return;
        };
        let file = match self.search.rows[index] {
            SearchRow::File(file) => {
                let path = self.search.results[file].path.clone();
                if expand {
                    if !self.search.collapsed.remove(&path)
                        && matches!(self.search.rows.get(index + 1), Some(SearchRow::Line(f, _)) if *f == file)
                    {
                        self.search.select_row(index + 1);
                    }
                } else {
                    self.search.collapsed.insert(path);
                }
                self.search.rebuild_rows();
                cx.notify();
                return;
            }
            SearchRow::Line(file, _) if !expand => file,
            SearchRow::Line(_, _) => return,
        };
        if let Some(parent) = self
            .search
            .rows
            .iter()
            .position(|row| matches!(row, SearchRow::File(f) if *f == file))
        {
            self.search.select_row(parent);
            cx.notify();
        }
    }

    fn activate_search_result(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.search.rows.get(index).copied() else {
            return;
        };
        self.search.select_row(index);
        match row {
            SearchRow::File(file) => {
                let path = self.search.results[file].path.clone();
                if !self.search.collapsed.remove(&path) {
                    self.search.collapsed.insert(path);
                }
                self.search.rebuild_rows();
                self.search.focus.focus(window, cx);
                cx.notify();
            }
            SearchRow::Line(file, line) => {
                if self.search.replace.expanded {
                    self.preview_replace(file, window, cx);
                } else {
                    self.open_match(file, line, window, cx);
                }
            }
        }
    }

    fn toggle_option(
        &mut self,
        which: fn(&mut SearchState) -> &mut bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flag = which(&mut self.search);
        *flag = !*flag;
        self.schedule_search(Duration::ZERO, window, cx);
    }

    fn option_button(
        &self,
        id: &'static str,
        icon: IconName,
        label: &'static str,
        on: bool,
        which: fn(&mut SearchState) -> &mut bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .small()
            .ghost()
            .icon(icon)
            .selected(on)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_option(which, window, cx)))
    }

    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let search = &self.search;
        let use_excludes = cx.global::<crate::settings::Settings>().search_use_excludes;
        let query_options = h_flex()
            .gap_1()
            .child(
                Button::new("search-query-history")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronUp)
                    .tooltip("查询历史（⌥↑ / ⌥↓）")
                    .accessibility_label("查询历史（⌥↑ / ⌥↓）")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.search
                            .query
                            .update(cx, |input, cx| input.focus(window, cx));
                        this.recall_search_input(true, window, cx);
                    })),
            )
            .child(self.option_button(
                "search-case",
                IconName::CaseSensitive,
                "区分大小写",
                search.case_sensitive,
                |s| &mut s.case_sensitive,
                cx,
            ))
            .child(self.option_button(
                "search-word",
                IconName::WholeWord,
                "全字匹配",
                search.whole_word,
                |s| &mut s.whole_word,
                cx,
            ))
            .child(self.option_button(
                "search-regex",
                IconName::Regex,
                "使用正则表达式",
                search.regex,
                |s| &mut s.regex,
                cx,
            ));
        let label = |text: &'static str| {
            div()
                .pt_1()
                .text_size(theme::TEXT_SECTION)
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.muted)
                .child(text)
        };
        let summary = if let Some(error) = &search.error {
            Some((error.clone(), colors.deleted))
        } else if search.query.read(cx).value().is_empty() {
            None
        } else if search.running && search.results.is_empty() {
            Some(("正在搜索…".into(), colors.muted))
        } else if search.results.is_empty() && search.replace.summary.is_some() {
            // Everything was replaced; the replace summary says so.
            None
        } else if search.results.is_empty() && search.files_capped {
            Some((
                "未找到结果。被忽略的文件太多，只搜索了其中一部分".into(),
                colors.muted,
            ))
        } else if search.results.is_empty() {
            Some(("未找到结果。请检查排除设置和忽略文件".into(), colors.muted))
        } else {
            Some((
                format!(
                    "{} 个文件中有 {} 个结果{}{}",
                    search.results.len(),
                    search.matches,
                    if search.truncated {
                        "（结果过多，只显示前 10,000 个）"
                    } else if search.running {
                        "，仍在搜索…"
                    } else {
                        ""
                    },
                    if search.files_capped {
                        "。被忽略的文件太多，只搜索了其中一部分"
                    } else {
                        ""
                    }
                ),
                colors.muted,
            ))
        };
        let replace = &search.replace;
        let preserve_case = Button::new("search-preserve-case")
            .small()
            .ghost()
            .icon(IconName::CaseUpper)
            .selected(replace.preserve_case)
            .tooltip("保留大小写")
            .accessibility_label("保留大小写")
            .on_click(cx.listener(|this, _, _, cx| {
                this.search.replace.preserve_case = !this.search.replace.preserve_case;
                cx.notify();
            }));
        let replace_all = Button::new("search-replace-all")
            .small()
            .ghost()
            .icon(IconName::ReplaceAll)
            .tooltip(if replace.running {
                "正在替换，请稍候"
            } else if search.results.is_empty() {
                "没有可替换的搜索结果"
            } else {
                "替换所有搜索结果"
            })
            .accessibility_label("替换所有搜索结果")
            .disabled(search.results.is_empty() || replace.running)
            .on_click(cx.listener(|this, _, window, cx| this.confirm_replace_all(window, cx)));
        let replace_label = if replace.expanded {
            "收起替换"
        } else {
            "展开替换"
        };
        let toggle_replace = Button::new("search-toggle-replace")
            .small()
            .ghost()
            .icon(if replace.expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .tooltip(replace_label)
            .accessibility_label(replace_label)
            .on_click(cx.listener(|this, _, window, cx| {
                this.search.replace.expanded = !this.search.replace.expanded;
                let input = if this.search.replace.expanded {
                    &this.search.replace.input
                } else {
                    &this.search.query
                };
                input.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }));
        let inputs = v_flex()
            .gap_1()
            .child(
                h_flex()
                    .debug_selector(|| "search-query".into())
                    .key_context("SearchQuery")
                    .gap_1()
                    .child(toggle_replace)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&search.query)
                                .text_size(theme::TEXT_BODY)
                                .small()
                                .suffix(query_options),
                        ),
                    ),
            )
            .when(replace.expanded, |inputs| {
                inputs.child(
                    h_flex()
                        .key_context("SearchReplace")
                        .gap_1()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&replace.input)
                                    .text_size(theme::TEXT_BODY)
                                    .small()
                                    .suffix(preserve_case),
                            ),
                        )
                        .child(
                            Button::new("search-replace-history")
                                .small()
                                .ghost()
                                .icon(IconName::ChevronUp)
                                .tooltip("替换历史（⌥↑ / ⌥↓）")
                                .accessibility_label("替换历史（⌥↑ / ⌥↓）")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.search
                                        .replace
                                        .input
                                        .update(cx, |input, cx| input.focus(window, cx));
                                    this.recall_search_input(true, window, cx);
                                })),
                        )
                        .child(replace_all),
                )
            });
        let replace_summary = replace.summary.clone().map(|(text, warn)| {
            h_flex()
                .gap_1()
                .pt_1()
                .text_size(theme::TEXT_CAPTION)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if warn { colors.deleted } else { colors.muted })
                        .child(text),
                )
                .when(replace.has_undo(), |row| {
                    row.child(
                        Button::new("search-undo-replace")
                            .xsmall()
                            .ghost()
                            .label("撤销")
                            .disabled(replace.running)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.undo_replace(window, cx)),
                            ),
                    )
                })
        });
        v_flex()
            .size_full()
            .min_h_0()
            .on_action(cx.listener(|this, _: &HistoryPrevious, window, cx| this.recall_search_input(true, window, cx)))
            .on_action(cx.listener(|this, _: &HistoryNext, window, cx| this.recall_search_input(false, window, cx)))
            .on_action(cx.listener(|this, _: &FocusSearchResults, window, cx| this.focus_search_results(window, cx)))
            .on_action(cx.listener(|this, _: &SearchResultsNext, _, cx| this.move_search_result(1, cx)))
            .on_action(cx.listener(|this, _: &SearchResultsPrevious, _, cx| this.move_search_result(-1, cx)))
            .on_action(cx.listener(|this, _: &SearchResultsExpand, _, cx| this.expand_search_result(true, cx)))
            .on_action(cx.listener(|this, _: &SearchResultsCollapse, _, cx| this.expand_search_result(false, cx)))
            .on_action(cx.listener(|this, _: &SearchResultsOpen, window, cx| {
                if let Some(index) = this.search.selected_row() {
                    this.activate_search_result(index, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SearchQueryFocus, window, cx| {
                this.search.query.update(cx, |input, cx| input.focus(window, cx));
            }))
            .child(
                v_flex()
                    .px(theme::TREE_BASE)
                    .pb_1()
                    .gap_1()
                    .flex_shrink_0()
                    .child(inputs)
                    .child(label("包含的文件"))
                            .child(
                                div()
                                    .debug_selector(|| "search-include".into())
                                    .child(
                                        Textarea::new(&search.include).text_size(theme::TEXT_BODY)
                                            .small()
                                            .line_height(theme::SEARCH_GLOB_LINE),
                                    ),
                            )
                            .child(label("排除的文件"))
                            .child(
                                // Kit's textarea takes no suffix: the switch sits over its top
                                // right corner, the text keeps clear of it.
                                div()
                                    .debug_selector(|| "search-exclude".into())
                                    .relative()
                                    .child(
                                        Textarea::new(&search.exclude).text_size(theme::TEXT_BODY)
                                            .small()
                                            .line_height(theme::SEARCH_GLOB_LINE)
                                            .pr(theme::SEARCH_SWITCH_GUTTER),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| "search-use-excludes".into())
                                            .absolute()
                                            .top(theme::SEARCH_SWITCH_INSET_Y)
                                            .right(theme::SEARCH_SWITCH_INSET_X)
                                            .child(
                                        Switch::new("search-use-excludes")
                                            .xsmall()
                                            .checked(use_excludes)
                                            .tooltip(if use_excludes {
                                                "跳过忽略的文件（已开启）：不搜 .gitignore 忽略的文件和 .venv、node_modules 等目录"
                                            } else {
                                                "跳过忽略的文件（已关闭）：搜索所有文件"
                                            })
                                            .on_click(cx.listener(|this, on: &bool, window, cx| {
                                                let on = *on;
                                                // The settings observer re-runs a shown query.
                                                this.change_settings(window, cx, |s| {
                                                    s.search_use_excludes = on
                                                });
                                            })),
                                            ),
                                    ),
                            )
                    .when_some(summary, |panel, (text, color)| {
                        panel.child(
                            div()
                                .pt_1()
                                .text_size(theme::TEXT_CAPTION)
                                .text_color(color)
                                .child(text),
                        )
                    })
                    .child(
                        Button::new("search-scope-details")
                            .small()
                            .ghost()
                            .label(format!("搜索范围与跳过原因（{}）", search.stats.skipped()))
                            .selected(search.details_open)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search.details_open = !this.search.details_open;
                                cx.notify();
                            })),
                    )
                    .when(search.details_open, |panel| {
                        panel.child(v_flex().id("search-scope-content").max_h(theme::SEARCH_GLOB_LINE * (GLOB_ROWS * 2) as f32).overflow_y_scroll().gap_1().children(self.search_scope_details().into_iter().map(|line| {
                            div().text_size(theme::TEXT_CAPTION).text_color(colors.muted).child(line)
                        })))
                    })
                    .children(replace_summary),
            )
            .child(
                v_flex()
                    .id("search-result-tree")
                    .track_focus(&search.focus)
                    .key_context("SearchResults")
                    .role(Role::Tree)
                    .aria_label("搜索结果")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        uniform_list(
                            "search-results",
                            search.rows.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|index| this.search_row(index, cx)).collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&search.scroll)
                        .flex_1()
                        .w_full(),
                    ),
            )
            .into_any_element()
    }

    /// Buttons shown while a row is hovered (VS Code's inline actions).
    fn row_actions(&self, group: SharedString, buttons: Vec<Button>) -> AnyElement {
        h_flex()
            .flex_shrink_0()
            .gap_1()
            .invisible()
            .group_hover(group, |actions| actions.visible())
            // The row's own click must not fire under the buttons.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(buttons)
            .into_any_element()
    }

    fn row_button(id: (&'static str, usize), icon: IconName, label: &'static str) -> Button {
        Button::new(id)
            .xsmall()
            .ghost()
            .icon(icon)
            .tooltip(label)
            .accessibility_label(label)
    }

    fn search_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let group: SharedString = format!("search-row-{index}").into();
        let replacing = self.search.replace.expanded;
        let busy = self.search.replace.running;
        let selected = self.search.row_is_selected(self.search.rows[index]);
        let base = h_flex()
            .id(("search-row", index))
            .test_support()
            .group(group.clone())
            .w_full()
            .h(theme::ROW_HEIGHT)
            .pr_2()
            .gap_1()
            .rounded(theme::RADIUS)
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(theme::TEXT_BODY)
            .cursor_pointer()
            .aria_selected(selected)
            .when(selected, |row| {
                row.bg(colors.selected).text_color(colors.selected_fg)
            })
            .when(!selected, |row| row.hover(|row| row.bg(colors.hover)));
        // Secondary text on the selected row switches to `selected_fg` for contrast.
        let secondary = if selected {
            colors.selected_fg
        } else {
            colors.muted
        };
        let row = match self.search.rows[index] {
            SearchRow::File(f) => {
                let file = &self.search.results[f];
                let name = file
                    .relative
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .replace(SINGLE_LINE, "⏎");
                let folder = file
                    .relative
                    .parent()
                    .map(|p| p.to_string_lossy().replace(SINGLE_LINE, "⏎"))
                    .unwrap_or_default();
                let expanded = !self.search.collapsed.contains(&file.path);
                let mut buttons = Vec::new();
                if replacing {
                    buttons.push(
                        Self::row_button(
                            ("search-file-replace", f),
                            IconName::ReplaceAll,
                            "替换此文件中的所有结果",
                        )
                        .disabled(busy)
                        .on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.replace_file(f, window, cx)
                            }),
                        ),
                    );
                }
                buttons.push(
                    Self::row_button(
                        ("search-file-ignore", f),
                        IconName::Close,
                        "从搜索结果中移除此文件",
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.ignore_file(f, cx))),
                );
                base.pl(theme::ROW_INSET)
                    .role(Role::TreeItem)
                    .aria_label(format!(
                        "{} · {} 个结果",
                        file.relative.display(),
                        file.count
                    ))
                    .child(chevron(expanded, secondary))
                    .child(file_icons::icon(file_icons::for_file(&name)))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_size(theme::TEXT_CAPTION)
                            .text_color(secondary)
                            .child(folder),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_1()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .children(buttons),
                    )
                    .child(super::scm::count_badge(file.count, secondary))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_search_result(index, window, cx);
                    }))
            }
            SearchRow::Line(f, l) => {
                let line = &self.search.results[f].lines[l];
                let found = HighlightStyle {
                    background_color: Some(colors.find_match),
                    ..Default::default()
                };
                let text = if replacing {
                    // The match struck through in red, then the replacement in green.
                    let (text, removed, added) =
                        self.replace_preview(&line.preview, &line.ranges, cx);
                    let removed_style = HighlightStyle {
                        background_color: Some(colors.diff_deleted_text),
                        strikethrough: Some(StrikethroughStyle {
                            thickness: theme::STRIKE,
                            color: Some(colors.foreground),
                        }),
                        ..Default::default()
                    };
                    let added_style = HighlightStyle {
                        background_color: Some(colors.diff_added_text),
                        ..Default::default()
                    };
                    let mut runs: Vec<(std::ops::Range<usize>, HighlightStyle)> = removed
                        .into_iter()
                        .map(|r| (r, removed_style))
                        .chain(added.into_iter().map(|r| (r, added_style)))
                        .filter(|(r, _)| r.start < r.end)
                        .collect();
                    runs.sort_by_key(|(r, _)| r.start);
                    StyledText::new(text).with_highlights(runs)
                } else {
                    StyledText::new(line.preview.clone()).with_highlights(
                        line.ranges
                            .iter()
                            .filter(|r| r.start < r.end)
                            .map(|r| (r.clone(), found)),
                    )
                };
                let mut buttons = Vec::new();
                if replacing {
                    buttons.push(
                        Self::row_button(("search-line-replace", index), IconName::Replace, "替换")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.replace_line(f, l, window, cx)
                            })),
                    );
                }
                buttons.push(
                    Self::row_button(
                        ("search-line-ignore", index),
                        IconName::Close,
                        "从搜索结果中移除此行",
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.ignore_line(f, l, cx))),
                );
                base.pl(theme::TREE_BASE + theme::TREE_STEP * 3.)
                    .role(Role::TreeItem)
                    .aria_label(format!("第 {} 行：{}", line.line + 1, line.preview))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(text),
                    )
                    .child(self.row_actions(group, buttons))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_search_result(index, window, cx);
                    }))
            }
        };
        div()
            .w_full()
            .px(theme::ROW_INSET)
            .child(row)
            .into_any_element()
    }
}
