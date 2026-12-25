//! Go to definition (⌘-click, F12), go to symbol in file (⌘⇧O), find references (⇧F12) and
//! back / forward (⌃- / ⌃⇧-), without language servers: tree-sitter queries in
//! [`crate::symbols`] plus the lazily built [`SymbolIndex`]. All parsing runs off the UI thread.

use super::quick_open::{Pick, PickIcon, PickItem};
use super::{Pane, Workbench};
use crate::{
    imports,
    symbol_index::{self, Location, SymbolIndex},
    symbols::{self, Kind, Local},
    theme,
};
use gpui_kit::{
    assets::IconName,
    component::input::{DefinitionProvider, EditorState, Rope, RopeExt, ShowDocumentHandler},
    *,
};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const MAX_TARGETS: usize = 50;
/// How many third-party files one jump may read while looking for the definition.
const MAX_EXTERNAL_FILES: usize = 16;
/// How many modules of a Python package the jump may read when the package entry re-exports.
const MAX_PACKAGE_FILES: usize = 32;
const MAX_REFERENCES: usize = 500;
const MAX_HISTORY: usize = 50;
/// A definition asked for while the workspace index is being built waits this long for it,
/// checking this often, rather than answering "nothing".
pub(super) const INDEX_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
pub(super) const INDEX_POLL: std::time::Duration = std::time::Duration::from_millis(100);
/// A window left inactive this long releases its workspace symbol index (a few MB); the next
/// jump builds it again in the background, as on first use. One-shot, only while it exists.
pub(super) const SYMBOL_INDEX_IDLE_RELEASE: std::time::Duration =
    std::time::Duration::from_secs(30 * 60);
const URI_PREFIX: &str = "zj-nav:";

gpui_kit::actions!(
    workspace,
    [
        GoToSymbol,
        GoToLine,
        NextConflict,
        PreviousConflict,
        FindReferences,
        NavigateBack,
        NavigateForward
    ]
);

/// `:12` or `:12:5` (also `:12,5`) in the command center: 1-based line and optional column.
/// `None` for anything else, including 0.
pub(super) fn parse_line_query(query: &str) -> Option<(u32, Option<u32>)> {
    let query = query.trim();
    let (line, column) = match query.split_once([':', ',']) {
        Some((line, column)) => (line.trim(), Some(column.trim())),
        None => (query, None),
    };
    let number = |text: &str| text.parse::<u32>().ok().filter(|n| *n > 0);
    let line = number(line)?;
    match column {
        None => Some((line, None)),
        Some(column) => Some((line, Some(number(column)?))),
    }
}

/// A place to jump to; `column` and `len` are bytes in the line.
#[derive(Clone, Debug)]
pub struct Target {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub len: u32,
    pub name: String,
    pub kind: Kind,
    pub preview: String,
}

/// A cursor position in the back / forward history.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum NavPoint {
    Document {
        path: PathBuf,
        offset: usize,
    },
    Diff {
        origin: super::diff_navigation::Origin,
        caret: super::diff_navigation::Caret,
    },
}

impl NavPoint {
    fn valid(&self, this: &Workbench) -> bool {
        match self {
            Self::Document { .. } => true,
            Self::Diff { origin, .. } => origin.valid_history(this),
        }
    }
}

/// Kind icon and color in pickers, after VS Code's symbol icons.
pub(super) fn kind_icon(kind: Kind, colors: theme::Colors) -> (IconName, Hsla) {
    match kind {
        Kind::Function | Kind::Method => (IconName::SquareFunction, colors.accent),
        Kind::Class => (IconName::Box, colors.modified),
        Kind::Interface => (IconName::Braces, colors.added),
        Kind::Module => (IconName::Package, colors.muted),
        Kind::Type => (IconName::Type, colors.added),
        Kind::Macro => (IconName::Hash, colors.conflict),
        Kind::Constant | Kind::Field | Kind::Variable => (IconName::Variable, colors.untracked),
    }
}

fn line_text(text: &str, line: u32) -> String {
    text.lines()
        .nth(line as usize)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(160)
        .collect()
}

fn target(path: &Path, text: &str, symbol: &symbols::Symbol) -> Target {
    Target {
        path: path.to_path_buf(),
        line: symbol.line,
        column: symbol.column,
        len: symbol.range.len() as u32,
        name: symbol.name.clone(),
        kind: symbol.kind,
        preview: line_text(text, symbol.line),
    }
}

/// The definition in a third-party module the imports name, if that module defines `name`:
/// `from peewee import Model`, or `import { useState } from "react"`. Reads at most a few
/// files from a workspace venv / enclosing `node_modules`; nothing enters the symbol index.
fn external_definition(from: &Path, language: &str, source: &str, name: &str) -> Option<Target> {
    for file in crate::library::module_files(from, language, source)
        .into_iter()
        .take(MAX_EXTERNAL_FILES)
    {
        if let Some(found) = definition_in(&file, name) {
            return Some(found);
        }
        if language == "python"
            && let Some(found) = python_reexport(&file, name)
        {
            return Some(found);
        }
    }
    None
}

/// The definition of `name` in `file`, when the file defines it itself.
fn definition_in(file: &Path, name: &str) -> Option<Target> {
    let language = symbol_index::language(file)?;
    let text = symbol_index::read(file)?;
    let symbols = symbols::scan(language, &text)?;
    let symbol = symbols
        .definitions
        .iter()
        .find(|symbol| symbol.name == name)?;
    Some(target(file, &text, symbol))
}

/// `from pydantic import BaseModel` lands on `pydantic/__init__.py`, which often only
/// re-exports the class from a module of its own package (`from .main import *`), or names
/// that module in a lazy `__getattr__` table instead of an import. The definition is in the
/// module the package imports from, or failing that in one of its own modules.
fn python_reexport(init: &Path, name: &str) -> Option<Target> {
    if init.file_name().and_then(|file| file.to_str()) != Some("__init__.py") {
        return None;
    }
    let package = init.parent()?;
    if let Some(text) = symbol_index::read(init) {
        for module in crate::imports::python_modules(&text) {
            if module.level == 0 || module.parts.is_empty() {
                continue;
            }
            let mut directory = package.to_path_buf();
            for _ in 1..module.level {
                directory.pop();
            }
            let base = module
                .parts
                .iter()
                .fold(directory, |path, part| path.join(part));
            for file in [base.with_extension("py"), base.join("__init__.py")] {
                if let Some(found) = definition_in(&file, name) {
                    return Some(found);
                }
            }
        }
    }
    let mut modules: Vec<PathBuf> = std::fs::read_dir(package)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path != init && path.extension().is_some_and(|extension| extension == "py"))
        .collect();
    modules.sort();
    modules
        .into_iter()
        .take(MAX_PACKAGE_FILES)
        .find_map(|module| definition_in(&module, name))
}

