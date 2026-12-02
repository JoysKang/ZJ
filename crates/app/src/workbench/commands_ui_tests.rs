//! ⇧⌘P 命令面板在无头窗口里的行为：预填 `>`、模糊匹配、执行、快捷键显示和最近使用。

use super::test_support::{open, settle};
use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, base::Root, test::TestWindowExt};

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn input(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input(text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn edit_menu_actions_follow_the_focused_input(cx: &mut TestAppContext) {
    let (handle, this) =
        super::test_support::open_window(cx, None, crate::settings::Settings::default());
    cx.update(crate::install_menus);
    let actions = cx.update(|cx| {
        let menus = cx.get_menus().unwrap();
        let edit = menus
            .iter()
            .find(|menu| menu.name == "编辑")
            .expect("missing native edit menu");
        edit.items
            .iter()
            .filter_map(|item| match item {
                OwnedMenuItem::Action { name, action, .. } => {
                    Some((name.clone(), action.boxed_clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(
        actions
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "撤销",
            "重做",
            "剪切",
            "复制",
            "粘贴",
            "全选",
            "在文件中查找",
            "更改行尾序列"
        ]
    );
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.find_in_files(window, cx));
        window.render_frame(cx);
        window.input("query", cx);
    })
    .unwrap();
    for (name, expected) in [
        ("全选", "query"),
        ("复制", "query"),
        ("剪切", ""),
        ("粘贴", "query"),
        ("撤销", ""),
        ("重做", "query"),
    ] {
        let action = &actions.iter().find(|(label, _)| label == name).unwrap().1;
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.dispatch_action(action.boxed_clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        if name == "复制" {
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "query");
        }
        this.read_with(cx, |p, cx| {
            assert_eq!(
                p.search.query.read(cx).value().as_str(),
                expected,
                "menu action: {name}"
            );
            assert!(p.documents.is_empty());
        });
    }
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.new_untitled(window, cx));
        window.render_frame(cx);
        window.input("source", cx);
        cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
    })
    .unwrap();
    for name in ["全选", "粘贴"] {
        let action = &actions.iter().find(|(label, _)| label == name).unwrap().1;
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.dispatch_action(action.boxed_clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    this.read_with(cx, |p, cx| {
        assert_eq!(p.documents[0].editor.read(cx).value().as_str(), "pasted");
        assert_eq!(p.search.query.read(cx).value().as_str(), "query");
    });
}

/// The command center, title-bar, tab-bar, status-bar and terminal-panel buttons whose
/// actions can be dispatched globally also have a menu-bar entry. Shortcuts are not repeated
/// here: the native menu reads them from the keymap.
#[gpui_kit::test]
async fn menu_bar_entries_cover_toolbar_and_header_actions(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::settings::Settings::default());
        crate::install_menus(cx);
    });
    let menus = cx.update(|cx| cx.get_menus().unwrap());
    for (menu_name, label) in [
        ("ZJ", "设置…"),
        ("ZJ", "打开设置文件 (JSON)"),
        ("编辑", "在文件中查找"),
        ("编辑", "更改行尾序列"),
        ("查看", "切换侧栏"),
        ("查看", "聚焦源代码管理"),
        ("查看", "切换 Markdown 预览"),
        ("查看", "切换终端"),
        ("查看", "新建终端"),
        ("查看", "拆分终端"),
        ("查看", "关闭终端"),
        ("转到", "转到文件…"),
    ] {
        let Some(menu) = menus.iter().find(|menu| menu.name == menu_name) else {
            panic!("缺少菜单 {menu_name}");
        };
        let found = menu.items.iter().any(|item| {
            let OwnedMenuItem::Action { name, .. } = item else {
                return false;
            };
            name.as_str() == label
        });
        assert!(found, "{menu_name} 菜单缺少「{label}」");
    }
}

/// The rows the panel lists: (label, keycap labels).
fn rows(cx: &mut TestAppContext, this: &Entity<Workbench>) -> Vec<(String, Vec<String>)> {
    this.read_with(cx, |p, _| {
        let Some(quick) = p.quick_open.as_ref() else {
            return Vec::new();
        };
        let Some((items, filtered)) = &quick.items else {
            return Vec::new();
        };
        filtered
            .iter()
            .map(|i| (items[*i].label.clone(), items[*i].keys.clone()))
            .collect()
    })
}

#[gpui_kit::test]
async fn quick_open_orders_open_files_by_activation_without_reordering_tabs(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-picker-mru-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let paths: Vec<_> = ["a.rs", "b.rs", "c.rs"]
        .iter()
        .map(|name| root.join(name))
        .collect();
    for path in &paths {
        std::fs::write(path, "// file\n").unwrap();
    }
    let (handle, this) = open(cx, root.clone());
    for path in &paths {
        cx.update_window(handle.into(), |_, window, cx| {
            this.update(cx, |p, cx| p.open_now(path.clone(), window, cx));
        })
        .unwrap();
        settle(cx, Some(handle), |cx| {
            this.read_with(cx, |p, _| {
                p.active_document()
                    .is_some_and(|(active, _)| &active == path)
            })
        });
    }
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.select_pane(Pane::Document(p.documents[0].id), window, cx);
            p.open_quick_open_with("", window, cx);
            assert_eq!(
                p.quick_open.as_ref().unwrap().results,
                [paths[0].clone(), paths[2].clone(), paths[1].clone()]
            );
            assert_eq!(
                p.documents
                    .iter()
                    .map(|d| d.path.clone())
                    .collect::<Vec<_>>(),
                paths
            );
            p.close_quick_open(window, cx);
            for pane in [Pane::Diff, Pane::Graph, Pane::Large] {
                p.select_pane(pane, window, cx);
                match pane {
                    Pane::Diff => p.dismiss_preview(window, cx),
                    Pane::Graph => p.close_graph(window, cx),
                    Pane::Large => p.close_large(window, cx),
                    _ => unreachable!(),
                }
                p.open_quick_open_with("", window, cx);
                assert_eq!(p.quick_open.as_ref().unwrap().results[0], paths[2]);
                p.close_quick_open(window, cx);
                p.select_pane(Pane::Document(p.documents[0].id), window, cx);
            }
        });
    })
    .unwrap();
    let renamed = root.join("renamed.rs");
    let task = cx
        .update_window(handle.into(), |_, window, cx| {
            this.update(cx, |p, cx| {
                p.write_as(p.documents[0].id, renamed.clone(), window, cx)
            })
        })
        .unwrap();
    assert!(task.await);
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_quick_open_with("", window, cx);
            assert_eq!(
                p.quick_open.as_ref().unwrap().results,
                [renamed, paths[2].clone(), paths[1].clone()]
            );
            p.close_quick_open(window, cx);
            let second = p.documents[1].id;
            p.remove_document(second, window, cx);
            p.new_untitled(window, cx);
            p.open_quick_open_with("", window, cx);
            assert_eq!(p.quick_open.as_ref().unwrap().results.len(), 3);
            // Closed files remain in the bounded recent-file list; untitled buffers do not.
            assert!(p.quick_open.as_ref().unwrap().results.contains(&paths[1]));
        });
    })
    .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
