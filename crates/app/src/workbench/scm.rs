//! Source Control view, VS Code's multi-repository layout: every repository is a section with
//! its branch and actions in the header, its own message box, then its
//! "暂存的更改" / "更改" groups, then "未推送的提交". Repositories are sorted by name;
//! clean ones can be hidden. Expanded repositories keep their commit controls even when clean.
//! File row actions appear on hover; the status letter stays at the right edge.

use super::SINGLE_LINE;
use super::quick_open::StashAction;
use super::scm_actions::CommitMode;
use super::{Row, Sidebar, Workbench, sidebar::chevron};
use crate::{file_icons, theme};
use gpui_kit::{
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        h_flex,
        input::{Enter, Input, Textarea},
        menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use workspace_editor_core::RepoId;
use workspace_editor_git::{ChangeKind, DiffSide, WriteOperation, WriteRequest};

gpui_kit::actions!(
    scm,
    [ScmNext, ScmPrevious, ScmOpen, ScmToggleStage, ScmDiscard]
);

/// The file row the SCM keyboard acts on. It is kept by repository, path and side, not by
/// row index: staging rebuilds the list and moves the file from one group to the other,
/// and a half-staged file has a row on each side.
#[derive(Clone)]
pub(super) struct ScmSelection {
    repo: RepoId,
    path: std::path::PathBuf,
    side: DiffSide,
}

impl ScmSelection {
    fn same_file(&self, other: &Self) -> bool {
        self.repo == other.repo && self.path == other.path
    }

    fn same_row(&self, other: &Self) -> bool {
        self.same_file(other)
            && matches!(
                (self.side, other.side),
                (DiffSide::Staged, DiffSide::Staged) | (DiffSide::Worktree, DiffSide::Worktree)
            )
    }
}

/// Keys on the focused list: the same actions the row's hover buttons and context menu
/// offer, so a file row needs no mouse. ⌃⇧G is VS Code's "show Source Control".
pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(
            "ctrl-shift-g",
            super::FocusSourceControl,
            Some("WorkspaceEditor"),
        ),
        KeyBinding::new("down", ScmNext, Some("SourceControl && !Input")),
        KeyBinding::new("up", ScmPrevious, Some("SourceControl && !Input")),
        KeyBinding::new("enter", ScmOpen, Some("SourceControl && !Input")),
        KeyBinding::new("space", ScmToggleStage, Some("SourceControl && !Input")),
        KeyBinding::new("cmd-backspace", ScmDiscard, Some("SourceControl && !Input")),
    ]
}

pub(super) fn count_badge(count: usize, color: Hsla) -> impl IntoElement {
    div()
        .h(theme::BADGE_SIZE + theme::ROW_INSET)
        .min_w(theme::BADGE_SIZE + theme::ROW_INSET)
        .px_1()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .text_color(color)
        .text_size(theme::TEXT_SECTION)
        .child(count.to_string())
}

/// Keep both counts inside the space reserved for the three hover buttons.
fn compact_count(lines: usize) -> String {
    match lines {
        0..=999 => lines.to_string(),
        1000..=999_999 => format!("{}k", lines / 1000),
        _ => format!("{}M", lines / 1_000_000),
    }
}

/// A menu item's click handler that runs `f` with the repository's current row, if it is
/// still listed.
fn on_repo(
    view: &WeakEntity<Workbench>,
    repo: &RepoId,
    f: impl Fn(&mut Workbench, usize, &mut Window, &mut Context<Workbench>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let (view, repo) = (view.clone(), repo.clone());
    move |_, window, cx| {
        let _ = view.update(cx, |this, cx| {
            if let Some(g) = this.group_of(&repo) {
                f(this, g, window, cx);
            }
        });
    }
}

/// A small icon button for row actions. Kit's ghost hover is the list hover color, which a
/// hovered row already has, so these get their own hover and pressed colors.
fn action(id: impl Into<ElementId>, icon: IconName, label: &'static str, cx: &App) -> Button {
    let colors = theme::colors(cx);
    Button::new(id)
        .xsmall()
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(colors.foreground)
                .hover(colors.control_hover)
                .active(colors.control_active),
        )
        .icon(icon)
        .tooltip(label)
        .accessibility_label(label)
}

/// Actions that only show while the row (CSS-like group) is hovered, as in VS Code.
fn hover_actions(group: SharedString) -> Div {
    h_flex()
        .flex_shrink_0()
        .gap_1()
        .invisible()
        .group_hover(group, |actions| actions.visible())
}

impl Workbench {
    /// The row of a repository in the list, by id.
    pub(super) fn group_of(&self, repo: &RepoId) -> Option<usize> {
        self.groups.iter().position(|group| &group.repo.id == repo)
    }

    fn scm_push(&self, g: usize) -> Option<WriteRequest> {
        let group = &self.groups[g];
        group
            .status
            .as_ref()
            .and_then(|status| status.as_ref().ok())
            .filter(|status| status.upstream.is_some() && !group.write_pending)
            .map(|status| WriteRequest {
                repo: group.repo.clone(),
                generation: 0,
                expected: status.clone(),
                operation: WriteOperation::Push,
            })
    }