/// Resolves the identifier at `offset` in `path` (whose current text is `text`).
pub(super) fn resolve(
    path: &Path,
    language: &str,
    text: &str,
    offset: usize,
    index: Option<&SymbolIndex>,
) -> Vec<Target> {
    let Some((name, local)) = symbols::resolve_local(language, text, offset) else {
        return Vec::new();
    };
    let same_file = match local {
        Local::Binding(symbol) => return vec![target(path, text, &symbol)],
        // A unique definition in this file is what the name means here.
        Local::Unknown { definitions } if definitions.len() == 1 => {
            return vec![target(path, text, &definitions[0])];
        }
        Local::Unknown { definitions } => definitions,
        Local::OnDefinition => Vec::new(),
    };
    let here = symbols::word_at(text, offset).unwrap_or(offset..offset);
    let here_line = text[..here.start].matches('\n').count() as u32;
    // The index has this file's saved version; its in-memory definitions replace them.
    let mut others: Vec<Location> = index
        .map(|index| index.definitions(&name))
        .unwrap_or_default()
        .into_iter()
        .filter(|location| location.path != path)
        .collect();
    // A Python name never means a Rust function of the same name, even when the workspace
    // has no Python definition of it (an imported library's `settings`).
    others.retain(|l| {
        symbol_index::language(&l.path).is_some_and(|other| same_family(other, language))
    });
    symbol_index::rank(path, text, &name, &mut others);
    // `db::connect` / `net.connect`, or an import naming exactly one candidate's module: when
    // the source names one candidate, it decides the jump instead of a list. The reference's own
    // qualifier wins over the file's imports, which are the weaker, collective signal.
    let imported = imports::names(language, text);
    let named: Vec<&str> = qualifier(text, here.start)
        .into_iter()
        .chain(imported.iter().map(String::as_str))
        .collect();
    let unique = |others: &[Location], names: &[&str]| -> Option<Location> {
        let matching: Vec<&Location> = others
            .iter()
            .filter(|location| {
                symbol_index::module_name(location).is_some_and(|module| names.contains(&module))
            })
            .collect();
        (matching.len() == 1).then(|| matching[0].clone())
    };
    if same_file.is_empty() {
        let chosen = qualifier(text, here.start)
            .and_then(|name| unique(&others, &[name]))
            .or_else(|| unique(&others, &named))
            // `from db.models import X` names a file even when several files share the
            // module's name: jump to it instead of asking.
            .or_else(|| symbol_index::imported_definition(path, language, text, &others));
        if let Some(location) = chosen {
            others = vec![location];
        } else if let Some(target) = external_definition(path, language, text, &name) {
            // The import names an installed package, which the workspace index never holds.
            return vec![target];
        }
    }
    let mut targets: Vec<Target> = same_file
        .iter()
        .filter(|symbol| symbol.line != here_line)
        .map(|symbol| target(path, text, symbol))
        .collect();
    let mut cache: Option<(PathBuf, String)> = None;
    for location in others.into_iter().take(MAX_TARGETS) {
        if cache.as_ref().is_none_or(|(p, _)| *p != location.path) {
            cache = symbol_index::read(&location.path).map(|t| (location.path.clone(), t));
        }
        let preview = cache
            .as_ref()
            .map(|(_, text)| line_text(text, location.line))
            .unwrap_or_default();
        targets.push(Target {
            path: location.path,
            line: location.line,
            column: location.column,
            len: location.len,
            name: name.clone(),
            kind: location.kind,
            preview,
        });
    }
    targets.truncate(MAX_TARGETS);
    targets
}

/// The identifier right before `::` or `.` in front of `start`, as in `db::connect`.
fn qualifier(text: &str, start: usize) -> Option<&str> {
    let before = &text[..start];
    let before = before
        .strip_suffix("::")
        .or_else(|| before.strip_suffix('.'))?;
    let word = symbols::word_at(before, before.len())?;
    (word.end == before.len()).then(|| &before[word])
}

/// Every occurrence of the name at `offset` known to the tags queries, workspace-wide.
fn references(
    path: &Path,
    language: &str,
    text: &str,
    offset: usize,
    files: Vec<PathBuf>,
) -> Vec<Target> {
    let Some(word) = symbols::word_at(text, offset) else {
        return Vec::new();
    };
    let name = &text[word];
    let mut found = Vec::new();
    let collect = |file: &Path, language: &str, text: &str, found: &mut Vec<Target>| {
        if !text.contains(name) {
            return;
        }
        if let Some(symbols) = symbols::scan(language, text) {
            for symbol in symbols.definitions.iter().chain(&symbols.references) {
                if symbol.name == name && found.len() < MAX_REFERENCES {
                    found.push(target(file, text, symbol));
                }
            }
        }
    };
    collect(path, language, text, &mut found);
    for file in files {
        if file == path || found.len() >= MAX_REFERENCES {
            continue;
        }
        let (Some(language), Some(text)) =
            (symbol_index::language(&file), symbol_index::read(&file))
        else {
            continue;
        };
        collect(&file, language, &text, &mut found);
    }
    found
}

async fn wait_for_symbol_index(
    mut index: Option<Arc<SymbolIndex>>,
    indexer: WeakEntity<Workbench>,
    cx: &mut AsyncApp,
) -> Result<Option<Arc<SymbolIndex>>> {
    let deadline = std::time::Instant::now() + INDEX_WAIT;
    while index.is_none() && std::time::Instant::now() < deadline {
        let (now, building) = indexer.update(cx, |this, _| {
            (this.nav.symbols.clone(), this.symbol_index_building())
        })?;
        index = now;
        if index.is_some() || !building {
            break;
        }
        cx.background_executor().timer(INDEX_POLL).await;
    }
    Ok(index)
}