async fn file_search_never_confirms_results_from_the_previous_query(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-picker-query-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let first = root.join("alpha.rs");
    let second = root.join("beta.rs");
    std::fs::write(&first, "// alpha\n").unwrap();
    std::fs::write(&second, "// beta\n").unwrap();
    let (handle, this) = open(cx, root.clone());
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.index.is_some())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_quick_open_with("alpha", window, cx));
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.quick_open
                .as_ref()
                .is_some_and(|q| q.results == [first.clone()])
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_quick_open_with("beta", window, cx));
        this.read_with(cx, |p, _| {
            assert!(
                p.quick_open.as_ref().unwrap().results.is_empty(),
                "previous query results remain selectable"
            );
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("quick-open-note").label(),
            Some("正在匹配文件…")
        );
        window.press("enter", cx);
        this.read_with(cx, |p, cx| {
            let quick = p
                .quick_open
                .as_ref()
                .expect("pending search closed on Enter");
            assert!(quick.input.focus_handle(cx).is_focused(window));
            assert!(p.documents.is_empty());
        });
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.quick_open
                .as_ref()
                .is_some_and(|q| q.results == [second.clone()])
        })
    });
    press(cx, handle, "enter");
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.documents.len() == 1 && p.documents[0].path == second
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_quick_open_with("", window, cx));
        this.read_with(cx, |p, _| {
            assert_eq!(
                p.quick_open.as_ref().unwrap().results.as_slice(),
                std::slice::from_ref(&second)
            )
        });
        this.update(cx, |p, cx| {
            p.open_quick_open_with("no-such-file", window, cx)
        });
    })
    .unwrap();
    // A no-match query stays open, so the user can correct it without reopening ⌘P.
    settle(cx, Some(handle), |cx| {
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find("quick-open-note")
                .is_some_and(|note| note.label() == Some("没有匹配的文件"))
        })
        .unwrap()
    });
    press(cx, handle, "enter");
    this.read_with(cx, |p, _| assert!(p.quick_open.is_some()));
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_quick_open_with("beta", window, cx);
            p.open_quick_open_with(">", window, cx);
        });
    })
    .unwrap();
    assert_eq!(rows(cx, &this).len(), commands::COMMANDS.len());
    press(cx, handle, "escape");
    let _ = std::fs::remove_dir_all(root);
}