    /// The "···" menu of a repository: commit actions, 拉取 / 推送 / 签出到… / 抓取, then
    /// whole-repository operations.
    fn scm_menu(
        &self,
        g: usize,
        menu: PopupMenu,
        view: WeakEntity<Self>,
        extra: bool,
    ) -> PopupMenu {
        let menu = super::menu_style::compact_menu(menu);
        let stage = self.scm_paths(g, None, DiffSide::Worktree);
        let unstage = self.scm_paths(g, None, DiffSide::Staged);
        let discard = self.scm_discard(g, None);
        let push = self.scm_push(g);
        let upstream = self.groups[g]
            .status
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .is_some_and(|s| s.upstream.is_some());
        let pull = self
            .scm_request(g, WriteOperation::Pull)
            .filter(|_| upstream);
        let fetch = self.scm_request(g, WriteOperation::Fetch);
        let idle = !self.groups[g].write_pending;
        let status = self.groups[g].status.as_ref().and_then(|s| s.as_ref().ok());
        let can_commit = status.is_some_and(|s| {
            !s.changes.is_empty() && !s.changes.iter().any(|c| c.kind == ChangeKind::Conflict)
        });
        let has_head =
            status.is_some_and(|s| !matches!(s.oid.as_deref(), None | Some("(initial)")));
        let commit_idle = idle && self.review_nav.hidden(g).is_none();
        // Items run after the menu opened: find the repository again by id, not by row.
        let repo = self.groups[g].repo.id.clone();
        let refresh = view.clone();
        let has_changes = self.groups[g]
            .status
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .is_some_and(|s| !s.changes.is_empty());
        let stash_item = |label: &str, action: StashAction| {
            PopupMenuItem::new(label.to_string())
                .disabled(!idle)
                .on_click(on_repo(&view, &repo, move |this, g, window, cx| {
                    this.open_stash_picker(g, action, window, cx)
                }))
        };
        let item = |label: &str, request: Option<WriteRequest>| match request {
            Some(request) => git_menu_item(label, request, view.clone()),
            None => PopupMenuItem::new(label.to_string()).disabled(true),
        };
        let commit_item = |label: &str, mode: CommitMode, enabled: bool| {
            PopupMenuItem::new(label.to_string())
                .disabled(!commit_idle || !enabled)
                .on_click(on_repo(&view, &repo, move |this, g, window, cx| {
                    let id = this.groups[g].repo.id.clone();
                    this.scm_commit(id, mode, window, cx);
                }))
        };
        menu.item(commit_item("提交", CommitMode::Commit, can_commit))
            .item(commit_item(
                "提交并推送",
                CommitMode::CommitAndPush,
                can_commit && upstream,
            ))
            .item(commit_item("修改上次提交", CommitMode::Amend, has_head))
            .separator()
            .item(item("拉取", pull))
            .item(item("推送", push))
            .item(
                PopupMenuItem::new("发布分支…")
                    .disabled(!idle || !has_head)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_publish_branch(g, window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("管理远程…")
                    .disabled(!idle)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_git_management(g, "remote", window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("管理分支与上游…")
                    .disabled(!idle)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_git_management(g, "branch", window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("查看／继续／中止合并操作…")
                    .disabled(!idle)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_git_management(g, "operation", window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("管理子模块…")
                    .disabled(!idle)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_git_management(g, "submodule", window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("管理工作树…")
                    .disabled(!idle)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_git_management(g, "worktree", window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("签出到…")
                    .disabled(!idle)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_branch_picker(g, window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("创建分支…")
                    .disabled(!idle)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_create_branch(g, window, cx)
                    })),
            )
            .item(
                PopupMenuItem::new("集中审阅更改")
                    .disabled(!has_changes)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_combined(g, window, cx)
                    })),
            )
            .item(PopupMenuItem::new("比较引用／合并基点…").on_click(on_repo(
                &view,
                &repo,
                |this, g, window, cx| this.open_revision_comparison(g, window, cx),
            )))
            .item(item("抓取", fetch))
            .item(PopupMenuItem::new("Git 图").on_click(on_repo(
                &view,
                &repo,
                |this, g, window, cx| this.open_git_graph(g, window, cx),
            )))
            .separator()
            .item(
                PopupMenuItem::new("Stash…")
                    .disabled(!idle || !has_changes)
                    .on_click(on_repo(&view, &repo, |this, g, window, cx| {
                        this.open_stash_push(g, window, cx)
                    })),
            )
            .item(stash_item("应用 Stash…", StashAction::Apply))
            .item(stash_item("弹出 Stash…", StashAction::Pop))
            .item(stash_item("删除 Stash…", StashAction::Drop))
            .separator()
            .when_some(stage, |menu, request| {
                menu.item(git_menu_item("暂存所有更改", request, view.clone()))
            })
            .when_some(unstage, |menu, request| {
                menu.item(git_menu_item("取消暂存所有更改", request, view.clone()))
            })
            .when_some(discard, |menu, request| {
                menu.item(git_menu_item("放弃所有更改…", request, view.clone()))
            })
            .separator()
            .item(PopupMenuItem::new("刷新").on_click(move |_, window, cx| {
                let _ = refresh.update(cx, |this, cx| this.request_remote_check(true, window, cx));
            }))
            .when(extra, |menu| {
                menu.item(
                    PopupMenuItem::new("从列表移除（手动添加的仓库）").on_click(on_repo(
                        &view,
                        &repo,
                        |this, g, window, cx| this.remove_extra_repository(g, window, cx),
                    )),
                )
            })
    }

    /// The Source Control title bar's "···": options for the whole list.
    pub(super) fn scm_more(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let hide = self.hide_clean_repos;
        let has_root = self.root.is_some();
        action("scm-more-button", IconName::Ellipsis, "更多操作", cx)
            .dropdown_menu(move |menu, _, _| {
                let (toggle, collapse, refresh) = (weak.clone(), weak.clone(), weak.clone());
                let add = weak.clone();
                let init = weak.clone();
                let clone = weak.clone();
                super::menu_style::compact_menu(menu)
                    .item(
                        PopupMenuItem::new("隐藏无变更的仓库")
                            .checked(hide)
                            .on_click(move |_, window, cx| {
                                let _ = toggle.update(cx, |this, cx| {
                                    this.change_settings(window, cx, |s| s.hide_clean_repos = !hide)
                                });
                            }),
                    )
                    .separator()
                    .item(PopupMenuItem::new("全部折叠").on_click(move |_, _, cx| {
                        let _ = collapse.update(cx, |this, cx| {
                            for group in &mut this.groups {
                                group.expanded = false;
                            }
                            this.rebuild_rows();
                            cx.notify();
                        });
                    }))
                    .item(PopupMenuItem::new("刷新").on_click(move |_, window, cx| {
                        let _ = refresh
                            .update(cx, |this, cx| this.request_remote_check(true, window, cx));
                    }))
                    .item(
                        PopupMenuItem::new("初始化新仓库…").on_click(move |_, window, cx| {
                            let _ = init.update(cx, |this, cx| {
                                this.open_create_repository(false, window, cx)
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new("克隆仓库…").on_click(move |_, window, cx| {
                            let _ = clone.update(cx, |this, cx| {
                                this.open_create_repository(true, window, cx)
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new("添加仓库…")
                            .disabled(!has_root)
                            .on_click(move |_, window, cx| {
                                let _ = add.update(cx, |this, cx| this.add_repository(window, cx));
                            }),
                    )
            })
            .into_any_element()
    }

    /// The note above the list: repository errors first, then "no match" for the filter,
    /// then how many clean repositories are hidden.
    pub(super) fn scm_status_line(&self) -> Option<String> {
        let hidden = if self.hide_clean_repos {
            self.groups.iter().filter(|g| g.clean()).count()
        } else {
            0
        };
        if !self.issues.is_empty() {
            Some(format!("{} 项仓库错误", self.issues.len()))
        } else if self.refresh_completed && self.groups.is_empty() && self.root.is_some() {
            Some("未发现 Git 仓库".into())
        } else if !self.scm_filter_query.is_empty()
            && !self.rows.iter().any(|row| matches!(row, Row::Group(_)))
        {
            Some("没有匹配的仓库".into())
        } else if hidden > 0 {
            Some(format!("已隐藏 {hidden} 个无变更的仓库"))
        } else {
            None
        }
    }

    /// The filter temporarily replaces the mode selector in the same row.
    pub(super) fn scm_filter_field(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        div()
            .id("scm-filter")
            .test_support()
            .flex_1()
            .min_w_0()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && this.scm_filter.read(cx).focus_handle(cx).is_focused(window)
                {
                    this.scm_clear_filter(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                Input::new(&self.scm_filter)
                    .xsmall()
                    .text_size(theme::TEXT_SECTION)
                    .prefix(
                        Icon::new(IconName::Search)
                            .size(theme::SMALL_ICON_SIZE)
                            .text_color(colors.muted),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_scm(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let status_line = self.scm_status_line();
        v_flex()
            .id("scm-panel")
            .test_support()
            .track_focus(&self.scm_focus)
            .key_context("SourceControl")
            .on_action(cx.listener(|this, _: &ScmNext, window, cx| {
                if this.scm_keys_here(window) {
                    this.scm_move_selection(true, window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ScmPrevious, window, cx| {
                if this.scm_keys_here(window) {
                    this.scm_move_selection(false, window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ScmOpen, window, cx| {
                if this.scm_keys_here(window) {
                    this.scm_open_selected(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ScmToggleStage, window, cx| {
                if this.scm_keys_here(window) {
                    this.scm_toggle_selected(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ScmDiscard, window, cx| {
                if this.scm_keys_here(window) {
                    this.scm_discard_selected(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .size_full()
            .min_h_0()
            .child(self.review_progress_bar(cx))
            .when_some(status_line, |view, line| {
                let errors = !self.issues.is_empty();
                // The error count is a real Button, so Tab reaches it and Enter or Space
                // opens the list; plain status text stays a label.
                let text = if errors {
                    gpui_kit::base::Button::new("scm-status-errors")
                        .h_full()
                        .justify_start()
                        .cursor_pointer()
                        .accessibility_label(format!("查看 {} 项仓库错误的原文", self.issues.len()))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("打开全部仓库错误的原文")
                                .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_repository_errors(window, cx);
                        }))
                        .child(line)
                        .into_any_element()
                } else {
                    div().child(line).into_any_element()
                };
                view.child(
                    h_flex()
                        .id("scm-status-line")
                        .test_support()
                        .h(theme::ROW_HEIGHT)
                        .flex_shrink_0()
                        .pl(theme::TREE_BASE)
                        .pr_2()
                        .text_size(theme::TEXT_CAPTION)
                        .text_color(colors.muted)
                        .child(text),
                )
            })
            .child(
                list(
                    self.scm_list.clone(),
                    cx.processor(|this, index: usize, _, cx| this.scm_row(index, cx)),
                )
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .into_any_element()
    }

    fn scm_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let hover: SharedString = format!("scm-row-{index}").into();
        // The list can ask for a row while `rows` is being rebuilt.
        let Some(row) = self.rows.get(index).cloned() else {
            return div().into_any_element();
        };
        let special = match &row {
            Row::Group(g) => Some(self.scm_repo_row(index, *g, hover.clone(), cx)),
            Row::Commit(g) => Some(self.scm_commit_row(*g, cx)),
            _ => None,
        };
        if let Some(element) = special {
            return div()
                .w_full()
                .px(theme::ROW_INSET)
                .child(element)
                .into_any_element();
        }
        let base = h_flex()
            .id(("scm-row", index))
            .group(hover.clone())
            .w_full()
            .h(theme::ROW_HEIGHT)
            .pr_1()
            .gap_1()
            .rounded(theme::RADIUS)
            .overflow_hidden()
            .text_size(theme::TEXT_BODY)
            .cursor_pointer()
            .when(!matches!(row, Row::File(..)), |base| {
                base.hover(|row| row.bg(colors.hover))
            });
        let row = match row {
            Row::Group(_) | Row::Commit(_) => unreachable!("handled above"),
            Row::Heading(g, side, count) => self.scm_heading_row(g, side, count, base, cx),
            Row::Folder(g, folder, side) => self.scm_folder_row(g, folder, side, base, cx),
            Row::File(g, i, side, depth) => {
                self.scm_file_row(index, g, i, side, depth, base, hover, cx)
            }
            Row::Outgoing(g) => self.scm_outgoing_row(g, base, cx),
            Row::OutgoingCommit(g, i) => self.scm_outgoing_commit_row(g, i, base, cx),
            Row::OutgoingNote(g) => self.scm_outgoing_note_row(g, base, cx),
        };
        div()
            .id(("scm-row-bounds", index))
            .w_full()
            .px(theme::ROW_INSET)
            .child(row)
            .map(|row| {
                #[cfg(test)]
                let row = {
                    use gpui_kit::test::TestSupportExt;
                    row.test_support()
                };
                row
            })
            .into_any_element()
    }

    /// The repository name, branch and sync actions share one line, so many clean
    /// repositories stay compact; only an error takes a second, red line under them.
    /// Long identifiers truncate with an ellipsis, the branch after the name.
    fn scm_repo_row(
        &self,
        index: usize,
        g: usize,
        hover: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let group = &self.groups[g];
        let worktree = &group.repo.worktree;
        let name = worktree
            .file_name()
            .unwrap_or(worktree.as_os_str())
            .to_string_lossy()
            .replace(SINGLE_LINE, "⏎");
        let parent = self
            .root
            .as_deref()
            .and_then(|root| worktree.parent()?.strip_prefix(root).ok())
            .map(|path| path.to_string_lossy().replace(SINGLE_LINE, "⏎"))
            .filter(|path| !path.is_empty());
        // VS Code's status items: the branch (opens 签出到…) and, with an upstream,
        // 拉取 incoming commits or 同步更改 with ↓M ↑N. A failed status is a red line below.
        let status = group.status.as_ref().and_then(|s| s.as_ref().ok());
        let error = match &group.status {
            Some(Err(error)) => Some(format!("错误：{error}")),
            _ => None,
        };
        let branch = status.map(|s| s.branch.as_deref().unwrap_or("未知分支").to_string());
        let sync = status
            .and_then(|s| Some((s.upstream.clone()?, s.behind, s.ahead)))
            .map(|(upstream, behind, ahead)| {
                let counts = (behind > 0 || ahead > 0).then(|| format!("{behind}↓ {ahead}↑"));
                (upstream, behind, counts)
            });
        let count = status.map(|_| self.review_nav.total(g)).filter(|&n| n > 0);
        let done = self.review_nav.reviewed(g);
        let label = format!(
            "仓库 {name} · {}{}",
            error.as_deref().or(branch.as_deref()).unwrap_or_default(),
            sync.as_ref()
                .and_then(|(_, _, counts)| counts.as_ref())
                .map(|counts| format!(" · {counts}"))
                .unwrap_or_default()
        );
        let mut title = soft_breaks(&name);
        let name_len = title.len();
        if let Some(parent) = &parent {
            title.push_str("  ");
            title.push_str(&soft_breaks(parent));
        }
        let dim = HighlightStyle {
            color: Some(colors.muted),
            font_weight: Some(FontWeight::NORMAL),
            ..Default::default()
        };
        let title_text = StyledText::new(title.clone())
            .with_highlights((name_len < title.len()).then_some((name_len..title.len(), dim)));
        let tooltip = worktree.display().to_string();
        let id = group.repo.id.clone();
        let weak = cx.weak_entity();
        let expanded = group.expanded;
        // The name owns the space the branch does not need; it truncates before the actions.
        let name_line = div()
            .id(("scm-repo-name", g))
            .test_support()
            .min_w_0()
            .flex_shrink(1.)
            .truncate()
            .py(theme::SCM_LINE_PAD)
            .text_size(theme::TEXT_BODY)
            .line_height(theme::SCM_DETAIL_LINE)
            .font_weight(FontWeight::MEDIUM)
            .child(title_text);
        let pending = group.write_pending;
        let commit_unavailable = self.scm_commit_unavailable(g);
        let commit_disabled = commit_unavailable.is_some();
        let commit_bg = if commit_disabled {
            colors.keycap
        } else {
            colors.commit
        };
        let commit_fg = if commit_disabled {
            colors.muted
        } else {
            colors.commit_fg
        };
        let actions = h_flex()
            .flex_shrink_0()
            .h(theme::ROW_HEIGHT)
            .gap_0()
            .child(
                action(("scm-repo-graph", g), IconName::GitGraph, "Git 图", cx).on_click(
                    cx.listener({
                        let id = id.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(g) = this.group_of(&id) {
                                this.open_git_graph(g, window, cx);
                            }
                        }
                    }),
                ),
            )
            .child(
                Button::new(("scm-repo-commit", g))
                    .xsmall()
                    .w(theme::ROW_HEIGHT)
                    .h(theme::ROW_HEIGHT)
                    .p_0()
                    .rounded(theme::RADIUS)
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(commit_bg)
                            .foreground(commit_fg)
                            .hover(colors.commit_hover)
                            .active(colors.commit_hover),
                    )
                    .bg(commit_bg)
                    .border_1()
                    .border_color(colors.card_border)
                    .text_color(commit_fg)
                    .child(
                        Icon::new(IconName::Check)
                            .size(theme::ICON_SIZE)
                            .text_color(commit_fg),
                    )
                    .tooltip(commit_unavailable.unwrap_or("提交（⌘Enter）"))
                    .accessibility_label("提交（⌘Enter）")
                    .disabled(commit_disabled)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.scm_commit(id.clone(), CommitMode::Commit, window, cx)
                        }
                    })),
            )
            .child({
                let menu_repo = id.clone();
                action(("scm-repo-more", g), IconName::Ellipsis, "更多操作", cx).dropdown_menu(
                    move |menu, _, cx| {
                        let view = weak.clone();
                        let Some(this) = weak.upgrade() else {
                            return menu;
                        };
                        let this = this.read(cx);
                        // The list may have changed since this row was drawn.
                        let Some(g) = this.group_of(&menu_repo) else {
                            return menu;
                        };
                        let extra = this.is_extra_repo(g, cx);
                        this.scm_menu(g, menu, view, extra)
                    },
                )
            });
        // A status item: icon and caption text that wraps, with the same hover and pressed
        // colors as the icon buttons beside it (the list hover would vanish on a hovered row).
        let item = |id: (&'static str, usize), icon: IconName, text: Option<String>| {
            h_flex()
                .id(id)
                .min_w_0()
                .flex_shrink(1.)
                .items_center()
                .gap_1()
                .px_1()
                .my(theme::SCM_LINE_PAD)
                .rounded(theme::RADIUS)
                .text_size(theme::TEXT_CAPTION)
                .line_height(theme::SCM_DETAIL_LINE)
                .text_color(colors.muted)
                .when(!pending, |item| {
                    item.cursor_pointer()
                        .hover(|item| item.bg(colors.control_hover).text_color(colors.foreground))
                        .active(|item| item.bg(colors.control_active))
                })
                .when(pending, |item| {
                    item.opacity(theme::DIMMED_OPACITY).cursor_default()
                })
                .child(
                    div()
                        .h(theme::SCM_DETAIL_LINE)
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .child(Icon::new(icon).size(theme::SMALL_ICON_SIZE)),
                )
                .when_some(text, |item, text| {
                    item.child(div().min_w_0().truncate().child(soft_breaks(&text)))
                })
        };
        let publish = status.is_some_and(|s| {
            s.upstream.is_none()
                && !s.upstream_configured
                && !matches!(s.oid.as_deref(), None | Some("(initial)"))
                && s.branch.as_deref() != Some("(detached)")
        });
        let has_status = branch.is_some() || sync.is_some() || publish;
        // Branch, sync and publish follow the name on the same line; they may truncate
        // before the fixed actions at the right edge.
        let status_items = h_flex()
            .min_w_0()
            .flex_shrink(1.)
            .items_center()
            .gap_1()
            .when_some(branch, |status_items, branch| {
                let tooltip = format!("{branch}，签出分支…");
                status_items.child(
                    item(("scm-repo-branch", g), IconName::GitBranch, Some(branch))
                        .debug_selector(|| "scm-repo-branch".into())
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                                .build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if !this.groups.get(g).is_some_and(|g| g.write_pending) {
                                this.open_branch_picker(g, window, cx);
                            }
                        })),
                )
            })
            .when_some(sync, |status_items, (upstream, behind, counts)| {
                let pull = behind > 0;
                let mut tooltip = if pull {
                    format!("从 {upstream} 拉取 {behind} 个提交")
                } else {
                    match &counts {
                        Some(counts) => format!("同步更改 {counts}（{upstream}）"),
                        None => format!("同步更改（{upstream}）"),
                    }
                };
                if let Some(error) = &group.remote_error {
                    tooltip.push_str(&format!("\n远端检查失败，提交数可能尚未更新：{error}"));
                }
                let (id, operation) = if pull {
                    ("scm-repo-pull", WriteOperation::Pull)
                } else {
                    ("scm-repo-sync", WriteOperation::Sync)
                };
                status_items.child(
                    Button::new((id, g))
                        .xsmall()
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .foreground(colors.muted)
                                .hover(colors.control_hover)
                                .active(colors.control_active),
                        )
                        .icon(IconName::RefreshCw)
                        .loading_icon(IconName::RefreshCw)
                        .loading(pending)
                        .when_some(counts, |button, counts| button.label(counts))
                        .h(theme::SCM_DETAIL_LINE)
                        .my(theme::SCM_LINE_PAD)
                        .disabled(pending)
                        .accessibility_label(tooltip.clone())
                        .tooltip(tooltip)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(request) = this.scm_request(g, operation.clone()) {
                                this.request_git_write(request, window, cx);
                            }
                        })),
                )
            })
            .when(publish, |status_items| {
                status_items.child(
                    action(("scm-publish", g), IconName::Cloud, "发布分支", cx)
                        .disabled(pending)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_publish_branch(g, window, cx);
                        })),
                )
            });
        let left = h_flex()
            .min_w_0()
            .flex_1()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id(("scm-repo-fold", g))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(format!(
                        "{}仓库 {name}",
                        if expanded { "折叠" } else { "展开" }
                    ))
                    .h(theme::ROW_HEIGHT)
                    .w(theme::TWISTY_WIDTH)
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(chevron(expanded, colors.muted))
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(g) = this.group_of(&id) {
                                this.groups[g].expanded = !this.groups[g].expanded;
                                this.rebuild_rows();
                                cx.notify();
                            }
                        }
                    })),
            )
            .child(name_line)
            .when_some(count, |row, n| {
                row.child(
                    div()
                        .id(("scm-repo-count", g))
                        .test_support()
                        .flex_shrink_0()
                        .aria_label(format!("{n} 个变更文件，已阅 {done}"))
                        .rounded(theme::RADIUS)
                        .bg(colors.keycap)
                        .px_1()
                        .text_size(theme::TEXT_SECTION)
                        .text_color(if done == n {
                            colors.added
                        } else {
                            colors.muted
                        })
                        .child(format!("{done}/{n}")),
                )
            })
            .when(has_status, |left| left.child(status_items));
        v_flex()
            .id(("scm-row", index))
            .debug_selector(|| "scm-repo-row".into())
            .group(hover)
            .w_full()
            .pl(theme::ROW_INSET)
            .pr_1()
            .items_start()
            .rounded(theme::RADIUS)
            .cursor_pointer()
            .hover(|row| row.bg(colors.hover))
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_expanded(expanded)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .child(left)
                    .child(actions),
            )
            .when_some(error, |row, error| {
                row.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pl(theme::ICON_SIZE + theme::ROW_INSET)
                        .py(theme::SCM_LINE_PAD)
                        .text_size(theme::TEXT_CAPTION)
                        .line_height(theme::SCM_DETAIL_LINE)
                        .text_color(colors.deleted)
                        .child(soft_breaks(&error)),
                )
            })
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(g) = this.group_of(&id) else { return };
                if cx.global::<crate::settings::Settings>().combined_review {
                    if !this.groups[g].expanded {
                        this.groups[g].expanded = true;
                        this.rebuild_rows();
                    }
                    this.open_combined(g, window, cx);
                } else {
                    this.groups[g].expanded = !this.groups[g].expanded;
                    this.scm_repo = Some(id.clone());
                    this.rebuild_rows();
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    pub(super) fn scm_commit_unavailable(&self, g: usize) -> Option<&'static str> {
        let group = &self.groups[g];
        if self.review_nav.hidden(g).is_some() {
            Some("请切回全部，核对被筛选隐藏的文件后再提交")
        } else if group.write_pending {
            Some("Git 操作进行中，请稍候")
        } else {
            match &group.status {
                Some(Ok(status))
                    if status
                        .changes
                        .iter()
                        .any(|c| c.kind == ChangeKind::Conflict) =>
                {
                    Some("请先解决合并冲突")
                }
                Some(Ok(status)) if status.changes.is_empty() => Some("没有可提交的更改"),
                Some(Ok(_)) => None,
                _ => Some("仓库状态不可用，暂时无法提交"),
            }
        }
    }

    /// The repository's message box, under the repository header.
    fn scm_commit_row(&self, g: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let group = &self.groups[g];
        let id = group.repo.id.clone();
        let name = group
            .repo
            .worktree
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(SINGLE_LINE, "⏎");
        let pending = group.write_pending;
        v_flex()
            .id(("scm-composer", g))
            .test_support()
            .w_full()
            .pl(theme::ROW_INSET + theme::ICON_SIZE + theme::ROW_INSET)
            .pr_1()
            .pt_1()
            .pb_2()
            .gap_2()
            .child(
                // ⌘Enter commits; capture it before the textarea inserts a line break.
                div()
                    .flex()
                    .items_start()
                    .w_full()
                    .rounded(theme::RADIUS)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.input_bg)
                    .capture_action(cx.listener({
                        let id = id.clone();
                        move |this, action: &Enter, window, cx| {
                            if action.secondary {
                                cx.stop_propagation();
                                this.scm_commit(id.clone(), CommitMode::Commit, window, cx);
                            }
                        }
                    }))
                    .child(
                        // One line is as tall as the action button and sits at its center.
                        div()
                            .flex()
                            .items_center()
                            .flex_1()
                            .min_w_0()
                            .min_h(theme::ROW_HEIGHT)
                            .child(
                                Textarea::new(&group.commit_input)
                                    .text_size(theme::TEXT_BODY)
                                    .line_height(theme::SCM_DETAIL_LINE)
                                    .small()
                                    .flex_1()
                                    .min_w_0()
                                    .appearance(false)
                                    .disabled(pending)
                                    .aria_label(format!("{name} 的提交消息")),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn scm_heading_row(
        &self,
        g: usize,
        side: DiffSide,
        count: usize,
        base: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let filtered = self.review_nav.hidden(g).is_some();
        let toggle = self.scm_paths(g, None, side);
        let discard = matches!(side, DiffSide::Worktree)
            .then(|| self.scm_discard(g, None))
            .flatten();
        let pending = self.groups[g].write_pending;
        let has_discard = matches!(side, DiffSide::Worktree)
            && self.groups[g]
                .status
                .as_ref()
                .and_then(|status| status.as_ref().ok())
                .is_some_and(|status| {
                    status
                        .changes
                        .iter()
                        .any(|change| change.unstaged() && change.kind != ChangeKind::Conflict)
                });
        let collapsed = match side {
            DiffSide::Staged => self.groups[g].staged_collapsed,
            DiffSide::Worktree => self.groups[g].changes_collapsed,
        };
        base.pl(theme::TREE_BASE)
            .text_color(colors.foreground)
            .role(Role::TreeItem)
            .aria_expanded(!collapsed)
            .child(chevron(!collapsed, colors.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(theme::TEXT_SECTION)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.muted)
                    .child(match side {
                        DiffSide::Staged => "暂存的更改",
                        DiffSide::Worktree => "更改",
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .when(has_discard, |actions| {
                        actions.child(
                            action(("scm-discard-all", g), IconName::Undo2, "放弃所有更改", cx)
                                .disabled(discard.is_none())
                                .when(filtered, |b| b.tooltip("请切回全部后再批量放弃"))
                                .when(pending, |button| button.tooltip("Git 操作进行中，请稍候"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(request) = &discard {
                                        this.request_git_write(request.clone(), window, cx);
                                    }
                                })),
                        )
                    })
                    .map(|actions| {
                        let (icon, label) = match side {
                            DiffSide::Staged => (IconName::Minus, "取消暂存所有更改"),
                            DiffSide::Worktree => (IconName::Plus, "暂存所有更改"),
                        };
                        actions.child(
                            action(("scm-all", g * 2 + side as usize), icon, label, cx)
                                .disabled(toggle.is_none())
                                .when(filtered, |b| b.tooltip("请切回全部后再批量操作"))
                                .when(pending, |button| button.tooltip("Git 操作进行中，请稍候"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(request) = &toggle {
                                        this.request_git_write(request.clone(), window, cx);
                                    }
                                })),
                        )
                    }),
            )
            .child(count_badge(count, colors.muted))
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(group) = this.groups.get_mut(g) else {
                    return;
                };
                match side {
                    DiffSide::Staged => group.staged_collapsed = !group.staged_collapsed,
                    DiffSide::Worktree => group.changes_collapsed = !group.changes_collapsed,
                }
                this.rebuild_rows();
                cx.notify();
            }))
            .into_any_element()
    }

    /// "未推送的提交", VS Code's 同步更改 as a section: the commits only this clone has.
    fn scm_outgoing_row(
        &self,
        g: usize,
        base: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let group = &self.groups[g];
        let collapsed = group.outgoing_collapsed;
        let ahead = group.ahead();
        let upstream = group
            .status
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .and_then(|s| s.upstream.clone())
            .unwrap_or_default();
        let push = self.scm_push(g);
        base.pl(theme::TREE_BASE)
            .text_color(colors.foreground)
            .role(Role::TreeItem)
            .aria_expanded(!collapsed)
            .child(chevron(!collapsed, colors.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(theme::TEXT_SECTION)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.muted)
                    .child("未推送的提交"),
            )
            .child(
                Button::new(("scm-push", g))
                    .xsmall()
                    .ghost()
                    .icon(IconName::ArrowUp)
                    .label("推送")
                    .tooltip(format!("推送到 {upstream}"))
                    .disabled(push.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(request) = push.clone() {
                            this.request_git_write(request, window, cx);
                        }
                    })),
            )
            .child(count_badge(ahead, colors.muted))
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(group) = this.groups.get_mut(g) else {
                    return;
                };
                group.outgoing_collapsed = !group.outgoing_collapsed;
                this.rebuild_rows();
                cx.notify();
            }))
            .into_any_element()
    }