/// Kit's editor asks this for definitions on ⌘-hover, ⌘-click and F12.
struct Definitions {
    view: WeakEntity<Workbench>,
    path: PathBuf,
    language: &'static str,
}

impl DefinitionProvider for Definitions {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<lsp_types::LocationLink>>> {
        let Some(view) = self.view.upgrade() else {
            return Task::ready(Ok(Vec::new()));
        };
        let root = view.read(cx).root.clone();
        let indexer = indexing_view(view, &self.path, root.as_deref(), cx);
        let index = indexer.update(cx, |this, cx| this.symbol_index(cx));
        let indexer = indexer.downgrade();
        let rope = text.clone();
        let source = text.to_string();
        let (path, language) = (self.path.clone(), self.language);
        let weak = self.view.clone();
        cx.spawn(async move |cx| {
            // First use (or a rebuild) of the workspace index: a definition in another file is
            // only found once it is there.
            let index = wait_for_symbol_index(index, indexer, cx).await?;
            let targets = cx
                .background_spawn(async move {
                    resolve(&path, language, &source, offset, index.as_deref())
                })
                .await;
            if targets.is_empty() {
                return Ok(Vec::new());
            }
            let generation = weak.update(cx, |this, _| {
                this.nav.generation += 1;
                this.nav.targets = (this.nav.generation, targets);
                this.nav.generation
            })?;
            // Underline exactly the word under the pointer.
            let source = rope.to_string();
            let word = symbols::word_at(&source, offset).unwrap_or(offset..offset);
            let range = lsp_types::Range {
                start: rope.offset_to_position(word.start),
                end: rope.offset_to_position(word.end),
            };
            let uri: lsp_types::Uri = format!("{URI_PREFIX}{generation}").parse()?;
            Ok(vec![lsp_types::LocationLink {
                origin_selection_range: Some(range),
                target_uri: uri,
                target_range: range,
                target_selection_range: range,
            }])
        })
    }
}

/// The workbench whose index holds `path`: the editor's own, unless the file lies outside its
/// folder and another window's folder holds it (the deepest such folder).
pub(super) fn indexing_view(
    view: Entity<Workbench>,
    path: &Path,
    current_root: Option<&Path>,
    cx: &App,
) -> Entity<Workbench> {
    // How deep the folder that holds `path` is.
    let holds = |this: &Workbench| {
        let root = this.root.as_ref().filter(|root| path.starts_with(root))?;
        Some(root.components().count())
    };
    if current_root.is_some_and(|root| path.starts_with(root)) {
        return view;
    }
    cx.windows()
        .iter()
        .filter_map(|window| {
            window
                .downcast::<gpui_kit::base::Root>()?
                .read(cx)
                .ok()?
                .view()
                .clone()
                .downcast::<Workbench>()
                .ok()
        })
        .filter(|other| *other != view)
        .filter_map(|other| Some((holds(other.read(cx))?, other)))
        .max_by_key(|(depth, _)| *depth)
        .map_or(view, |(_, other)| other)
}

/// Adds go to definition to a newly created editor for a supported language.
pub(super) fn attach(state: &mut EditorState, path: &Path, view: WeakEntity<Workbench>) {
    state.lsp_mut().definition_provider = None;
    state.lsp_mut().show_document = None;
    {
        let Some(language) = symbol_index::language(path) else {
            return;
        };
        let handler: ShowDocumentHandler = Rc::new({
            let view = view.clone();
            move |params, window, cx| {
                let Some(generation) = params
                    .uri
                    .as_str()
                    .strip_prefix(URI_PREFIX)
                    .and_then(|g| g.parse::<u64>().ok())
                else {
                    return false;
                };
                // The editor is mid-update here; jump once it is released.
                let view = view.clone();
                window.defer(cx, move |window, cx| {
                    let _ = view.update(cx, |this, cx| this.follow_targets(generation, window, cx));
                });
                true
            }
        });
        let lsp = state.lsp_mut();
        lsp.definition_provider = Some(Rc::new(Definitions {
            view,
            path: path.to_path_buf(),
            language,
        }));
        lsp.show_document = Some(handler);
    }
}

impl Workbench {
    /// The workspace symbol index; requesting it starts the background build once.
    pub(super) fn symbol_index(&mut self, cx: &mut Context<Self>) -> Option<Arc<SymbolIndex>> {
        if self.nav.symbols.is_none() && self.nav.symbols_task.is_none() {
            self.nav.symbols_requested = true;
            self.build_symbol_index(cx);
        }
        self.nav.symbols.clone()
    }

    /// The index was asked for and is not there yet, but is on its way.
    pub(super) fn symbol_index_building(&self) -> bool {
        self.nav.symbols.is_none()
            && self.nav.symbols_requested
            && (self.nav.symbols_task.is_some() || self.index.is_none() && self.root.is_some())
    }