#[gpui_kit::test]
async fn cancelling_pickers_restores_the_original_input(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-picker-focus-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let (handle, this) = open(cx, root.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.find_in_files(window, cx);
            p.search
                .query
                .update(cx, |input, cx| input.set_value("draft", window, cx));
        });
        window.render_frame(cx);
        for nested in [false, true] {
            this.update(cx, |p, cx| {
                p.search
                    .query
                    .update(cx, |input, cx| input.focus(window, cx));
                p.open_quick_open_with(">", window, cx);
                if nested {
                    p.open_picker(Vec::new(), "选择项目".into(), "无项目", window, cx);
                    p.open_picker(Vec::new(), "下一步".into(), "无项目", window, cx);
                    p.open_quick_open_with("", window, cx);
                }
            });
            window.render_frame(cx);
            window.press("escape", cx);
            this.read_with(cx, |p, cx| {
                assert!(p.quick_open.is_none());
                assert!(p.search.query.focus_handle(cx).is_focused(window));
                assert_eq!(p.search.query.read(cx).value().as_str(), "draft");
            });
        }
        window.input("more", cx);
        this.read_with(cx, |p, cx| {
            assert!(p.search.query.read(cx).value().contains("more"))
        });
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[gpui_kit::test]
async fn shift_cmd_p_runs_commands_and_remembers_recent(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-commands-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let path = root.join("main.rs");
    std::fs::write(&path, "fn main() {}\n").unwrap();
    let (window, this) = open(cx, root.clone());
    // The test app has no key bindings of its own; register main.rs's.
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new(
                "cmd-shift-p",
                commands::ShowAllCommands,
                Some("WorkspaceEditor"),
            ),
            KeyBinding::new("cmd-p", QuickOpenFile, Some("WorkspaceEditor")),
            KeyBinding::new("alt-z", ToggleSoftWrap, Some("WorkspaceEditor")),
        ])
    });
    let folder = Some(root.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_file(path, folder, window, cx));
    })
    .unwrap();
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 1)
    });
    let editor = this.read_with(cx, |p, _| p.documents[0].editor.clone());
    assert!(!this.read_with(cx, |p, _| p.documents[0].soft_wrap));

    // ⇧⌘P pre-fills `>`; the whole table is listed in order, shortcuts queried live.
    press(cx, window, "cmd-shift-p");
    let all = rows(cx, &this);
    assert_eq!(all.len(), commands::COMMANDS.len());
    assert_eq!(all[0].0, "文件: 新建文件");
    let wrap = all.iter().find(|(name, _)| name == "视图: 切换自动换行");
    let expected = ["⌥".to_string(), "Z".to_string()];
    assert_eq!(
        wrap.map(|(_, keys)| keys.as_slice()),
        Some(expected.as_slice())
    );
    assert_eq!(
        this.read_with(cx, |p, cx| p.quick_open.as_ref().map(|q| q
            .input
            .read(cx)
            .value()
            .to_string())),
        Some(">".into())
    );

    // Fuzzy match, Enter runs it: the active document wraps, focus returns to the editor.
    input(cx, window, "自动换行");
    let matching = rows(cx, &this);
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0].0, "视图: 切换自动换行");
    press(cx, window, "enter");
    settle(cx, Some(window), |cx| {
        this.read_with(cx, |p, _| {
            p.quick_open.is_none() && p.documents[0].soft_wrap
        })
    });
    cx.update_window(window.into(), |_, window, cx| {
        assert!(editor.read(cx).focus_handle(cx).is_focused(window));
    })
    .unwrap();

    // The just-run command leads the empty query (in memory only).
    press(cx, window, "cmd-shift-p");
    assert_eq!(rows(cx, &this)[0].0, "视图: 切换自动换行");
    press(cx, window, "escape");

    // Typing `>` into ⌘P enters command mode; deleting it returns to files.
    press(cx, window, "cmd-p");
    assert!(
        rows(cx, &this).is_empty()
            || this.read_with(cx, |p, _| p
                .quick_open
                .as_ref()
                .is_some_and(|q| q.items.is_none()))
    );
    input(cx, window, ">");
    assert_eq!(rows(cx, &this).len(), commands::COMMANDS.len());
    press(cx, window, "backspace");
    assert!(this.read_with(cx, |p, _| {
        p.quick_open.as_ref().is_some_and(|q| q.items.is_none())
    }));
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
async fn command_results_and_footer_stay_visible_in_a_low_window(cx: &mut TestAppContext) {
    use super::test_support::{install_globals, new_window};
    let (handle, this) = cx.update(|cx| {
        let owners = install_globals(cx, crate::settings::Settings::default());
        let (handle, this) = new_window(
            cx,
            None,
            owners,
            Bounds::new(point(px(0.), px(0.)), size(px(760.), px(480.))),
        );
        (handle.downcast::<Root>().unwrap(), this)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_quick_open_with(">", window, cx));
        window.render_frame(cx);
        let count = commands::COMMANDS.len();
        assert!(count > theme::QUICK_OPEN_ROWS);
        assert_eq!(
            this.read(cx)
                .quick_open
                .as_ref()
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .1
                .len(),
            count
        );
        assert!(
            window.try_find(("pick-row", 0usize)).is_some(),
            "first command missing: viewport={:?}, panel={:?}, footer={:?}",
            window.viewport_size(),
            window.find("quick-open").bounds(),
            window.find("quick-open-footer").bounds()
        );
        for _ in 1..count {
            window.press("down", cx);
            window.render_frame(cx);
        }
        let selected = window.find(("pick-row", count - 1)).bounds();
        let panel = window.find("quick-open").bounds();
        let footer = window.find("quick-open-footer").bounds();
        assert!(panel.bottom() <= window.viewport_size().height);
        assert!(selected.top() >= panel.top() + theme::QUICK_OPEN_INPUT_HEIGHT);
        assert!(selected.bottom() <= footer.top());
        assert!(footer.bottom() <= window.viewport_size().height);
        assert_eq!(selected.size.height, theme::QUICK_OPEN_ROW_HEIGHT);
    })
    .unwrap();
    for width in [480., 320., 760.] {
        cx.simulate_window_resize(handle.into(), size(px(width), px(480.)));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.viewport_size().width, px(width));
            let panel = window.find("quick-open").bounds();
            let footer = window.find("quick-open-footer").bounds();
            let selected = window
                .find(("pick-row", commands::COMMANDS.len() - 1))
                .bounds();
            assert!(
                panel.left() >= theme::ROW_INSET * 2.,
                "picker escapes left edge: {panel:?}"
            );
            assert!(
                panel.right() <= px(width) - theme::ROW_INSET * 2.,
                "picker escapes right edge: {panel:?}"
            );
            assert!(panel.size.width <= theme::QUICK_OPEN_WIDTH);
            if width > 600. {
                assert_eq!(panel.size.width, theme::QUICK_OPEN_WIDTH);
            }
            assert!(selected.left() >= panel.left() && selected.right() <= panel.right());
            assert!(selected.bottom() <= footer.top());
            assert!(footer.bottom() <= window.viewport_size().height);
            let help = window.find("quick-open-help").bounds();
            let count = window.find("quick-open-count").bounds();
            assert!(help.size.height <= theme::ROW_HEIGHT);
            assert!(count.size.height <= theme::ROW_HEIGHT);
            assert!(help.right() <= count.left());
            assert!(count.size.width > theme::FIND_BUTTON);
            assert!(count.right() <= footer.right());
        })
        .unwrap();
    }
    press(cx, handle, "escape");
    this.read_with(cx, |p, _| assert!(p.quick_open.is_none()));
}