    fn scm_outgoing_commit_row(
        &self,
        g: usize,
        i: usize,
        base: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let Some(commit) = self.groups[g].outgoing.as_ref().ok().and_then(|c| c.get(i)) else {
            return base.into_any_element();
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let ms = commit.time.saturating_mul(1000);
        let time = crate::time::relative_time(ms, now, crate::time::local_offset(ms));
        let subject = commit.subject.replace(SINGLE_LINE, "⏎");
        let empty = subject.trim().is_empty();
        let tooltip = format!("{} {}", commit.short, commit.subject);
        base.pl(theme::TREE_BASE + theme::TREE_STEP + theme::TWISTY_WIDTH)
            .cursor_default()
            .aria_label(format!("未推送的提交 · {} · {}", commit.short, subject))
            .child(
                Icon::new(IconName::GitCommitHorizontal)
                    .size(theme::ICON_SIZE)
                    .text_color(colors.muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(if empty {
                        colors.muted
                    } else {
                        colors.foreground
                    })
                    .child(if empty {
                        "（没有提交说明）".into()
                    } else {
                        subject
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(theme::TEXT_CAPTION)
                    .text_color(colors.muted)
                    .child(commit.short.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .pl_1()
                    .text_size(theme::TEXT_CAPTION)
                    .text_color(colors.muted)
                    .child(time),
            )
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            })
            .into_any_element()
    }

    fn scm_outgoing_note_row(
        &self,
        g: usize,
        base: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let group = &self.groups[g];
        let (text, color) = match &group.outgoing {
            Err(error) => (format!("无法列出未推送的提交：{error}"), colors.deleted),
            Ok(listed) => (
                format!(
                    "还有 {} 个更早的提交没有列出",
                    group.ahead().saturating_sub(listed.len())
                ),
                colors.muted,
            ),
        };
        base.pl(theme::TREE_BASE + theme::TREE_STEP + theme::TWISTY_WIDTH)
            .cursor_default()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(theme::TEXT_CAPTION)
                    .text_color(color)
                    .child(text),
            )
            .into_any_element()
    }

    fn scm_folder_row(
        &self,
        g: usize,
        folder: super::scm_tree::FolderRow,
        side: DiffSide,
        base: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let collapsed = match side {
            DiffSide::Staged => &self.groups[g].staged_folders_collapsed,
            DiffSide::Worktree => &self.groups[g].changes_folders_collapsed,
        };
        let expanded = !folder.is_collapsed(collapsed);
        let name = folder.label.to_string_lossy().replace(SINGLE_LINE, "⏎");
        let tooltip = self.groups[g]
            .repo
            .worktree
            .join(&folder.path)
            .display()
            .to_string();
        base.pl(theme::TREE_BASE + theme::TREE_STEP * (folder.depth + 1) as f32)
            .role(Role::TreeItem)
            .aria_label(format!(
                "{} · {}",
                match side {
                    DiffSide::Staged => "暂存的更改",
                    DiffSide::Worktree => "更改",
                },
                tooltip
            ))
            .aria_expanded(expanded)
            .child(chevron(expanded, colors.muted))
            .child(
                Icon::new(if expanded {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                })
                .size(theme::FILE_ICON_SIZE)
                .text_color(colors.muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name),
            )
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(group) = this.groups.get_mut(g) else {
                    return;
                };
                let collapsed = match side {
                    DiffSide::Staged => &mut group.staged_folders_collapsed,
                    DiffSide::Worktree => &mut group.changes_folders_collapsed,
                };
                if folder.is_collapsed(collapsed) {
                    for path in folder.paths() {
                        collapsed.remove(path);
                    }
                } else {
                    collapsed.insert(folder.path.clone());
                }
                this.rebuild_rows();
                cx.notify();
            }))
            .map(|row| {
                #[cfg(test)]
                let row = {
                    use gpui_kit::test::TestSupportExt;
                    row.test_support()
                };
                row
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn scm_file_row(
        &self,
        index: usize,
        g: usize,
        i: usize,
        side: DiffSide,
        depth: usize,
        base: Stateful<Div>,
        hover: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let Some(Ok(status)) = &self.groups[g].status else {
            return base.into_any_element();
        };
        let change = &status.changes[i];
        let file_path = self.groups[g].repo.worktree.join(&change.path);
        let discard = matches!(side, DiffSide::Worktree)
            .then(|| self.scm_discard(g, Some(i)))
            .flatten();
        let toggle = self.scm_paths(g, Some(i), side);
        let mut decoration = super::decoration(change);
        if matches!(side, DiffSide::Staged) && change.index != b'.' {
            // The staged row reflects the index side (e.g. A or R), not the worktree.
            let staged = workspace_editor_git::Change {
                worktree: b'.',
                ..change.clone()
            };
            decoration = super::decoration(&staged);
        }
        let color = colors.decoration(decoration.kind);
        let deleted = decoration.letter == 'D';
        let name = change
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(SINGLE_LINE, "⏎");
        let conflicted = change.kind == ChangeKind::Conflict;
        let tooltip = if conflicted {
            format!("合并冲突：{}", file_path.display())
        } else {
            file_path.display().to_string()
        };
        let reviewed = self.review_nav.progress_for(g, i);
        let section = self.review_section(g, i, side);
        let open_diff = self
            .diff
            .tab
            .as_ref()
            .and_then(super::DiffTab::request)
            .is_some_and(|request| {
                request.repo.id == self.groups[g].repo.id
                    && !conflicted
                    && match &request.operation {
                        workspace_editor_git::Operation::Diff {
                            side: open,
                            path,
                            original_path,
                        } => {
                            matches!(open, DiffSide::Staged) == matches!(side, DiffSide::Staged)
                                && change.kind != ChangeKind::Untracked
                                && change.path == *path
                                && change.original_path == *original_path
                        }
                        workspace_editor_git::Operation::UntrackedDiff { path } => {
                            change.kind == ChangeKind::Untracked && change.path == *path
                        }
                        _ => false,
                    }
            });
        let selected = if self.active == super::Pane::Combined {
            self.reviewing_row(g, i, side)
        } else {
            open_diff
        };
        // Only display data already obtained for this exact side. No per-row Git queries.
        let stats = self.review_stats(g, i, side).or_else(|| {
            let doc = self.diff.doc.as_ref()?;
            (open_diff && !self.diff.loading && !self.diff.stale && doc.added + doc.removed > 0)
                .then_some((doc.added, doc.removed))
        });
        let untracked = change.kind == ChangeKind::Untracked;
        // The row the keyboard is on, so Tab into the panel and ↑ / ↓ have something to show.
        let keyboard = self.scm_selected.as_ref().is_some_and(|selected| {
            self.scm_target(index)
                .is_some_and(|target| target.same_row(selected))
        });
        let (toggle_icon, toggle_label) = match side {
            DiffSide::Staged => (IconName::Minus, "取消暂存更改"),
            DiffSide::Worktree => (IconName::Plus, "暂存更改"),
        };
        let discard_label = if untracked {
            "删除文件"
        } else {
            "放弃更改"
        };
        let weak = cx.weak_entity();
        let context_file = file_path.clone();
        let context_toggle = toggle.clone();
        let context_discard = discard.clone();
        let open_file = file_path.clone();
        let select_repo = self.groups[g].repo.id.clone();
        let select_path = change.path.clone();
        let action_slot = h_flex()
            .relative()
            .flex_shrink_0()
            .justify_end()
            .when(stats.is_some(), |slot| slot.min_w(theme::ROW_HEIGHT * 3.))
            .child(
                hover_actions(hover.clone())
                    .id(("scm-file-actions", index))
                    .child(
                        action(("scm-open", index), IconName::File, "打开文件", cx).on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.scm_open_file(&open_file, window, cx);
                            }),
                        ),
                    )
                    .when_some(discard, |actions, request| {
                        actions.child(
                            action(("scm-discard", index), IconName::Undo2, discard_label, cx)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.request_git_write(request.clone(), window, cx);
                                })),
                        )
                    })
                    .when_some(toggle, |actions, request| {
                        actions.child(
                            action(("scm-stage", index), toggle_icon, toggle_label, cx).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.request_git_write(request.clone(), window, cx);
                                }),
                            ),
                        )
                    })
                    .map(|actions| {
                        #[cfg(test)]
                        let actions = {
                            use gpui_kit::test::TestSupportExt;
                            actions.test_support()
                        };
                        actions
                    }),
            )
            .when_some(stats, |slot, (added, removed)| {
                slot.child(
                    h_flex()
                        .absolute()
                        .right_0()
                        .h_full()
                        .gap_1()
                        .id(("scm-stats", index))
                        .test_support()
                        .aria_label(format!("新增 {added} 行，删除 {removed} 行"))
                        .group_hover(hover, |stats| stats.invisible())
                        .text_size(theme::TEXT_SECTION)
                        .when(added != 0, |row| {
                            row.child(
                                div()
                                    .text_color(if selected {
                                        colors.selected_fg
                                    } else {
                                        colors.added
                                    })
                                    .child(format!("+{}", compact_count(added))),
                            )
                        })
                        .when(removed != 0, |row| {
                            row.child(
                                div()
                                    .text_color(if selected {
                                        colors.selected_fg
                                    } else {
                                        colors.deleted
                                    })
                                    .child(format!("−{}", compact_count(removed))),
                            )
                        }),
                )
            });
        base.test_support()
            .pl(theme::TREE_BASE + theme::TREE_STEP * (depth + 1) as f32)
            .child(div().w(theme::TWISTY_WIDTH).flex_shrink_0()
                .when_some(section, |slot, section| slot.child(self.review_tree_mark(index, section, reviewed, cx)))
                .when(reviewed && section.is_none(), |slot| {
                slot.child(div().id(("scm-reviewed", index)).test_support().aria_label("当前磁盘文件已审阅")
                    .child(Icon::new(IconName::Check).size(theme::SMALL_ICON_SIZE)
                        .text_color(if selected { colors.selected_fg } else { colors.added })))
            }))
            .role(Role::Button)
            .aria_selected(selected)
            .aria_label(format!(
                "{} · {} · {}{}",
                match side {
                    DiffSide::Staged => "暂存的更改",
                    DiffSide::Worktree => "更改",
                },
                self.groups[g].repo.worktree.display(),
                change.path.display(),
                if reviewed { " · 当前磁盘文件已审阅" } else { "" }
            ))
            .when(selected, |row| {
                row.bg(colors.selected).text_color(colors.selected_fg)
            })
            // The keyboard's current row, while the panel has the focus.
            .when(!selected && keyboard, |row| row.bg(colors.hover))
            .hover(|row| {
                row.bg(if selected {
                    colors.selected
                } else {
                    colors.hover
                })
            })
            .child(if conflicted {
                div()
                    .id(("scm-conflict-icon", index))
                    .size(theme::FILE_ICON_SIZE)
                    .aria_label("合并冲突")
                    .child(
                        Icon::new(IconName::GitMerge)
                            .size(theme::FILE_ICON_SIZE)
                            .text_color(colors.conflict),
                    )
                    .map(|icon| {
                        #[cfg(test)]
                        let icon = {
                            use gpui_kit::test::TestSupportExt;
                            icon.test_support()
                        };
                        icon
                    })
                    .into_any_element()
            } else {
                file_icons::icon(file_icons::for_file(&name)).into_any_element()
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(if selected { colors.selected_fg } else { color })
                    .when(deleted, |name| name.line_through())
                    .child(name),
            )
            .child(
                action_slot,
            )
            .child(
                div()
                    .id(("scm-status", index))
                    .map(|tag| {
                        #[cfg(test)]
                        let tag = {
                            use gpui_kit::test::TestSupportExt;
                            tag.test_support()
                        };
                        tag
                    })
                    .w(theme::DECORATION_WIDTH)
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .text_size(theme::TEXT_CAPTION)
                    .text_color(if selected { colors.selected_fg } else { color })
                    .child(decoration.letter.to_string()),
            )
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let Some(g) = this.group_of(&select_repo) else { return };
                let Some(Ok(status)) = &this.groups[g].status else { return };
                // A refresh between paint and click can reorder paths or change sides.
                let matches = |c: &workspace_editor_git::Change| c.path == select_path && super::in_change_group(c, side);
                let Some(i) = (status.changes.get(i).is_some_and(matches)).then_some(i)
                    .or_else(|| status.changes.iter().position(matches)) else { return };
                this.scm_select_target(
                    ScmSelection {
                        repo: select_repo.clone(),
                        path: select_path.clone(),
                        side,
                    },
                    cx,
                );
                if event.click_count() >= 2 || !cx.global::<crate::settings::Settings>().combined_review {
                    this.open_diff(g, i, side, window, cx);
                } else {
                    this.review_change(g, i, side, window, cx);
                }
            }))
            .context_menu(move |menu, _, _| {
                let view = weak.clone();
                let path = context_file.clone();
                super::menu_style::compact_menu(menu)
                    .item(
                        PopupMenuItem::new("打开文件").on_click(move |_, window, cx| {
                            let _ =
                                view.update(cx, |this, cx| this.scm_open_file(&path, window, cx));
                        }),
                    )
                    .when_some(context_toggle.clone(), |menu, request| {
                        menu.item(git_menu_item(toggle_label, request, weak.clone()))
                    })
                    .when_some(context_discard.clone(), |menu, request| {
                        menu.item(git_menu_item(
                            if untracked {
                                "删除文件…"
                            } else {
                                "放弃更改…"
                            },
                            request,
                            weak.clone(),
                        ))
                    })
            })
            .into_any_element()
    }
}