    pub(super) fn build_symbol_index(&mut self, cx: &mut Context<Self>) {
        if self.nav.symbols_task.is_some() {
            self.nav.symbols_rebuild = true;
            return;
        }
        let Some(paths) = self.index.as_ref().map(|index| index.paths()) else {
            // build_index calls back here when the file list is ready.
            return;
        };
        self.nav.symbols_cancel.store(true, Ordering::Relaxed);
        self.nav.symbols_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.nav.symbols_cancel.clone();
        let job = cx.background_spawn(async move {
            let index = SymbolIndex::build(paths, &cancel);
            symbol_index::release_free_memory();
            eprintln!(
                "event=symbol_index_built files={} definitions={} bytes={} seconds={:.2} heap_kb={}",
                index.stats.files,
                index.stats.definitions,
                index.stats.bytes,
                index.stats.seconds,
                index.heap_bytes() / 1024
            );
            (index, cancel)
        });
        self.nav.symbols_task = Some(cx.spawn(async move |this, cx| {
            let (index, cancel) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.nav.symbols_task = None;
                if !cancel.load(Ordering::Relaxed) {
                    this.nav.symbols = Some(Arc::new(index));
                }
                this.after_symbol_task(cx);
            });
        }));
    }

    /// A build or update finished: one the file list asked for meanwhile, else the files that
    /// changed meanwhile.
    fn after_symbol_task(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.nav.symbols_rebuild) {
            self.build_symbol_index(cx);
        } else {
            self.update_symbol_index(Vec::new(), cx);
        }
    }

    /// Re-parses changed files into the symbol index (file watching).
    pub(super) fn update_symbol_index(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.nav.symbols_pending.extend(
            files
                .into_iter()
                .filter(|path| symbol_index::language(path).is_some()),
        );
        // A build or update in flight may have read these files already: after it.
        if self.nav.symbols_task.is_some() || self.nav.symbols_pending.is_empty() {
            return;
        }
        let Some(index) = self.nav.symbols.clone() else {
            self.nav.symbols_pending.clear();
            return;
        };
        let files: Vec<PathBuf> = std::mem::take(&mut self.nav.symbols_pending)
            .into_iter()
            .collect();
        let job = cx.background_spawn(async move { index.with_changes(&files) });
        self.nav.symbols_task = Some(cx.spawn(async move |this, cx| {
            let next = job.await;
            let _ = this.update(cx, |this, cx| {
                this.nav.symbols_task = None;
                this.nav.symbols = Some(Arc::new(next));
                this.after_symbol_task(cx);
            });
        }));
    }

    /// The window lost focus: if it stays inactive, free the workspace symbol index's memory.
    /// Replaced on every deactivation, so only the last one counts; one-shot, no repeat.
    pub(super) fn schedule_symbol_index_release(&mut self, cx: &mut Context<Self>) {
        if self.nav.symbols.is_none()
            && self.nav.symbols_task.is_none()
            && !self.nav.symbols_requested
        {
            return;
        }
        self.nav.symbols_release_generation += 1;
        let generation = self.nav.symbols_release_generation;
        self.nav.symbols_release_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SYMBOL_INDEX_IDLE_RELEASE)
                .await;
            let _ = this.update(cx, |this, _| {
                if this.nav.symbols_release_generation != generation {
                    return;
                }
                this.nav.symbols_release_task = None;
                this.release_symbol_index();
            });
        }));
    }

    /// The window is in front again: a release scheduled while it was away no longer applies.
    pub(super) fn cancel_symbol_index_release(&mut self) {
        self.nav.symbols_release_generation += 1;
        self.nav.symbols_release_task = None;
    }

    /// Drops the workspace symbol index and cancels a build or update in flight. The next
    /// request goes through the same first-use path ([`Self::symbol_index`]).
    pub(super) fn release_symbol_index(&mut self) {
        self.nav.symbols_cancel.store(true, Ordering::Relaxed);
        self.nav.symbols_cancel = Arc::new(AtomicBool::new(false));
        self.nav.symbols_task = None;
        self.nav.symbols = None;
        self.nav.symbols_requested = false;
        self.nav.symbols_rebuild = false;
        self.nav.symbols_pending.clear();
        symbol_index::release_free_memory();
        eprintln!("event=symbol_index_released");
    }

    fn follow_targets(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.nav.targets.0 != generation {
            return;
        }
        let targets = self.nav.targets.1.clone();
        match targets.len() {
            0 => {}
            1 => self.jump_to(targets[0].clone(), true, window, cx),
            _ => self.show_locations(targets, "定义", None, window, cx),
        }
    }

    pub(super) fn show_locations(
        &mut self,
        targets: Vec<Target>,
        what: &str,
        origin: Option<super::diff_navigation::Origin>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<PickItem> = targets
            .into_iter()
            .map(|target| {
                let file = target
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let relative = self
                    .root
                    .as_ref()
                    .and_then(|root| target.path.strip_prefix(root).ok())
                    .unwrap_or(&target.path)
                    .display()
                    .to_string();
                PickItem {
                    label: if target.preview.is_empty() {
                        target.name.clone()
                    } else {
                        target.preview.clone()
                    },
                    detail: format!("{relative}:{}", target.line + 1),
                    icon: PickIcon::File(crate::file_icons::for_file(&file)),
                    keys: Vec::new(),
                    pick: match &origin {
                        Some(origin) => Pick::DiffJump {
                            target,
                            origin: origin.clone(),
                        },
                        None => Pick::Jump(target),
                    },
                }
            })
            .collect();
        self.message = String::new();
        let count = items.len();
        let placeholder = format!("{count} 个{what}，输入以筛选");
        self.open_picker(items, placeholder, "没有找到", window, cx);
    }

    pub(super) fn active_document(&self) -> Option<(PathBuf, Entity<EditorState>)> {
        match self.active {
            Pane::Document(id) => self
                .documents
                .iter()
                .find(|doc| doc.id == id)
                .map(|doc| (doc.path.clone(), doc.editor.clone())),
            _ => None,
        }
    }

    fn here(&self, cx: &App) -> Option<NavPoint> {
        if self.active == Pane::Diff {
            let caret = self.diff_navigation_caret()?;
            return Some(NavPoint::Diff {
                origin: self.diff_origin(caret.old)?,
                caret,
            });
        }
        let (path, editor) = self.active_document()?;
        Some(NavPoint::Document {
            path,
            offset: editor.read(cx).cursor(),
        })
    }

    pub(super) fn remember(&mut self, cx: &App) {
        if let Some(point) = self.here(cx) {
            if self.nav.back.last() != Some(&point) {
                self.nav.back.push(point);
            }
            if self.nav.back.len() > MAX_HISTORY {
                self.nav.back.remove(0);
            }
            self.nav.forward.clear();
        }
    }

    /// Moves to `target`, opening its file if needed; `record` adds the current spot to the
    /// back history.
    pub(super) fn jump_to(
        &mut self,
        target: Target,
        record: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if record {
            self.remember(cx);
        }
        // Wrapped prose counts display rows, not lines, so it keeps Kit's scroll.
        let wrapped = self
            .documents
            .iter()
            .find(|doc| doc.path == target.path)
            .map_or_else(
                || super::documents::soft_wrap_default(crate::languages::for_path(&target.path).0),
                |doc| doc.soft_wrap,
            );
        let place = Placement::Point {
            line: target.line,
            column: target.column,
            len: target.len,
            viewport_y: None,
            center: !wrapped,
        };
        self.go(target.path, place, window, cx);
    }

    pub(super) fn go(
        &mut self,
        path: PathBuf,
        place: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(doc) = self.documents.iter().find(|doc| doc.path == path) {
            let (id, editor) = (doc.id, doc.editor.clone());
            let switched = self.markdown_show_source(id, window, cx);
            if self.active != Pane::Document(id) {
                self.select_pane(Pane::Document(id), window, cx);
            } else if switched {
                self.focus_active_editor(window, cx);
            }
            place.apply(&editor, window, cx);
            return;
        }
        self.nav.pending_place = Some((path.clone(), place));
        // A file outside the folder (found through another window's) is read like a
        // file-picker choice, as `open_in_background` does.
        let root = self.root.clone().filter(|root| path.starts_with(root));
        self.open_file(path, root, window, cx);
    }

    /// Applies a jump that was waiting for its file to open.
    pub(super) fn apply_pending_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, place)) = self.nav.pending_place.take() else {
            return;
        };
        if let Some(doc) = self.documents.iter().find(|doc| doc.path == path) {
            let (id, editor) = (doc.id, doc.editor.clone());
            if self.markdown_show_source(id, window, cx) {
                self.focus_active_editor(window, cx);
            }
            place.apply(&editor, window, cx);
        }
    }

    fn navigate_to(&mut self, point: NavPoint, window: &mut Window, cx: &mut Context<Self>) {
        match point {
            NavPoint::Document { path, offset } => {
                self.go(path, Placement::Offset(offset), window, cx)
            }
            NavPoint::Diff { origin, caret } if origin.valid_history(self) => {
                self.diff_place(caret, window, cx)
            }
            NavPoint::Diff { .. } => {}
        }
    }

    pub(super) fn navigate_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let point = loop {
            let Some(point) = self.nav.back.pop() else {
                return;
            };
            if point.valid(self) {
                break point;
            }
        };
        if let Some(here) = self.here(cx) {
            self.nav.forward.push(here);
        }
        self.navigate_to(point, window, cx);
    }

    pub(super) fn navigate_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let point = loop {
            let Some(point) = self.nav.forward.pop() else {
                return;
            };
            if point.valid(self) {
                break point;
            }
        };
        if let Some(here) = self.here(cx) {
            self.nav.back.push(here);
        }
        self.navigate_to(point, window, cx);
    }

    /// ⌃G / `:N:C`: puts the cursor at 0-based `line` and `column` (characters) of the
    /// active document, recorded in the back history.
    pub(super) fn go_to_line(
        &mut self,
        line: u32,
        column: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active == Pane::Large {
            self.large_go_to(line as usize, cx);
            return;
        }
        if self.active == Pane::Diff {
            self.diff_go_to_line(line, column, window, cx);
            return;
        }
        let Pane::Document(id) = self.active else {
            return;
        };
        let Some(doc) = self.documents.iter().find(|doc| doc.id == id) else {
            return;
        };
        let (path, center) = (doc.path.clone(), !doc.soft_wrap);
        self.remember(cx);
        let place = Placement::Line {
            line,
            column,
            center,
        };
        self.go(path, place, window, cx);
    }

    /// F8 / ⇧F8: the next or previous merge conflict in the active document, wrapping around.
    /// The conflict is centered like ⌃G, so the markers and their action bar are both in view.
    pub(super) fn jump_to_conflict(
        &mut self,
        forwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active_document_id() else {
            return;
        };
        let Some(doc) = self.document(id) else {
            return;
        };
        if doc.conflicts.version != Some(doc.version) {
            // Only conflicted files are scanned; others never get a result to wait for.
            self.message = if self.conflict_entry(&doc.path).is_some() {
                "正在扫描冲突…".into()
            } else {
                "当前文件没有冲突".into()
            };
            cx.notify();
            return;
        }
        let list = doc.conflicts.list.clone();
        if list.is_empty() {
            self.message = "当前文件没有冲突".into();
            cx.notify();
            return;
        }
        let cursor = doc.editor.read(cx).cursor();
        // A conflict the caret is inside is the current one; the marker line itself does not
        // count, so F8 on a file that opens with a conflict still reaches that conflict.
        let inside = list
            .iter()
            .position(|conflict| conflict.whole.start < cursor && cursor < conflict.whole.end);
        let index = match (forwards, inside) {
            (true, Some(i)) => (i + 1) % list.len(),
            (true, None) => list
                .iter()
                .position(|conflict| conflict.whole.start >= cursor)
                .unwrap_or(0),
            (false, Some(i)) => (i + list.len() - 1) % list.len(),
            (false, None) => list
                .iter()
                .rposition(|conflict| conflict.whole.start < cursor)
                .unwrap_or(list.len() - 1),
        };
        // Land on the first content line so the next F8 knows the caret is inside this
        // conflict, and the marker with its action bar stays one line above.
        self.go_to_line(list[index].line as u32 + 1, 0, window, cx);
        self.message = format!("冲突 {} / {}", index + 1, list.len());
        cx.notify();
    }

    /// ⌘⇧O: the outline of the active file in a filterable list.
    pub(super) fn go_to_symbol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_document_id().and_then(|id| self.document(id)) else {
            return;
        };
        if let Some(md) = &doc.markdown {
            let id = doc.id;
            if md.editing_block().is_some() {
                self.markdown_leave_block(id, window, cx);
                // Esc should return to the preview as the textarea is gone.
                self.focus_preview(window, cx);
            }
            self.open_markdown_outline(id, window, cx);
            return;
        }
        let (id, version, generation) = (doc.id, doc.version, self.file_generation);
        let path = doc.path.clone();
        let language = crate::languages::for_path(&path).0;
        let text = doc.editor.read(cx).text().to_string();
        let job = cx.background_spawn(async move {
            let symbols = symbols::outline(language, &text);
            symbols
                .iter()
                .map(|symbol| target(&path, &text, symbol))
                .collect::<Vec<_>>()
        });
        self.nav.task = Some(cx.spawn_in(window, async move |this, cx| {
            let targets = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.file_generation != generation
                    || this.active_document_id() != Some(id)
                    || this
                        .document(id)
                        .is_none_or(|doc| doc.version != version || doc.markdown.is_some())
                {
                    return;
                }
                let items = targets
                    .into_iter()
                    .map(|target| PickItem {
                        label: target.name.clone(),
                        detail: format!("{} · 第 {} 行", target.kind.label(), target.line + 1),
                        icon: PickIcon::Symbol(target.kind),
                        keys: Vec::new(),
                        pick: Pick::Jump(target),
                    })
                    .collect();
                this.open_picker(
                    items,
                    "转到文件中的符号".to_string(),
                    "此文件没有可识别的符号",
                    window,
                    cx,
                );
            });
        }));
    }

    /// Opening a picker means the user moved on: a pending definition or references result
    /// must not arrive later and replace it, and its status message must not stay behind.
    /// The editor blur that also cancels can be delivered after the result.
    pub(super) fn cancel_navigation(&mut self) {
        self.nav.generation += 1;
        self.nav.task = None;
        if matches!(self.message.as_str(), "正在查找定义…" | "正在查找引用…") {
            self.message.clear();
        }
    }

    /// ⇧F12: occurrences of the name at the cursor across the workspace.
    pub(super) fn find_references(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, editor)) = self.active_document() else {
            return;
        };
        let Some(language) = symbol_index::language(&path) else {
            return;
        };
        let state = editor.read(cx);
        let source = state.text().clone();
        let offset = state.cursor();
        let focus = state.focus_handle(cx);
        let (active, root, file_generation) =
            (self.active, self.root.clone(), self.file_generation);
        let indexer = indexing_view(cx.entity(), &path, root.as_deref(), cx);
        let index = if indexer.entity_id() == cx.entity_id() {
            self.symbol_index(cx)
        } else {
            indexer.update(cx, |this, cx| this.symbol_index(cx))
        };
        let indexer = indexer.downgrade();
        self.nav.generation += 1;
        let request = self.nav.generation;
        self.message = "正在查找引用…".into();
        // Match F12: leaving the source cancels the task, even if focus returns later.
        let blur_subscription = cx.on_blur(&focus, window, move |this, _, cx| {
            if this.nav.generation == request {
                this.nav.generation += 1;
                this.nav.task = None;
                if this.message == "正在查找引用…" {
                    this.message.clear();
                    cx.notify();
                }
            }
        });
        self.nav.task = Some(cx.spawn_in(window, async move |this, cx| {
            let _blur_subscription = blur_subscription;
            let Ok(index) = wait_for_symbol_index(index, indexer, cx).await else {
                return;
            };
            let files = index
                .map(|index| index.files().to_vec())
                .unwrap_or_default();
            let text = source.to_string();
            let source_path = path.clone();
            let targets = cx
                .background_spawn(async move { references(&path, language, &text, offset, files) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.nav.generation != request {
                    return;
                }
                let valid = !this.closing
                    && this.active == active
                    && this.root == root
                    && this.file_generation == file_generation
                    && this
                        .active_document()
                        .is_some_and(|(path, current)| path == source_path && current == editor)
                    && focus.is_focused(window)
                    && editor.read(cx).cursor() == offset
                    && editor.read(cx).text() == &source;
                if !valid {
                    if this.message == "正在查找引用…" {
                        this.message.clear();
                        cx.notify();
                    }
                    return;
                }
                this.message.clear();
                this.show_locations(targets, "引用", None, window, cx);
            });
        }));
        cx.notify();
    }
}

