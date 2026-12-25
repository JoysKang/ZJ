//! The sidebar: VS Code-style view switcher on top, then Explorer / Search / Source Control.

use super::SINGLE_LINE;
use super::explorer_ops::{DraggedFiles, EditKind, FileTransfer, file_clipboard};
use super::{Decoration, DecorationKind, Sidebar, Workbench};
use crate::{file_icons, theme};
use gpui_kit::{
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::Input,
        menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

pub(super) fn chevron(expanded: bool, color: Hsla) -> Icon {
    Icon::new(if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    })
    .size(theme::ICON_SIZE)
    .text_color(color)
}

/// Each hitbox consumes its own drop, including rejected moves.
fn internal_drop_target<E: InteractiveElement>(
    row: E,
    destination: PathBuf,
    enabled: bool,
    colors: theme::Colors,
    cx: &mut Context<Workbench>,
) -> E {
    let target = cx.entity_id();
    // GPUI schedules drag cleanup only when the drop is handled, including no-op releases.
    row.can_drop(|value, _, _| value.is::<DraggedFiles>() || value.is::<ExternalPaths>())
        .drag_over::<DraggedFiles>({
            let destination = destination.clone();
            move |style, dragged, _, _| {
                if enabled && dragged.origin == target && dragged.can_drop(&destination) {
                    style.bg(colors.selected)
                } else {
                    style
                }
            }
        })
        .on_drop(
            cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                if enabled && dragged.origin == target && dragged.can_drop(&destination) {
                    this.transfer_files(
                        dragged.paths.borrow().clone(),
                        destination.clone(),
                        FileTransfer::Move,
                        window,
                        cx,
                    );
                }
            }),
        )
}

impl theme::Colors {
    pub(super) fn decoration(&self, kind: DecorationKind) -> Hsla {
        match kind {
            DecorationKind::Untracked => self.untracked,
            DecorationKind::Added => self.added,
            DecorationKind::Modified => self.modified,
            DecorationKind::Deleted => self.deleted,
            DecorationKind::Conflict => self.conflict,
        }
    }
}

impl Workbench {
    pub(super) fn change_count(&self) -> usize {
        self.groups
            .iter()
            .filter_map(|group| match &group.status {
                Some(Ok(status)) => Some(status.changes.len()),
                _ => None,
            })
            .sum()
    }