impl Workbench {
    /// The row keys belong to the list itself. A button inside the panel keeps its own
    /// Enter and Space, so a focused control is never answered by the list instead.
    fn scm_keys_here(&self, window: &Window) -> bool {
        self.sidebar == Sidebar::SourceControl
            && self.active != super::Pane::Combined
            && !self.review_hides_sidebar(window)
            && self.scm_focus.is_focused(window)
    }

    /// Escape in the repository filter: empty it, show every repository again and hand the
    /// focus back to the sidebar.
    pub(super) fn scm_clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scm_filter_open = false;
        self.scm_filter
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.scm_filter_query.clear();
        self.rebuild_rows();
        if self.using_review_queue() {
            self.focus_review(window, cx);
        } else {
            self.scm_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// What the keyboard acts on at `index`, if that row is a file.
    pub(super) fn scm_target(&self, index: usize) -> Option<ScmSelection> {
        let Row::File(g, i, side, _) = self.rows.get(index)? else {
            return None;
        };
        let group = self.groups.get(*g)?;
        let status = group.status.as_ref()?.as_ref().ok()?;
        let change = status.changes.get(*i)?;
        Some(ScmSelection {
            repo: group.repo.id.clone(),
            path: change.path.clone(),
            side: *side,
        })
    }

    /// The selected row, preferring the side it was on. Staging moves the file to the
    /// other group, and falling back by path lets the selection follow it there.
    pub(super) fn scm_selected_index(&self) -> Option<usize> {
        let selected = self.scm_selected.as_ref()?;
        let mut same_file = None;
        for index in 0..self.rows.len() {
            let Some(target) = self.scm_target(index) else {
                continue;
            };
            if target.same_row(selected) {
                return Some(index);
            }
            if same_file.is_none() && target.same_file(selected) {
                same_file = Some(index);
            }
        }
        same_file
    }

    /// A click: remember the row without taking the focus away from where the click puts it.
    /// The target comes from what was painted, not from a row index a rebuild may have moved.
    fn scm_select_target(&mut self, target: ScmSelection, cx: &mut Context<Self>) {
        self.scm_repo = Some(target.repo.clone());
        self.scm_selected = Some(target);
        cx.notify();
    }

    fn scm_select_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.scm_target(index) else {
            return;
        };
        self.scm_repo = Some(target.repo.clone());
        self.scm_selected = Some(target);
        self.scm_list.scroll_to_reveal_item(index);
        self.scm_focus.focus(window, cx);
        cx.notify();
    }