/// Where to put the cursor once a file is showing.
#[derive(Clone, Debug)]
pub enum Placement {
    Point {
        line: u32,
        column: u32,
        len: u32,
        /// Optional vertical placement for the selected match, consumed by layout.
        viewport_y: Option<Pixels>,
        /// Center a jump that leaves the line off screen, instead of letting Kit park it on
        /// the nearest edge.
        center: bool,
    },
    Offset(usize),
    /// `column` in characters; `center` scrolls the line to the middle of the editor.
    Line {
        line: u32,
        column: u32,
        center: bool,
    },
}

impl Placement {
    fn apply(&self, editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) {
        editor.update(cx, |state, cx| {
            let rope = state.text().clone();
            let (start, end) = match *self {
                Placement::Line { line, column, .. } => {
                    // User-entered columns count characters. Kit clamps to the line's end.
                    let start = if line as usize >= rope.lines_len() {
                        rope.len()
                    } else {
                        rope.position_to_offset(&lsp_types::Position::new(line, column))
                    };
                    (start, start)
                }
                Placement::Point {
                    line, column, len, ..
                } => {
                    // Search and symbol positions are byte columns; keep them on the line.
                    let column = (column as usize).min(rope.line_len(line as usize));
                    let start = rope.point_to_offset(gpui_kit::component::input::Point::new(
                        line as usize,
                        column,
                    ));
                    (start, (start + len as usize).min(rope.len()))
                }
                Placement::Offset(offset) => {
                    let offset = offset.min(rope.len());
                    (offset, offset)
                }
            };
            if let Placement::Point {
                viewport_y: Some(y),
                ..
            } = *self
            {
                // A non-empty selection ends at `end`; anchor that caret so selecting the
                // match below keeps the one-shot viewport request valid.
                state.set_cursor_position_in_viewport(rope.offset_to_position(end), y, window, cx);
            } else {
                state.set_cursor_position(rope.offset_to_position(start), window, cx);
            }
            if end > start {
                state.set_selected_range(start..end, cx);
            }
            // Kit only scrolls the cursor into view at the nearest edge. Buffer lines are
            // display rows only without soft wrap, so wrapped buffers keep Kit's scroll.
            let (center, always) = match *self {
                Placement::Point {
                    center,
                    viewport_y: None,
                    ..
                } => (center, false),
                Placement::Line { center, .. } => (center, true),
                _ => (false, false),
            };
            if center && !center_caret(state, start, always, cx) {
                // A file opened by the jump has no layout, and a line scrolled out of view has
                // no bounds; the next paint supplies both, and Kit's own reveal has run by then.
                center_after_layout(editor.clone(), start, always, 6, window);
            }
        });
    }
}