    fn activity_item(
        &self,
        view: Sidebar,
        icon: IconName,
        label: &'static str,
        badge: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = theme::colors(cx);
        let active = self.sidebar == view;
        let caption = match view {
            Sidebar::Explorer => "文件",
            Sidebar::Search => "搜索",
            Sidebar::SourceControl => "变更",
        };
        gpui_kit::base::Button::new(label)
            .relative()
            .h(theme::ACTIVITY_ITEM)
            .min_w_0()
            .flex_1()
            .px_1()
            .gap_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS)
            .cursor_default()
            .role(Role::Tab)
            .accessibility_label(caption)
            .aria_selected(active)
            .border_1()
            .border_color(colors.panel)
            .focus_visible(|item| item.border_color(colors.accent))
            .when(active, |item| item.bg(colors.input_bg))
            .hover(|item| {
                item.bg(if active {
                    colors.input_bg
                } else {
                    colors.hover
                })
            })
            .active(|item| item.bg(colors.control_active))
            .child(
                Icon::new(icon)
                    .size(theme::SMALL_ICON_SIZE)
                    .text_color(if active { colors.accent } else { colors.muted }),
            )
            .child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(theme::TEXT_SECTION)
                    .text_color(if active {
                        colors.foreground
                    } else {
                        colors.muted
                    })
                    .when(active, |caption| caption.font_weight(FontWeight::MEDIUM))
                    .child(caption),
            )
            .when(badge > 0, |item| {
                let text = if badge > 99 {
                    "99+".to_string()
                } else {
                    badge.to_string()
                };
                item.child(
                    div()
                        .id("activity-source-badge")
                        .aria_label(text.clone())
                        .test_support()
                        .flex_shrink_0()
                        .h(theme::BADGE_SIZE)
                        .min_w(theme::BADGE_SIZE)
                        .px_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(colors.keycap)
                        .text_color(colors.muted)
                        .text_size(theme::TEXT_BADGE)
                        .child(text),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.sidebar = view;
                if view == Sidebar::SourceControl {
                    this.enter_review(window, cx);
                    this.request_remote_check(false, window, cx);
                }
                if view == Sidebar::Search {
                    this.open_search(window, cx);
                }
                this.remember_layout(true, cx);
                cx.notify();
            }))
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let changes = self.change_count();
        let content = match self.sidebar {
            Sidebar::Explorer => self.render_explorer(cx).into_any_element(),
            Sidebar::Search => self.render_search(cx).into_any_element(),
            Sidebar::SourceControl => self.render_scm(cx).into_any_element(),
        };
        v_flex()
            .id("workbench-sidebar")
            .track_focus(&self.sidebar_focus)
            .size_full()
            .min_h_0()
            .bg(colors.panel)
            .overflow_hidden()
            .child(
                h_flex()
                    .h(theme::ACTIVITY_HEIGHT)
                    .flex_shrink_0()
                    .px_1()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .p_1()
                            .gap_1()
                            .child(self.activity_item(
                                Sidebar::Explorer,
                                IconName::Files,
                                "资源管理器",
                                0,
                                cx,
                            ))
                            .child(self.activity_item(
                                Sidebar::SourceControl,
                                IconName::GitBranch,
                                "源代码管理",
                                changes,
                                cx,
                            ))
                            .child(self.activity_item(
                                Sidebar::Search,
                                IconName::Search,
                                "搜索",
                                0,
                                cx,
                            )),
                    ),
            )
            .when(self.sidebar == Sidebar::SourceControl, |sidebar| {
                let combined = cx.global::<crate::settings::Settings>().combined_review;
                let weak = cx.weak_entity();
                let mode = Button::new("review-mode")
                    .xsmall()
                    .ghost()
                    .label(if combined {
                        "集中审阅"
                    } else {
                        "单文件审阅"
                    })
                    .child(Icon::new(IconName::ChevronDown).size(theme::SMALL_ICON_SIZE))
                    .tooltip(if combined {
                        "单击定位到变更，双击打开完整差异"
                    } else {
                        "单击文件直接打开完整差异"
                    })
                    .dropdown_menu(move |menu, _, _| {
                        let mut menu = super::menu_style::compact_menu(menu);
                        for (value, label) in [(true, "集中审阅"), (false, "单文件审阅")] {
                            let view = weak.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label)
                                    .checked(value == combined)
                                    .on_click(move |_, window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.set_review_mode(value, window, cx)
                                        });
                                    }),
                            );
                        }
                        menu
                    });
                sidebar.child(
                    h_flex()
                        .id("sidebar-title")
                        .test_support()
                        .group("sidebar-title")
                        .h(theme::SECTION_HEIGHT)
                        .flex_shrink_0()
                        .px_2()
                        .gap_1()
                        .when(!self.scm_filter_open, |row| {
                            row.child(h_flex().flex_1().min_w_0().child(mode))
                        })
                        .when(self.scm_filter_open, |row| {
                            row.child(self.scm_filter_field(cx))
                        })
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_1()
                                .child(if self.scm_filter_open {
                                    Button::new("scm-filter-close")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::X)
                                        .tooltip("清空并关闭筛选（Esc）")
                                        .accessibility_label("清空并关闭仓库筛选")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.scm_clear_filter(window, cx)
                                        }))
                                } else {
                                    Button::new("scm-filter-open")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Search)
                                        .tooltip("筛选仓库")
                                        .accessibility_label("筛选仓库")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.scm_filter_open = true;
                                            this.scm_filter.focus_handle(cx).focus(window, cx);
                                            cx.notify();
                                        }))
                                })
                                .child(
                                    Button::new("refresh-git")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::RefreshCw)
                                        .tooltip("刷新")
                                        .accessibility_label("刷新仓库状态")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.request_remote_check(true, window, cx)
                                        })),
                                )
                                .child(self.scm_more(cx)),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().child(content))
            .test_support()
            .into_any_element()
    }

    fn render_explorer(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let Some(root) = self.explorer.rows.first() else {
            return v_flex()
                .size_full()
                .px(theme::TREE_BASE)
                .py_2()
                .gap_2()
                .text_size(theme::TEXT_BODY)
                .text_color(colors.muted)
                .child("尚未打开文件夹。")
                .child(
                    Button::new("explorer-open-folder")
                        .small()
                        .primary()
                        .w_full()
                        .label("打开文件夹")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.choose_path(true, window, cx)),
                        ),
                )
                .into_any_element();
        };
        let name = root
            .entry
            .path
            .file_name()
            .unwrap_or(root.entry.path.as_os_str())
            .to_string_lossy()
            .replace(SINGLE_LINE, "⏎");
        let expanded = !self.explorer.collapsed;
        let header = h_flex()
            .id("explorer-section")
            .group("explorer-section")
            .h(theme::SECTION_HEIGHT)
            .flex_shrink_0()
            .pl(theme::ROW_INSET)
            .pr_2()
            .gap_1()
            .cursor_pointer()
            .text_size(theme::TEXT_SECTION)
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.muted)
            .child(chevron(expanded, colors.muted))
            .child(div().flex_1().min_w_0().overflow_hidden().child(name))
            .child(
                h_flex()
                    .gap_1()
                    .invisible()
                    .group_hover("explorer-section", |actions| actions.visible())
                    .child(
                        Button::new("explorer-new-file")
                            .xsmall()
                            .ghost()
                            .icon(IconName::FilePlus)
                            .tooltip("新建文件…")
                            .accessibility_label("新建文件")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                window.dispatch_action(Box::new(super::NewFile), cx);
                                this.explorer.focus.focus(window, cx);
                            })),
                    )
                    .child(
                        Button::new("explorer-new-folder")
                            .xsmall()
                            .ghost()
                            .icon(IconName::FolderPlus)
                            .tooltip("新建文件夹…")
                            .accessibility_label("新建文件夹")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                window.dispatch_action(Box::new(super::NewFolder), cx);
                                this.explorer.focus.focus(window, cx);
                            })),
                    )
                    .child(
                        Button::new("refresh-tree")
                            .xsmall()
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .tooltip("刷新资源管理器")
                            .accessibility_label("刷新资源管理器")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.refresh_tree(window, cx)
                            })),
                    )
                    .child(
                        Button::new("collapse-tree")
                            .xsmall()
                            .ghost()
                            .icon(IconName::ChevronsDownUp)
                            .tooltip("全部折叠")
                            .accessibility_label("全部折叠文件夹")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.collapse_tree(window, cx)
                            })),
                    )
                    .child(self.explorer_more()),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                if this.explorer.edit.is_none()
                    && let Some(root) = this.root.clone()
                {
                    this.select_tree_path(root, window, cx);
                }
                this.explorer.collapsed = !this.explorer.collapsed;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    if let Some(root) = this.root.clone() {
                        this.select_tree_path(root, window, cx);
                    }
                    cx.notify();
                }),
            );
        let weak = cx.weak_entity();
        let root_path = root.entry.path.clone();
        let root_menu = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            let can_paste = file_clipboard(cx).is_some();
            match weak.upgrade() {
                Some(this) => {
                    this.read(cx)
                        .explorer_menu(&root_path, can_paste, menu, this.clone())
                }
                None => menu,
            }
        };
        let header = internal_drop_target(
            header,
            root.entry.path.clone(),
            self.explorer.edit.is_none(),
            colors,
            cx,
        )
        .context_menu(root_menu.clone());
        let explorer = v_flex()
            .size_full()
            .min_h_0()
            .track_focus(&self.explorer.focus)
            .can_drop({
                let available = self.root.is_some();
                move |_, _, _| available
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(root) = this.root.clone() {
                    this.transfer_files(
                        paths.paths().to_vec(),
                        root,
                        FileTransfer::Copy,
                        window,
                        cx,
                    );
                }
            }));
        self.explorer_actions(explorer, cx)
            .id("explorer-files")
            .child(header)
            .when(!self.explorer.message.is_empty(), |list| {
                list.child(
                    div()
                        .px(theme::TREE_BASE)
                        .text_size(theme::TEXT_CAPTION)
                        .text_color(colors.muted)
                        .child(self.explorer.message.clone()),
                )
            })
            .when(expanded, |list| {
                list.child(
                    uniform_list(
                        "file-tree",
                        self.explorer.rows.len().saturating_sub(1),
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|index| this.tree_row(index + 1, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.explorer.scroll)
                    .h(theme::ROW_HEIGHT * self.explorer.rows.len().saturating_sub(1) as f32)
                    .min_h_0()
                    .w_full(),
                )
            })
            .child(
                internal_drop_target(
                    div().id("explorer-blank"),
                    root.entry.path.clone(),
                    self.explorer.edit.is_none(),
                    colors,
                    cx,
                )
                .flex_1()
                .min_h_0()
                .w_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        if this.explorer.edit.is_none() {
                            if let Some(root) = this.root.clone() {
                                this.select_tree_path(root, window, cx);
                            }
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, window, cx| {
                        if let Some(root) = this.root.clone() {
                            this.select_tree_path(root, window, cx);
                        }
                        cx.notify();
                    }),
                )
                .test_support()
                .context_menu(root_menu),
            )
            .into_any_element()
    }

    /// The Explorer header's "···" menu.
    fn explorer_more(&self) -> AnyElement {
        let show_hidden = self.explorer.show_hidden;
        let focus = self.focus_handle.clone();
        Button::new("explorer-more")
            .xsmall()
            .ghost()
            .icon(IconName::Ellipsis)
            .tooltip("更多操作")
            .accessibility_label("资源管理器更多操作")
            .dropdown_menu(move |menu, _, _| {
                super::menu_style::compact_menu(menu)
                    .action_context(focus.clone())
                    .item(
                        PopupMenuItem::new("显示隐藏文件")
                            .checked(show_hidden)
                            .action(Box::new(super::ToggleHiddenFiles)),
                    )
            })
            .into_any_element()
    }

    /// The inline name field for a new file or folder, indented like its future row.
    fn pending_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let row = &self.explorer.rows[index];
        let level = row.depth.saturating_sub(1);
        let Some(edit) = &self.explorer.edit else {
            return div().h(theme::ROW_HEIGHT).into_any_element();
        };
        let folder = matches!(edit.kind, EditKind::NewFolder(_));
        div()
            .w_full()
            .px(theme::ROW_INSET)
            .child(
                h_flex()
                    .id(("tree-row", index))
                    .w_full()
                    .h(theme::ROW_HEIGHT)
                    .pl(theme::TREE_BASE - theme::ROW_INSET + theme::TREE_STEP * level as f32)
                    .pr_2()
                    .rounded(theme::RADIUS)
                    .bg(colors.hover)
                    .child(div().w(theme::TWISTY_WIDTH).flex_shrink_0())
                    .child(div().pl_1().pr(theme::ROW_INSET * 3.).child(if folder {
                        file_icons::icon(file_icons::folder(false)).into_any_element()
                    } else {
                        file_icons::icon(file_icons::for_file("")).into_any_element()
                    }))
                    .child(div().flex_1().min_w_0().child(self.edit_field(cx))),
            )
            .into_any_element()
    }

    fn edit_field(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(edit) = &self.explorer.edit else {
            return div().into_any_element();
        };
        div()
            .key_context("ExplorerEdit")
            // The field reports Enter as `PressEnter` and lets the action bubble; stop it here
            // so the Explorer's own Enter (rename) does not start a new edit.
            .on_action(|_: &gpui_kit::component::input::Enter, _, _| {})
            .on_action(cx.listener(
                |this, _: &gpui_kit::component::input::Escape, window, cx| {
                    this.cancel_tree_edit(cx);
                    this.explorer.focus.focus(window, cx);
                },
            ))
            .child(
                Input::new(&edit.input).text_size(theme::TEXT_BODY)
                    .xsmall()
                    .text_size(theme::TEXT_BODY)
                    .h(theme::ROW_HEIGHT - theme::ROW_INSET * 2.),
            )
            .into_any_element()
    }

    fn tree_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let row = &self.explorer.rows[index];
        if row.pending {
            return self.pending_row(index, cx);
        }
        let entry = &row.entry;
        let path = entry.path.clone();
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .replace(SINGLE_LINE, "⏎");
        let directory = entry.directory;
        let expanded = self.explorer.expanded.contains(&path);
        let selected = match &self.explorer.selection {
            Some(_) => self.explorer.selected.contains(&path),
            None => self
                .documents
                .iter()
                .any(|doc| self.active == super::Pane::Document(doc.id) && doc.path == path),
        };
        let editing = self
            .explorer
            .edit
            .as_ref()
            .is_some_and(|edit| edit.kind == EditKind::Rename(path.clone()));
        let level = row.depth.saturating_sub(1);
        let decoration: Option<Decoration> = self.explorer.decorations.get(&path).copied();
        // The status letter / dot on the right carries the Git state; the name keeps the body
        // color so a tree full of changes stays calm. Only states that need attention (a
        // deleted file, a conflict) also tint the name.
        let name_color = match decoration.map(|decoration| decoration.kind) {
            _ if selected => colors.selected_fg,
            Some(kind @ (DecorationKind::Deleted | DecorationKind::Conflict)) => {
                colors.decoration(kind)
            }
            _ => colors.foreground,
        };
        let guides = (0..level).map(|ancestor| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(
                    theme::TREE_BASE
                        + theme::TREE_STEP * ancestor as f32
                        + theme::TWISTY_WIDTH / 2.,
                )
                .w(theme::GUIDE_WIDTH)
                .bg(colors.indent_guide)
        });
        let row = h_flex()
            .id(("tree-row", index))
            .map(|row| {
                #[cfg(test)]
                let row = {
                    use gpui_kit::test::TestSupportExt;
                    row.test_support()
                };
                row
            })
            .relative()
            .w_full()
            .h(theme::ROW_HEIGHT)
            .pl(theme::TREE_BASE - theme::ROW_INSET + theme::TREE_STEP * level as f32)
            .pr_2()
            .rounded(theme::RADIUS)
            .overflow_hidden()
            .text_size(theme::TEXT_BODY)
            .role(Role::TreeItem)
            .aria_selected(selected)
            .aria_label(format!(
                "{} {}",
                if directory { "目录" } else { "文件" },
                path.display()
            ))
            .when(selected, |row| row.bg(colors.selected))
            .when(!selected, |row| row.hover(|row| row.bg(colors.hover)))
            .children(guides)
            .child(
                div()
                    .w(theme::TWISTY_WIDTH)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .when(directory, |twisty| {
                        twisty.child(chevron(
                            expanded,
                            if selected {
                                colors.selected_fg
                            } else {
                                colors.muted
                            },
                        ))
                    }),
            )
            .child(div().flex_shrink_0().pl_1().pr_2().child(if directory {
                file_icons::icon(file_icons::folder(expanded)).into_any_element()
            } else {
                file_icons::icon(file_icons::for_file(&name)).into_any_element()
            }))
            .child(if editing {
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.edit_field(cx))
                    .into_any_element()
            } else {
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(name_color)
                            .child(name),
                    )
                    .when(entry.symlink, |row| {
                        row.child(
                            Icon::new(IconName::ExternalLink)
                                .size(theme::SMALL_ICON_SIZE)
                                .text_color(if selected {
                                    colors.selected_fg
                                } else {
                                    colors.muted
                                }),
                        )
                    })
                    .into_any_element()
            })
            .when_some(decoration, |row, decoration| {
                let color = colors.decoration(decoration.kind);
                row.child(
                    div()
                        .w(theme::DECORATION_WIDTH)
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .text_size(theme::TEXT_CAPTION)
                        .text_color(if selected { colors.selected_fg } else { color })
                        .map(|slot| {
                            if directory {
                                slot.child(
                                    div()
                                        .size(theme::DECORATION_DOT)
                                        .rounded_full()
                                        .bg(color.opacity(theme::DECORATION_DOT_ALPHA)),
                                )
                            } else {
                                slot.child(decoration.letter.to_string())
                            }
                        }),
                )
            })
            .on_mouse_down(MouseButton::Right, {
                let path = path.clone();
                cx.listener(move |this, _, window, cx| {
                    if !this.explorer.selected.contains(&path) {
                        this.select_tree_path(path.clone(), window, cx);
                    } else {
                        this.explorer.selection = Some(path.clone());
                        this.focus_tree_selection(window, cx);
                    }
                })
            })
            .on_click({
                let path = path.clone();
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if this.explorer.edit.is_some() {
                        return;
                    }
                    let modifiers = event.modifiers();
                    this.select_tree_click(path.clone(), modifiers, window, cx);
                    if modifiers.platform || modifiers.shift {
                        return;
                    }
                    if directory {
                        this.toggle_directory(index, window, cx);
                    } else {
                        // One click previews and keeps the tree focused (arrow keys, ⌘C, F2);
                        // a double click moves into the editor, as in VS Code.
                        this.explorer.focus_on_open = event.click_count() < 2;
                        this.open_preview_file(
                            path.clone(),
                            this.root.clone(),
                            event.click_count() >= 2,
                            window,
                            cx,
                        );
                    }
                })
            });
        let row = row.when(
            self.explorer.edit.is_none() && self.root.as_ref() != Some(&path),
            |row| {
                let weak = cx.weak_entity();
                let path = path.clone();
                row.on_drag(
                    DraggedFiles {
                        origin: cx.entity_id(),
                        paths: Default::default(),
                    },
                    move |dragged, _, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if !this.explorer.selected.contains(&path) {
                                this.select_tree_path(path.clone(), window, cx);
                            } else {
                                this.explorer.selection = Some(path.clone());
                                this.focus_tree_selection(window, cx);
                            }
                            *dragged.paths.borrow_mut() = this.selected_file_paths();
                        });
                        cx.new(|_| dragged.clone())
                    },
                )
            },
        );
        let weak = cx.weak_entity();
        let destination = if directory {
            path.clone()
        } else {
            path.parent().unwrap_or(&path).to_path_buf()
        };
        let row = internal_drop_target(
            row,
            destination.clone(),
            self.explorer.edit.is_none(),
            colors,
            cx,
        )
        .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(colors.selected))
        .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
            this.transfer_files(
                paths.paths().to_vec(),
                destination.clone(),
                FileTransfer::Copy,
                window,
                cx,
            );
        }));
        let row = row.context_menu(move |menu, _, cx| {
            let can_paste = file_clipboard(cx).is_some();
            match weak.upgrade() {
                Some(this) => this
                    .read(cx)
                    .explorer_menu(&path, can_paste, menu, this.clone()),
                None => menu,
            }
        });
        div()
            .w_full()
            .px(theme::ROW_INSET)
            .child(row)
            .into_any_element()
    }
}