#[gpui_kit::test]
async fn the_command_center_is_centered_in_the_window_and_still_opens_search(
    cx: &mut TestAppContext,
) {
    use super::test_support::{install_globals, new_window};
    use gpui_kit::component::{Theme, ThemeMode};
    for width in [760., 1400., 1728.] {
        let (handle, this) = cx.update(|cx| {
            let documents = install_globals(cx, crate::settings::Settings::default());
            let bounds = Bounds::new(point(px(120.), px(80.)), size(px(width), px(900.)));
            let (window, this) = new_window(cx, None, documents, bounds);
            (window.downcast::<Root>().unwrap(), this)
        });
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for fullscreen in [false, true] {
                cx.update_window(handle.into(), |_, window, cx| {
                    Theme::change(mode, Some(window), cx);
                    if window.is_fullscreen() != fullscreen {
                        window.toggle_fullscreen();
                    }
                    assert_eq!(window.is_fullscreen(), fullscreen);
                    for visible in [true, false] {
                        this.update(cx, |p, cx| {
                            p.sidebar_visible = visible;
                            cx.notify();
                        });
                        window.render_frame(cx);
                        let center = window.find("command-center").bounds();
                        let midpoint = window.viewport_size().width / 2.;
                        assert!((center.center().x - midpoint).abs() <= px(0.5),
                            "search is not centered: width={width}, fullscreen={fullscreen}, visible={visible}, bounds={center:?}, midpoint={midpoint:?}");
                        for id in ["new-window", "toggle-sidebar", "toggle-terminal"] {
                            let control = window.find(id).bounds();
                            assert!(control.left() >= center.right(), "{id} overlaps search");
                            assert!(control.right() <= window.viewport_size().width);
                        }
                    }
                }).unwrap();
            }
        }
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("command-center", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            this.read_with(cx, |p, _| p.quick_open.is_some()),
            "search button stopped opening quick open"
        );
    }
}