/// Puts the caret's line in the middle of the editor. A line already in view with context on
/// both sides stays put unless `always` is set. The position comes from the line's laid-out
/// bounds, so rows pushed down by conflict bars still land where they are drawn.
///
/// Returns false before those bounds exist, so the caller can try again after a paint.
fn center_caret(
    state: &mut EditorState,
    caret: usize,
    always: bool,
    cx: &mut Context<EditorState>,
) -> bool {
    let (Some(row), Some(bounds), Some(height)) = (
        state.range_to_bounds(&(caret..caret)),
        state.text_bounds(),
        state.line_height(),
    ) else {
        return false;
    };
    let offset = state.scroll_offset();
    let content_y = row.top() - bounds.top();
    // A few lines of context on both sides; one line is what Kit leaves when it stops at the
    // nearest edge, which is exactly the placement this avoids.
    let margin = height * 3.;
    let top = -offset.y;
    let comfortable =
        content_y >= top + margin && content_y + height <= top + bounds.size.height - margin;
    if comfortable && !always {
        return true;
    }
    // Only the vertical offset moves: Kit reveals the caret's column itself, by now, and a
    // whole-offset write would drop that reveal.
    let y = ((bounds.size.height - height) / 2. - content_y).min(Pixels::ZERO);
    if y != offset.y {
        state.set_scroll_offset(point(offset.x, y), cx);
    }
    true
}