/// The Explorer: the visible tree, expanded folders, selection and inline rename, and its folder listings.
pub(super) struct Explorer {
    pub(super) rows: Vec<super::TreeRow>,
    pub(super) collapsed: bool,
    pub(super) decorations: HashMap<PathBuf, Decoration>,
    pub(super) scroll: UniformListScrollHandle,
    /// The Explorer and quick open show dot entries hidden by default (settings, ⌘⇧.).
    pub(super) show_hidden: bool,
    pub(super) hidden_files: crate::hidden_files::HiddenFiles,
    /// The Explorer row file operations act on (clicked or right-clicked).
    pub(super) selection: Option<PathBuf>,
    pub(super) selected: BTreeSet<PathBuf>,
    pub(super) anchor: Option<PathBuf>,
    pub(super) focus: FocusHandle,
    pub(super) edit: Option<super::explorer_ops::TreeEdit>,
    /// A single click in the Explorer opens the file but keeps the focus in the tree.
    pub(super) focus_on_open: bool,
    /// An explicit path survives asynchronous ancestor directory loading.
    pub(super) reveal_pending: Option<PathBuf>,
    pub(super) expanded: HashSet<PathBuf>,
    pub(super) restore_expanded: HashSet<PathBuf>,
    pub(super) tasks: HashMap<PathBuf, Task<()>>,
    pub(super) generation: u64,
    pub(super) message: String,
}