    fn scm_move_selection(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.scm_selected_index();
        let next = match current {
            Some(current) if forward => {
                (current + 1..self.rows.len()).find(|&index| self.scm_target(index).is_some())
            }
            Some(current) => (0..current)
                .rev()
                .find(|&index| self.scm_target(index).is_some()),
            None => (0..self.rows.len()).find(|&index| self.scm_target(index).is_some()),
        };
        if let Some(index) = next.or(current) {
            self.scm_select_row(index, window, cx);
        }
    }

    fn scm_open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.scm_selected_index() else {
            return;
        };
        let Some(Row::File(g, i, side, _)) = self.rows.get(index).cloned() else {
            return;
        };
        self.open_diff(g, i, side, window, cx);
        // The diff takes the focus; the list keeps it so ↑ / ↓ still move.
        self.scm_focus.focus(window, cx);
    }

    fn scm_toggle_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.scm_selected_index() else {
            return;
        };
        let Some(Row::File(g, i, side, _)) = self.rows.get(index).cloned() else {
            return;
        };
        if let Some(request) = self.scm_paths(g, Some(i), side) {
            self.request_git_write(request, window, cx);
        }
    }

    fn scm_discard_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.scm_selected_index() else {
            return;
        };
        let Some(Row::File(g, i, side, _)) = self.rows.get(index).cloned() else {
            return;
        };
        if !matches!(side, DiffSide::Worktree) {
            return;
        }
        if let Some(request) = self.scm_discard(g, Some(i)) {
            self.request_git_write(request, window, cx);
        }
    }

    /// ⇧⌃G and the palette: focus the active review or Git operations panel.
    pub(super) fn focus_source_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = Sidebar::SourceControl;
        self.sidebar_visible = true;
        self.enter_review(window, cx);
        self.remember_layout(true, cx);
        if self.using_review_queue() {
            self.restore_review_sidebar(window, cx);
            self.focus_review(window, cx);
            cx.notify();
            return;
        }
        self.focus_git_operations(window, cx);
    }

    pub(super) fn focus_git_operations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scm_selected_index().is_none()
            && let Some(index) =
                (0..self.rows.len()).find(|&index| self.scm_target(index).is_some())
        {
            self.scm_list.scroll_to_reveal_item(index);
            self.scm_selected = self.scm_target(index);
        }
        self.scm_focus.focus(window, cx);
        cx.notify();
    }
}

fn git_menu_item(label: &str, request: WriteRequest, view: WeakEntity<Workbench>) -> PopupMenuItem {
    PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| {
            this.request_git_write(request.clone(), window, cx)
        });
    })
}

/// Lets a long name wrap after `/`, `-` and `_` (gpui keeps `a-b` and `a_b` together and
/// otherwise breaks before `/`), so branch and repository names wrap instead of being cut.
fn soft_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        out.push(c);
        if matches!(c, '/' | '-' | '_') {
            out.push('\u{200B}');
        }
    }
    out
}

#[cfg(test)]
#[path = "scm_ui_tests.rs"]
mod ui_tests;

#[cfg(test)]
mod tests {
    use super::soft_breaks;

    #[test]
    fn long_names_wrap_after_separators() {
        assert_eq!(soft_breaks("main"), "main");
        assert_eq!(
            soft_breaks("feature/pay-q4_x"),
            "feature/\u{200B}pay-\u{200B}q4_\u{200B}x"
        );
        assert_eq!(soft_breaks("功能/分支"), "功能/\u{200B}分支");
    }
}