/// Waits for the editor's next layout, then centers the jump. Gives up while the caret has
/// moved elsewhere or after a few frames.
fn center_after_layout(
    editor: Entity<EditorState>,
    caret: usize,
    always: bool,
    attempts: u8,
    window: &mut Window,
) {
    if attempts == 0 {
        return;
    }
    let next = editor.clone();
    window.on_next_frame(move |window, cx| {
        // The captured handle keeps the editor alive until this callback has run.
        next.update(cx, |state, cx| {
            // A selection leaves the caret at its end; the jump's start is its anchor.
            let selection = state.selected_range();
            if selection.start != caret && state.cursor() != caret {
                return;
            }
            if !center_caret(state, caret, always, cx) {
                center_after_layout(next.clone(), caret, always, attempts - 1, window);
            }
        });
    });
}

/// Go to definition, references and back / forward: the symbol index and the navigation history.
pub(super) struct NavState {
    /// Workspace symbols for cross-file go to definition, built on first use.
    pub(super) symbols: Option<Arc<crate::symbol_index::SymbolIndex>>,
    pub(super) symbols_task: Option<Task<()>>,
    pub(super) symbols_cancel: Arc<AtomicBool>,
    pub(super) symbols_requested: bool,
    /// Files changed while the index was being built or updated, parsed again afterwards.
    pub(super) symbols_pending: std::collections::BTreeSet<PathBuf>,
    /// The file list changed during a build or update: build again once it is done (restarting
    /// it instead could keep a busy workspace from ever getting an index).
    pub(super) symbols_rebuild: bool,
    /// The one-shot timer that frees the index of a window that stayed inactive, and the
    /// generation of the deactivation that scheduled it (reactivation bumps it).
    pub(super) symbols_release_task: Option<Task<()>>,
    pub(super) symbols_release_generation: u64,
    pub(super) generation: u64,
    pub(super) targets: (u64, Vec<Target>),
    pub(super) back: Vec<NavPoint>,
    pub(super) forward: Vec<NavPoint>,
    pub(super) task: Option<Task<()>>,
    pub(super) pending_place: Option<(PathBuf, Placement)>,
}

/// Languages whose files refer to each other's definitions: C and C++ share headers, and
/// JavaScript and TypeScript import each other.
fn same_family(a: &str, b: &str) -> bool {
    fn family(language: &str) -> &str {
        match language {
            "c" | "cpp" => "c",
            "javascript" | "typescript" | "tsx" => "js",
            other => other,
        }
    }
    family(a) == family(b)
}

#[cfg(test)]
mod tests {
    use super::{
        AtomicBool, Path, SymbolIndex, parse_line_query, python_reexport, references, resolve,
    };
    use std::fs;

