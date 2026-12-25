//! Window chrome: the unified title bar with its command center.

use super::{Pane, Workbench};
use crate::indent::Indent;
use crate::theme;
use gpui_kit::{
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable, TitleBar,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use workspace_editor_git::ChangeKind;

fn status_item(id: &'static str, colors: theme::Colors) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h_full()
        .px_2()
        .gap_1()
        .flex_shrink_0()
        .text_color(colors.muted)
}

fn status_action(
    id: &'static str,
    label: impl Into<SharedString>,
    colors: theme::Colors,
) -> gpui_kit::base::Button {
    status_button(id, label, colors.foreground, colors)
}

/// `active` is the text color on hover and keyboard focus.
fn status_button(
    id: &'static str,
    label: impl Into<SharedString>,
    active: Hsla,
    colors: theme::Colors,
) -> gpui_kit::base::Button {
    gpui_kit::base::Button::new(id)
        .accessibility_label(label)
        .h_full()
        .px_2()
        .gap_1()
        .min_w_0()
        .cursor_default()
        .hover(move |item| item.bg(colors.hover).text_color(active))
        .focus_visible(move |item| item.bg(colors.input_bg).text_color(active))
}

/// A failure or conflict entry: semantic color and icon next to the words, so the state is
/// not conveyed by color alone. It keeps its color on hover instead of turning into an
/// ordinary status action.
fn status_alert_action(
    id: &'static str,
    label: impl Into<SharedString>,
    color: Hsla,
    colors: theme::Colors,
) -> gpui_kit::base::Button {
    status_button(id, label, color, colors).text_color(color)
}

fn status_alert(id: &'static str, color: Hsla, colors: theme::Colors) -> Stateful<Div> {
    status_item(id, colors).text_color(color)
}

impl Workbench {
    pub(super) fn workspace_name(&self) -> String {
        self.root
            .as_ref()
            .map(|root| {
                root.file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| "ZJ".into())
    }

    pub(super) fn render_title_bar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::colors(cx);
        let command_center = gpui_kit::base::Button::new("command-center")
            .w(theme::COMMAND_CENTER_WIDTH)
            .min_w_0()
            .h(theme::COMMAND_CENTER_HEIGHT)
            .px_2()
            .gap_2()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(colors.command_border)
            .focus_visible(|item| item.border_color(colors.accent))
            .bg(colors.command_bg)
            .text_size(theme::TEXT_CAPTION)
            .text_color(colors.muted)
            .cursor_default()
            .hover(|this| this.bg(colors.hover).text_color(colors.foreground))
            .accessibility_label("转到文件（⌘P）")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| this.open_quick_open(window, cx)))
            .child(
                Icon::new(IconName::Search)
                    .size(theme::SMALL_ICON_SIZE)
                    .text_color(colors.muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.foreground)
                    .child(self.workspace_name()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(theme::TEXT_SECTION)
                    .child("⌘P"),
            );
        let actions = h_flex()
            .flex_1()
            .justify_end()
            .pr_2()
            .gap_1()
            .child(
                Button::new("new-window")
                    .xsmall()
                    .ghost()
                    .icon(Icon::empty().path("icons/new-window.svg"))
                    .tooltip("新建窗口（⌘⇧N）")
                    .accessibility_label("新建窗口")
                    .on_click(cx.listener(|this, _, _, cx| this.new_window(cx))),
            )
            .child(
                Button::new("toggle-sidebar")
                    .xsmall()
                    .ghost()
                    .icon(Icon::empty().path(if self.sidebar_visible {
                        "icons/sidebar-on.svg"
                    } else {
                        "icons/sidebar-off.svg"
                    }))
                    .tooltip("切换侧栏（⌘B）")
                    .accessibility_label(if self.sidebar_visible {
                        "隐藏侧栏"
                    } else {
                        "显示侧栏"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx))),
            )
            .child(
                Button::new("toggle-terminal")
                    .xsmall()
                    .ghost()
                    .icon(Icon::empty().path(if self.terminals.is_visible() {
                        "icons/terminal-panel-on.svg"
                    } else {
                        "icons/terminal-panel-off.svg"
                    }))
                    .tooltip("切换终端面板（⌃`）")
                    .accessibility_label(if self.terminals.is_visible() {
                        "隐藏终端面板"
                    } else {
                        "显示终端面板"
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.toggle_terminal_panel(window, cx)),
                    ),
            );
        // Center against the whole window, including the traffic-light area.
        TitleBar::new()
            .when(cfg!(target_os = "macos"), |bar| bar.pl_0())
            .h(theme::TITLE_HEIGHT)
            .bg(colors.title)
            .border_b_0()
            .child(
                h_flex()
                    .size_full()
                    .items_center()
                    // Kit adds a left inset to its inner bar in fullscreen.
                    .when(cfg!(target_os = "macos") && window.is_fullscreen(), |bar| {
                        bar.pr_3()
                    })
                    .child(div().flex_1().pl_2())
                    .child(command_center)
                    .child(actions),
            )
            .into_any_element()
    }

    /// Branch of the repository that contains the active file, or of the workspace root.
    pub(super) fn active_branch(&self) -> Option<String> {
        let group = &self.groups[self.active_group()?];
        match &group.status {
            Some(Ok(status)) => status.branch.clone(),
            _ => None,
        }
    }

    /// The repository that contains the active file, or the workspace root.
    pub(super) fn active_group(&self) -> Option<usize> {
        let path = match self.active {
            Pane::Document(id) => self
                .documents
                .iter()
                .find(|doc| doc.id == id)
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
        .or_else(|| self.root.clone())?;
        (0..self.groups.len())
            .filter(|g| path.starts_with(&self.groups[*g].repo.worktree))
            .max_by_key(|g| self.groups[*g].repo.worktree.as_os_str().len())
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let document = match self.active {
            Pane::Document(id) => self.documents.iter().find(|doc| doc.id == id),
            _ => None,
        };
        let language = match self.active {
            Pane::Diff => self
                .diff
                .tab
                .as_ref()
                .map(|diff| super::language_for(&diff.path).1),
            _ => document.map(|doc| doc.language),
        };
        let icon = |name: IconName, color: Hsla| {
            Icon::new(name)
                .size(theme::SMALL_ICON_SIZE)
                .text_color(color)
        };
        // As in VS Code: the branch opens 签出到…; with an upstream, 同步更改 shows ↓M ↑N.
        let active = self.active_group();
        let git_failures = self
            .groups
            .iter()
            .filter(|group| matches!(&group.status, Some(Err(_))))
            .count();
        let git_failure_reason = self.groups.iter().find_map(|group| match &group.status {
            Some(Err(error)) => Some(error.clone()),
            _ => None,
        });
        // Derived from the status already loaded for Source Control; the status bar does not
        // start a query of its own.
        let conflicts: usize = self
            .groups
            .iter()
            .filter_map(|group| group.status.as_ref()?.as_ref().ok())
            .map(|status| {
                status
                    .changes
                    .iter()
                    .filter(|change| change.kind == ChangeKind::Conflict)
                    .count()
            })
            .sum();
        let sync = active.and_then(|g| {
            let status = self.groups[g].status.as_ref()?.as_ref().ok()?;
            let upstream = status.upstream.clone()?;
            Some((g, upstream, status.behind, status.ahead))
        });
        let left = h_flex()
            .h_full()
            .min_w_0()
            .when_some(active.zip(self.active_branch()), |bar, (g, branch)| {
                bar.child(
                    status_action(
                        "status-branch",
                        format!("当前分支 {branch}，签出分支"),
                        colors,
                    )
                    .max_w(theme::STATUS_BRANCH_MAX_WIDTH)
                    .child(icon(IconName::GitBranch, colors.muted))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(branch.clone()),
                    )
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(format!("{branch}，签出分支…"))
                            .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.groups.get(g).is_some_and(|g| g.write_pending) {
                            this.open_branch_picker(g, window, cx);
                        }
                    })),
                )
            })
            .when_some(sync, |bar, (g, upstream, behind, ahead)| {
                let pending = self.groups[g].write_pending;
                let counts = (behind > 0 || ahead > 0).then(|| format!("{behind}↓ {ahead}↑"));
                let tooltip = match &counts {
                    Some(counts) => format!("同步更改 {counts}（{upstream}）"),
                    None => format!("同步更改（{upstream}）"),
                };
                bar.child(
                    status_action("status-sync", tooltip.clone(), colors)
                        .disabled(pending)
                        .flex_shrink_0()
                        .child(icon(IconName::RefreshCw, colors.muted))
                        .when_some(counts, |item, counts| item.child(counts))
                        .when(pending, |item| item.opacity(theme::DIMMED_OPACITY))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                                .build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let sync = workspace_editor_git::WriteOperation::Sync;
                            if let Some(request) = this.scm_request(g, sync) {
                                this.request_git_write(request, window, cx);
                            }
                        })),
                )
            })
            .when(conflicts > 0, |bar| {
                bar.child(
                    status_alert("status-conflicts", colors.conflict, colors)
                        .flex_shrink_0()
                        .child(icon(IconName::GitMerge, colors.conflict))
                        .child(format!("{conflicts} 个冲突"))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(
                                "工作区中有合并冲突，在源代码管理中解决",
                            )
                            .build(window, cx)
                        }),
                )
            })
            .when(git_failures > 0, |bar| {
                let label = if git_failures == 1 {
                    "Git 查询失败".to_owned()
                } else {
                    format!("{git_failures} 个仓库 Git 查询失败")
                };
                let reason = git_failure_reason
                    .clone()
                    .unwrap_or_else(|| "Git 状态查询失败".to_owned());
                bar.child(
                    status_alert("status-git-failure", colors.deleted, colors)
                        .flex_shrink_0()
                        .child(icon(IconName::TriangleAlert, colors.deleted))
                        .child(label)
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(reason.clone())
                                .build(window, cx)
                        }),
                )
            })
            .when(!self.issues.is_empty(), |bar| {
                let count = self.issues.len();
                // A real Button, so Enter and Space open the list like a click does.
                bar.child(
                    status_alert_action(
                        "status-issues",
                        format!("查看 {count} 项仓库错误的原文"),
                        colors.deleted,
                        colors,
                    )
                    .flex_shrink_0()
                    .child(icon(IconName::TriangleAlert, colors.deleted))
                    .child(format!("{count} 项仓库错误"))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("打开全部仓库错误的原文")
                            .build(window, cx)
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_repository_errors(window, cx)),
                    ),
                )
            })
            .when(!self.deferred_notices.is_empty(), |bar| {
                let count = self.deferred_notices.len();
                // The status bar keeps one short entry; the reason is one click away.
                let label = if count == 1 {
                    "保存失败".to_owned()
                } else {
                    format!("{count} 项保存失败")
                };
                let reason = self.deferred_notices[0].title.clone();
                // A real Button: a background failure must not take the keyboard, but it
                // stays one click or Return away.
                bar.child(
                    status_alert_action(
                        "status-save-failure",
                        label.clone(),
                        colors.deleted,
                        colors,
                    )
                    .flex_shrink_0()
                    .child(icon(IconName::TriangleAlert, colors.deleted))
                    .child(label)
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(reason.clone()).build(window, cx)
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_deferred_notices(window, cx)),
                    ),
                )
            })
            .when_some(self.watch.error.clone(), |bar, error| {
                bar.child(
                    status_alert("status-watch-error", colors.deleted, colors)
                        .child(icon(IconName::TriangleAlert, colors.deleted))
                        .child("文件监听异常")
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(error.clone())
                                .build(window, cx)
                        }),
                )
            })
            .when(
                self.groups.iter().any(|g| g.remote_error.is_some()),
                |bar| {
                    let count = self
                        .groups
                        .iter()
                        .filter(|g| g.remote_error.is_some())
                        .count();
                    // Derived from the groups, so it follows the next successful check; the
                    // reasons stay in the dialog instead of a tooltip.
                    bar.child(
                        status_alert_action(
                            "status-remote-failure",
                            format!("查看 {count} 个仓库远端检查失败的原因"),
                            colors.deleted,
                            colors,
                        )
                        .flex_shrink_0()
                        .child(icon(IconName::TriangleAlert, colors.deleted))
                        .child(format!("{count} 个仓库远端检查失败"))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("打开失败原因")
                                .build(window, cx)
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.show_remote_errors(window, cx)),
                        ),
                    )
                },
            )
            .when(!self.message.is_empty(), |bar| {
                let message = self.message.clone();
                bar.child(
                    div()
                        .id("status-message")
                        .test_support()
                        .px_2()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(message.clone())
                                .build(window, cx)
                        })
                        .child(self.message.clone()),
                )
            });
        let right = h_flex()
            .h_full()
            .flex_shrink_0()
            .when_some(self.cursor, |bar, (line, column)| {
                bar.child(status_item("status-cursor", colors).child(format!(
                    "行 {}，列 {}",
                    line + 1,
                    column + 1
                )))
            })
            .when_some(document, |bar, doc| {
                bar.child(self.render_indent_status(doc.id, doc.indent, cx))
            })
            .when_some(document, |bar, doc| {
                bar.child(
                    status_item("status-encoding", colors).child(
                        doc.encoding
                            .map(|encoding| format!("{encoding} · 只读"))
                            .unwrap_or_else(|| {
                                if doc.bom {
                                    "UTF-8 BOM".into()
                                } else {
                                    "UTF-8".into()
                                }
                            }),
                    ),
                )
                .child(
                    status_action("status-eol", "切换行尾序列（LF / CRLF）", colors)
                        .flex_shrink_0()
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("切换行尾序列（LF / CRLF）")
                                .build(window, cx)
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_line_ending(window, cx)),
                        )
                        .child(if doc.crlf { "CRLF" } else { "LF" }),
                )
            })
            .when_some(language, |bar, language| {
                bar.child(status_item("status-language", colors).child(language))
            })
            .when_some(
                (self.active == Pane::Large)
                    .then(|| self.large_status())
                    .flatten(),
                |bar, status| bar.child(status_item("status-large", colors).child(status)),
            );
        h_flex()
            .h(theme::STATUS_HEIGHT)
            .flex_shrink_0()
            .justify_between()
            .overflow_hidden()
            .bg(colors.title)
            .border_t_1()
            .border_color(colors.border)
            .text_size(theme::TEXT_CAPTION)
            .text_color(colors.muted)
            .child(left)
            .child(right)
            .into_any_element()
    }

    /// 空格: 4 / 制表符长度: 4 (VS Code's wording), opening a menu for this buffer only.
    fn render_indent_status(
        &self,
        id: workspace_editor_core::DocumentId,
        indent: Indent,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = theme::colors(cx);
        let label = if indent.hard_tabs {
            format!("制表符长度: {}", indent.width)
        } else {
            format!("空格: {}", indent.width)
        };
        let weak = cx.weak_entity();
        Button::new("status-indent")
            .custom(
                ButtonCustomVariant::new(cx)
                    .foreground(colors.muted)
                    .hover(colors.hover)
                    .active(colors.hover),
            )
            .h_full()
            .px_2()
            .rounded_none()
            .flex_shrink_0()
            .accessibility_label(label.clone())
            .child(div().text_size(theme::TEXT_CAPTION).child(label))
            .tooltip("选择缩进")
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                let item = |label: String, checked: bool, next: Indent| {
                    let weak = weak.clone();
                    PopupMenuItem::new(label)
                        .checked(checked)
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| this.set_indent(id, next, cx));
                        })
                };
                let mut menu = super::menu_style::compact_menu(menu)
                    .item(item(
                        "使用空格缩进".into(),
                        !indent.hard_tabs,
                        Indent::spaces(indent.width),
                    ))
                    .item(item(
                        "使用制表符缩进".into(),
                        indent.hard_tabs,
                        Indent::tabs(indent.width),
                    ))
                    .separator();
                for width in [2, 4, 8] {
                    menu = menu.item(item(
                        format!("宽度 {width}"),
                        indent.width == width,
                        Indent { width, ..indent },
                    ));
                }
                menu
            })
    }
}