    /// A package entry point resolves the class it re-exports, whether it names the module in
    /// an import (pydantic's `from .main import *`) or only in a lazy `__getattr__` table.
    #[test]
    fn a_package_entry_point_follows_its_reexport() {
        let root = std::env::temp_dir().join(format!("zj-nav-reexport-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let package = root.join("site-packages/pkg");
        fs::create_dir_all(&package).unwrap();
        fs::write(package.join("main.py"), "class BaseModel:\n    pass\n").unwrap();
        let init = package.join("__init__.py");
        fs::write(&init, "from .main import *\n").unwrap();
        assert_eq!(
            python_reexport(&init, "BaseModel").map(|target| target.path),
            Some(package.join("main.py"))
        );
        fs::write(&init, "__all__ = ['BaseModel']\n").unwrap();
        assert_eq!(
            python_reexport(&init, "BaseModel").map(|target| target.path),
            Some(package.join("main.py"))
        );
        assert!(python_reexport(&init, "Missing").is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn line_queries_parse_line_and_column() {
        assert_eq!(parse_line_query("3"), Some((3, None)));
        assert_eq!(parse_line_query(" 12 "), Some((12, None)));
        assert_eq!(parse_line_query("12:5"), Some((12, Some(5))));
        assert_eq!(parse_line_query("12,5"), Some((12, Some(5))));
        assert_eq!(parse_line_query("12 : 5"), Some((12, Some(5))));
        for invalid in ["", "0", "-1", "a", "3:", "3:0", "3:x", ":3", "3:4:5", "1.5"] {
            assert_eq!(parse_line_query(invalid), None, "{invalid:?}");
        }
    }

    /// Each language: the reference in the sample resolves to its definition line.
    #[test]
    fn resolve_targets_for_every_language() {
        for (language, source, line) in crate::symbols::tests::CASES {
            let (text, offset) = crate::symbols::tests::split(source);
            let targets = resolve(Path::new("/tmp/sample"), language, &text, offset, None);
            assert_eq!(
                targets.first().map(|t| t.line),
                Some(*line),
                "{language}: {targets:?}"
            );
        }
    }

    #[test]
    fn qualifiers_pick_the_named_module() {
        let root = std::env::temp_dir().join(format!("zj-nav-q-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        for module in ["db", "net"] {
            fs::write(
                root.join(format!("src/{module}.rs")),
                "pub fn connect() {}\n",
            )
            .unwrap();
        }
        let main = root.join("src/main.rs");
        let source = "mod db;\nmod net;\nfn main() { db::connect(); net::connect(); }\n";
        let index = SymbolIndex::build(
            vec![root.join("src/db.rs"), root.join("src/net.rs")],
            &AtomicBool::new(false),
        );
        let offset = source.rfind("connect").unwrap();
        let targets = resolve(&main, "rust", source, offset, Some(&index));
        assert_eq!(targets.len(), 1);
        assert!(targets[0].path.ends_with("net.rs"));
        // Unqualified: both, for the picker.
        let source = "use db::*;\nuse net::*;\nfn main() { connect(); }\n";
        let offset = source.rfind("connect").unwrap();
        assert_eq!(
            resolve(&main, "rust", source, offset, Some(&index)).len(),
            2
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_import_names_the_file_among_same_named_modules() {
        let root = std::env::temp_dir().join(format!("zj-nav-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for repo in ["zerocap_otc", "zerocap_hubspot"] {
            fs::create_dir_all(root.join(repo).join("db")).unwrap();
            fs::write(
                root.join(repo).join("db/models.py"),
                "class TransactionsHistory:\n    pass\n",
            )
            .unwrap();
        }
        let otc = root.join("zerocap_otc/db/models.py");
        let main = root.join("zerocap_otc/data_helper.py");
        let source = "from db.models import TransactionsHistory\n\n\ndef f():\n    return TransactionsHistory()\n";
        fs::write(&main, source).unwrap();
        let index = SymbolIndex::build(
            vec![
                otc.clone(),
                root.join("zerocap_hubspot/db/models.py"),
                main.clone(),
            ],
            &AtomicBool::new(false),
        );
        let offset = source.rfind("TransactionsHistory").unwrap() + 2;
        let targets = resolve(&main, "python", source, offset, Some(&index));
        assert_eq!(targets.len(), 1, "the imported file decides: {targets:?}");
        assert_eq!(targets[0].path, otc);
        // An import of a module that is not in the workspace leaves the choice to the picker.
        let source = "from other.models import TransactionsHistory\n\nTransactionsHistory()\n";
        let offset = source.rfind("TransactionsHistory").unwrap() + 2;
        assert_eq!(
            resolve(&main, "python", source, offset, Some(&index)).len(),
            2
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_third_party_import_jumps_into_the_workspace_venv() {
        let root = std::env::temp_dir().join(format!("zj-nav-venv-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let site = root.join(".venv/lib/python3.12/site-packages");
        fs::create_dir_all(&site).unwrap();
        fs::write(root.join(".venv/pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        let module = site.join("peewee.py");
        fs::write(&module, "class Model:\n    pass\n").unwrap();
        let main = root.join("app.py");
        let source = "from peewee import Model\n\n\ndef f():\n    return Model()\n";
        fs::write(&main, source).unwrap();
        let index = SymbolIndex::build(vec![main.clone()], &AtomicBool::new(false));
        let offset = source.rfind("Model").unwrap() + 1;
        let targets = resolve(&main, "python", source, offset, Some(&index));
        assert_eq!(targets.len(), 1, "{targets:?}");
        assert_eq!((targets[0].path.clone(), targets[0].line), (module, 0));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_third_party_import_jumps_into_node_modules() {
        let root = std::env::temp_dir().join(format!("zj-nav-node-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let types = root.join("node_modules/@types/react");
        fs::create_dir_all(&types).unwrap();
        let entries = types.join("index.d.ts");
        fs::write(
            &entries,
            "export declare function useState<S>(value: S): [S, (next: S) => void];\n",
        )
        .unwrap();
        let main = root.join("src/app.tsx");
        let source = "import { useState } from \"react\";\n\nexport function App() {\n    return useState(1);\n}\n";
        fs::create_dir_all(main.parent().unwrap()).unwrap();
        fs::write(&main, source).unwrap();
        let index = SymbolIndex::build(vec![main.clone()], &AtomicBool::new(false));
        let offset = source.rfind("useState").unwrap() + 1;
        let targets = resolve(&main, "tsx", source, offset, Some(&index));
        assert_eq!(targets.len(), 1, "{targets:?}");
        assert_eq!((targets[0].path.clone(), targets[0].line), (entries, 0));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_name_without_a_definition_in_its_language_goes_nowhere_else() {
        let root = std::env::temp_dir().join(format!("zj-nav-lang-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        let rust = root.join("src/settings.rs");
        fs::write(&rust, "pub struct Settings;\npub fn settings() {}\n").unwrap();
        let header = root.join("src/util.h");
        fs::write(&header, "int helper(void);\n").unwrap();
        let index = SymbolIndex::build(vec![rust, header.clone()], &AtomicBool::new(false));
        // Django's `settings` is a library module: no Python definition in the workspace.
        let app = root.join("app.py");
        let source = "from django.conf import settings\n\nprint(settings.DEBUG)\n";
        let offset = source.rfind("settings").unwrap() + 1;
        assert!(resolve(&app, "python", source, offset, Some(&index)).is_empty());
        // C++ still finds the C header's declaration.
        let main = root.join("src/main.cpp");
        let source = "#include \"util.h\"\nint main() { return helper(); }\n";
        let offset = source.rfind("helper").unwrap() + 1;
        let targets = resolve(&main, "cpp", source, offset, Some(&index));
        assert!(targets.iter().any(|t| t.path == header), "{targets:?}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cross_file_definition_and_references() {
        let root = std::env::temp_dir().join(format!("zj-nav-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("lib")).unwrap();
        let util = root.join("lib/util.py");
        fs::write(&util, "def slugify(text):\n    return text.lower()\n").unwrap();
        let main = root.join("main.py");
        let source = "from lib.util import slugify\n\nprint(slugify('A'))\n";
        fs::write(&main, source).unwrap();
        let index = SymbolIndex::build(vec![util.clone(), main.clone()], &AtomicBool::new(false));
        let offset = source.rfind("slugify").unwrap() + 2;
        let targets = resolve(&main, "python", source, offset, Some(&index));
        assert_eq!(targets.len(), 1);
        assert_eq!(
            (targets[0].path.clone(), targets[0].line),
            (util.clone(), 0)
        );
        assert_eq!(targets[0].preview, "def slugify(text):");
        let found = references(&main, "python", source, offset, index.files().to_vec());
        let places: Vec<_> = found.iter().map(|t| (t.path == util, t.line)).collect();
        assert!(
            places.contains(&(false, 2)) && places.contains(&(true, 0)),
            "{places:?}"
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
