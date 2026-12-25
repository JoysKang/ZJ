use super::super::test_support::{open, settle};
use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, base::Root, test::TestWindowExt};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl Fixture {
    /// A plain directory that is not a repository.
    fn dir(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "zj-comparison-ui-{name}-{}-{}",
            std::process::id(),
            crate::time::now_ms()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(std::fs::canonicalize(path).unwrap())
    }
    fn new(name: &str) -> Self {
        let dir = Self::dir(name);
        // Ownership moves to the repository fixture; `dir` must not delete it.
        let path = dir.0.clone();
        std::mem::forget(dir);
        Self::init(path)
    }
    /// Initializes a repository in the existing directory `path`.
    fn init(path: PathBuf) -> Self {
        let f = Self(path);
        f.git(&["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Fixture"),
            ("user.email", "fixture@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", ".git/hooks"),
        ] {
            f.git(&["config", key, value]);
        }
        f
    }
    fn git(&self, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }
    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
    }
}

#[gpui_kit::test]
async fn graph_worktree_comparison_follows_disk_and_keeps_the_selected_commit(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let f = Fixture::new("worktree");
    let before = "context\n".repeat(15) + "original\n";
    std::fs::write(f.0.join("before.txt"), &before).unwrap();
    f.commit("original");
    f.git(&["mv", "before.txt", "after.txt"]);
    f.commit("renamed");
    let path = f.0.join("after.txt");
    std::fs::write(&path, "staged\n").unwrap();
    f.git(&["add", "after.txt"]);
    std::fs::write(&path, before.replace("original", "disk")).unwrap();
    std::fs::write(f.0.join("untracked"), "ignored").unwrap();
    let (handle, this) = open(cx, f.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_file(path.clone(), Some(f.0.clone()), window, cx)
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| !p.documents.is_empty())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.documents[0]
                .editor
                .update(cx, |editor, cx| editor.set_value("unsaved\n", window, cx));
            p.open_git_graph(0, window, cx);
        });
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        cx.update_window(handle.into(), |_, window, _| {
            window.try_find(("graph-row", 1usize)).is_some()
        })
        .unwrap()
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("graph-row", 1usize), cx);
        window.render_frame(cx);
        window.click("graph-compare-worktree", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.diff
                .review
                .comparison
                .files()
                .is_some_and(|files| files.len() == 1)
        })
    });
    let base = this.read_with(cx, |p, _| {
        let Panel::Worktree { base, files, .. } = &p.diff.review.comparison.panel else {
            panic!()
        };
        assert_eq!(
            files[0].original_path.as_deref(),
            Some(Path::new("before.txt"))
        );
        assert_eq!(files[0].path, Path::new("after.txt"));
        base.clone()
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("worktree-scope")
                .label()
                .unwrap()
                .contains(WORKTREE_SCOPE)
        );
        window.click(("revision-file", 0usize), cx);
    })
    .unwrap();
    let shows = |cx: &mut TestAppContext, text: &str| {
        this.read_with(cx, |p, _| {
            p.diff
                .doc
                .as_ref()
                .is_some_and(|doc| doc.old.text.contains("original") && doc.new.text.contains(text))
        })
    };
    settle(cx, None, |cx| shows(cx, "disk"));
    this.read_with(cx, |p, cx| {
        assert!(p.diff.tab.as_ref().unwrap().request().is_none());
        assert!(!p.diff_partial_ok());
        assert_eq!(
            p.documents[0].editor.read(cx).text().to_string(),
            "unsaved\n"
        );
    });
    std::fs::write(&path, before.replace("original", "updated")).unwrap();
    let refresh = |cx: &mut TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            this.update(cx, |p, cx| p.refresh(window, cx));
        })
        .unwrap();
    };
    refresh(cx);
    settle(cx, None, |cx| shows(cx, "updated"));
    f.git(&["mv", "after.txt", "before.txt"]);
    std::fs::write(f.0.join("before.txt"), &before).unwrap();
    f.git(&["add", "before.txt"]);
    f.git(&["commit", "-qm", "back to original"]);
    refresh(cx);
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            let Panel::Worktree {
                base: current,
                files,
                ..
            } = &p.diff.review.comparison.panel
            else {
                return false;
            };
            *current == base && files.is_empty() && p.diff.doc.is_none() && !p.diff.loading
        })
    });
    this.read_with(cx, |p, _| {
        assert!(p.diff.review.comparison.status.is_empty())
    });
}

#[gpui_kit::test]
async fn worktree_comparison_rejects_late_results_and_reports_git_errors(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let f = Fixture::new("worktree-race");
    for path in ["a.txt", "b.txt"] {
        std::fs::write(f.0.join(path), "base\n").unwrap();
    }
    f.commit("base");
    let base = f.git(&["rev-parse", "HEAD"]);
    std::fs::write(f.0.join("a.txt"), "first\n").unwrap();
    std::fs::remove_file(f.0.join("b.txt")).unwrap();
    let (handle, this) = open(cx, f.0.clone());
    let compare = |base: String, cx: &mut TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            this.update(cx, |p, cx| {
                let repo = p.groups[0].repo.id.clone();
                p.compare_with_worktree(&repo, base, window, cx);
            });
        })
        .unwrap();
    };
    compare("0".repeat(40), cx);
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.diff.review.comparison.status.starts_with("比较失败")
        })
    });
    compare(base, cx);
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.diff
                .review
                .comparison
                .files()
                .is_some_and(|files| files.len() == 2)
        })
    });
    cx.simulate_window_resize(handle.into(), size(px(850.), px(650.)));
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.viewport_size().width, px(850.));
        assert!(window.find("worktree-refresh").bounds().right() <= window.viewport_size().width);
        window.click(("revision-file", 0usize), cx);
        window.render_frame(cx);
        window.click(("revision-file", 1usize), cx);
        this.update(cx, |p, cx| {
            let id = p.groups[0].repo.id.clone();
            p.refresh_worktree_comparison(&id, window, cx);
        });
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| {
            p.diff
                .tab
                .as_ref()
                .is_some_and(|tab| tab.path.ends_with("b.txt"))
                && !p.diff.loading
        })
    });
    this.read_with(cx, |p, _| {
        let doc = p.diff.doc.as_ref().unwrap();
        assert!(doc.old.text.contains("base"));
        assert!(doc.new.text.is_empty());
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("revision-file", 0usize), cx);
        window.render_frame(cx);
        window.click("comparison-panel-close", cx);
    })
    .unwrap();
    cx.run_until_parked();
    this.read_with(cx, |p, _| {
        assert!(!p.diff.review.comparison.open);
        assert!(p.diff.tab.as_ref().unwrap().path.ends_with("b.txt"));
    });
}

#[gpui_kit::test]
async fn comparison_mode_change_discards_the_inflight_result(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let f = Fixture::new("mode-race");
    std::fs::write(f.0.join("a.txt"), "old\n").unwrap();
    f.commit("old");
    std::fs::write(f.0.join("a.txt"), "new\n").unwrap();
    f.commit("new");
    let (handle, this) = open(cx, f.0.clone());
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| !p.groups.is_empty())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_revision_comparison(0, window, cx);
            p.diff
                .review
                .comparison
                .base
                .update(cx, |input, cx| input.set_value("HEAD~1", window, cx));
        });
        window.render_frame(cx);
        window.click("comparison-run", cx);
        window.render_frame(cx);
        window.click("comparison-mode", cx);
    })
    .unwrap();
    cx.run_until_parked();
    this.read_with(cx, |p, _| {
        assert_eq!(p.diff.review.comparison.mode, ComparisonMode::MergeBase);
        assert!(!p.diff.review.comparison.loading);
        assert!(
            p.diff.review.comparison.comparison.is_none(),
            "old direct comparison was installed after switching mode"
        );
    });
}

#[gpui_kit::test]
async fn comparison_files_clipboard_revisions_and_renamed_readonly_history(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let f = Fixture::new("history");
    let old = "context\n".repeat(12) + "old value\n";
    let new = old.replace("old value", "new value");
    std::fs::write(f.0.join("before.txt"), &old).unwrap();
    f.commit("original file");
    f.git(&["mv", "before.txt", "after.txt"]);
    std::fs::write(f.0.join("after.txt"), &new).unwrap();
    f.commit("rename and change");
    std::fs::write(f.0.join("left.txt"), &old).unwrap();
    let (handle, this) = open(cx, f.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.select_for_comparison(f.0.join("left.txt"), cx);
            p.compare_with_selected(f.0.join("after.txt"), window, cx);
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.doc.is_some() && !p.diff.loading)
    });
    this.read_with(cx, |p, _| {
        assert!(p.diff.doc.as_ref().unwrap().old.text.contains("old value"));
        assert!(p.diff.doc.as_ref().unwrap().new.text.contains("new value"));
        assert!(!p.diff_partial_ok());
    });
    cx.update_window(handle.into(), |_, window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("clipboard baseline\n".into()));
        this.update(cx, |p, cx| {
            p.compare_with_clipboard(f.0.join("after.txt"), window, cx)
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.diff
                .doc
                .as_ref()
                .is_some_and(|doc| doc.old.text.contains("clipboard baseline"))
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_revision_comparison(0, window, cx);
            let input = p.diff.review.comparison.base.clone();
            input.update(cx, |input, cx| input.set_value("HEAD~1", window, cx));
        });
        window.render_frame(cx);
        window.click("comparison-run", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.review.comparison.comparison.is_some())
    });
    this.read_with(cx, |p, _| {
        assert_eq!(
            p.diff
                .review
                .comparison
                .comparison
                .as_ref()
                .unwrap()
                .files
                .len(),
            1
        )
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("revision-file", 0usize), cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.diff
                .tab
                .as_ref()
                .is_some_and(|tab| tab.checkpoint.is_some())
                && !p.diff.loading
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_file_history(f.0.join("after.txt"), window, cx)
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.review.comparison.history.len() == 2)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("history-entry", 1usize), cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.review.comparison.snapshot.is_some())
    });
    this.read_with(cx, |p, cx| {
        assert_eq!(
            p.diff.review.comparison.history[1].path,
            PathBuf::from("before.txt")
        );
        assert_eq!(
            p.diff
                .review
                .comparison
                .snapshot
                .as_ref()
                .unwrap()
                .read(cx)
                .text()
                .to_string(),
            old
        );
        assert!(p.diff.doc.is_none());
        assert!(p.diff.source.is_none());
        assert!(matches!(
            p.diff.tab.as_ref().unwrap().checkpoint,
            Some(crate::session::review_progress::ComparisonSource::History {
                current_path: None,
                ..
            })
        ));
    });
    // A pinned full historical file must survive opening and returning from another Diff.
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.pin_current_diff(window, cx);
            p.compare_with_selected(f.0.join("after.txt"), window, cx);
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| !p.diff.loading && !p.archived_diffs.is_empty())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            let id = p.archived_diffs[0].id;
            p.activate_saved_diff(id, window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    this.read_with(cx, |p, cx| {
        assert_eq!(
            p.diff
                .review
                .comparison
                .snapshot
                .as_ref()
                .expect("pinned historical content lost")
                .read(cx)
                .text()
                .to_string(),
            old
        );
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.select_pane(Pane::Welcome, window, cx);
            p.select_pane(Pane::Diff, window, cx);
            let snapshot = p.diff.review.comparison.snapshot.as_ref().unwrap();
            assert!(
                snapshot.read(cx).focus_handle(cx).is_focused(window),
                "historical content must regain editor focus"
            );
        });
    })
    .unwrap();
    // Reopen the history controls to exercise their independent compare action.
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_file_history(f.0.join("after.txt"), window, cx)
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.review.comparison.history.len() == 2)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("history-entry", 1usize), cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.review.comparison.snapshot.is_some())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("history-compare-current", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.diff.review.comparison.snapshot.is_none()
                && p.diff
                    .tab
                    .as_ref()
                    .is_some_and(|tab| tab.label == "历史比较")
                && !p.diff.loading
        })
    });
    this.read_with(cx, |p, _| {
        let doc = p.diff.doc.as_ref().unwrap();
        assert_eq!(doc.old.text, old);
        assert_eq!(doc.new.text, new);
        assert!(
            p.diff.tab.as_ref().unwrap().checkpoint.is_some(),
            "stable history comparison was excluded from persistence"
        );
    });
    assert_eq!(std::fs::read_to_string(f.0.join("after.txt")).unwrap(), new);
    // A later tab choice wins even if the comparison read is already queued.
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.compare_with_selected(f.0.join("after.txt"), window, cx);
            p.select_pane(Pane::Welcome, window, cx);
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| !p.diff.review.comparison.loading)
    });
    this.read_with(cx, |p, _| assert_eq!(p.active, Pane::Welcome));
}

#[gpui_kit::test]
async fn patch_file_preflight_preview_export_and_confirmed_apply(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let f = Fixture::new("patch");
    std::fs::write(f.0.join("existing.txt"), "base\n").unwrap();
    f.commit("base");
    let patch = "diff --git a/added.txt b/added.txt\nnew file mode 100644\n--- /dev/null\n+++ b/added.txt\n@@ -0,0 +1 @@\n+created by patch\n";
    let patch_path = f.0.with_extension("patch");
    std::fs::write(&patch_path, patch).unwrap();
    let (handle, this) = open(cx, f.0.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_patch_file(window, cx));
    })
    .unwrap();
    cx.simulate_path_prompt_response(|_| Some(vec![patch_path.clone()]));
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.diff.review.comparison.imported.is_some() && !p.diff.loading
        })
    });
    assert!(!f.0.join("added.txt").exists());
    let export = f.0.with_extension("export.patch");
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("diff-more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // "导出补丁" is the first item of the ⋯ menu.
        window.within("popup-menu").click(0usize, cx);
    })
    .unwrap();
    cx.simulate_new_path_selection(|_| Some(export.clone()));
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.message.starts_with("补丁已导出"))
    });
    assert_eq!(std::fs::read_to_string(&export).unwrap(), patch);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("patch-apply", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        cx.has_pending_prompt(),
        "external patch application must ask for confirmation"
    );
    cx.simulate_prompt_answer("应用补丁");
    settle(cx, None, |_| f.0.join("added.txt").exists());
    assert_eq!(
        std::fs::read_to_string(f.0.join("added.txt")).unwrap(),
        "created by patch\n"
    );
    std::fs::remove_file(patch_path).unwrap();
    std::fs::remove_file(export).unwrap();
}

/// Runs 比较引用 from the command palette (⇧⌘P) with the first matching row.
fn run_compare_revisions_from_palette(cx: &mut TestAppContext, handle: WindowHandle<Root>) {
    cx.update(|cx| {
        cx.bind_keys([gpui_kit::KeyBinding::new(
            "cmd-shift-p",
            commands::ShowAllCommands,
            Some("WorkspaceEditor"),
        )])
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-shift-p", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("比较引用", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("pick-row", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn the_command_palette_opens_the_revision_comparison(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let f = Fixture::new("palette");
    std::fs::write(f.0.join("a.txt"), "old\n").unwrap();
    f.commit("old");
    let (handle, this) = open(cx, f.0.clone());
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| !p.groups.is_empty())
    });
    let path = f.0.join("a.txt");
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_file(path, Some(f.0.clone()), window, cx));
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.documents.len() == 1)
    });
    run_compare_revisions_from_palette(cx, handle);
    this.read_with(cx, |p, _| {
        assert!(
            p.diff.review.comparison.open,
            "the palette command must open the comparison panel; message={:?}",
            p.message
        );
    });
}

#[gpui_kit::test]
async fn the_palette_comparison_falls_back_to_the_only_repository(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let parent = Fixture::dir("palette-parent");
    let repo_dir = parent.0.join("repo");
    std::fs::create_dir(&repo_dir).unwrap();
    let repo = Fixture::init(repo_dir.clone());
    std::fs::write(repo.0.join("a.txt"), "old\n").unwrap();
    repo.commit("old");
    let (handle, this) = open(cx, parent.0.clone());
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.groups.len() == 1)
    });
    this.read_with(cx, |p, _| {
        assert!(p.documents.is_empty());
        assert_eq!(
            p.active_group(),
            None,
            "the root is outside every repository"
        );
    });
    run_compare_revisions_from_palette(cx, handle);
    this.read_with(cx, |p, _| {
        assert!(
            p.diff.review.comparison.open,
            "the only repository must be used; message={:?}",
            p.message
        );
        assert_eq!(
            p.diff.review.comparison.repo.as_ref().unwrap().worktree,
            repo_dir
        );
    });
}

/// Index of the picker row labelled `label` among the rows currently shown.
fn picker_row(p: &Workbench, label: &str) -> Option<usize> {
    let (items, filtered) = p.quick_open.as_ref()?.items.as_ref()?;
    filtered.iter().position(|i| items[*i].label == label)
}

fn pick_revision(
    cx: &mut TestAppContext,
    handle: WindowHandle<Root>,
    this: &Entity<Workbench>,
    button: &'static str,
    label: &str,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(button, cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| picker_row(p, label).is_some())
    });
    let row = this.read_with(cx, |p, _| picker_row(p, label).unwrap());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("pick-row", row), cx);
    })
    .unwrap();
}

#[gpui_kit::test]
async fn comparison_inputs_pick_branches(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let f = Fixture::new("pick-branches");
    std::fs::write(f.0.join("a.txt"), "old\n").unwrap();
    f.commit("old");
    f.git(&["checkout", "-q", "-b", "feature"]);
    std::fs::write(f.0.join("b.txt"), "only on feature\n").unwrap();
    f.commit("feature work");
    f.git(&["checkout", "-q", "main"]);
    let (handle, this) = open(cx, f.0.clone());
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| !p.groups.is_empty())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_revision_comparison(0, window, cx));
    })
    .unwrap();
    // The picker drops down from its button instead of opening centered over the window.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("comparison-base-pick", cx);
    })
    .unwrap();
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| picker_row(p, "feature").is_some())
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let button = window.find("comparison-base-pick").bounds();
        let field = window.find("comparison-base-pick-field").bounds();
        let panel = window.find("quick-open").bounds();
        let viewport = window.viewport_size();
        assert!(
            panel.top() >= button.bottom() - px(1.),
            "panel {panel:?} must start below the button {button:?}"
        );
        assert!(
            (panel.right() - button.right()).abs() <= px(1.),
            "panel {panel:?} must be right-aligned with the button {button:?}"
        );
        // The list is the field's width, not a window-wide overlay.
        let expected = field.size.width.min(theme::QUICK_OPEN_WIDTH);
        assert!(
            (panel.size.width - expected).abs() <= px(1.),
            "panel {panel:?} must match the field width {field:?}"
        );
        assert!(
            (panel.left() - field.left()).abs() <= px(1.),
            "panel {panel:?} must line up with the field {field:?}"
        );
        assert!(
            panel.right() <= viewport.width,
            "panel {panel:?} overflows the window {viewport:?}"
        );
        assert!(
            panel.left() >= theme::QUICK_OPEN_EDGE,
            "panel {panel:?} leaves less than the edge gap"
        );
        this.update(cx, |p, cx| p.close_quick_open(window, cx));
    })
    .unwrap();
    this.read_with(cx, |p, _| assert!(p.quick_open.is_none()));
    pick_revision(cx, handle, &this, "comparison-base-pick", "feature");
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.diff.review.comparison.comparison.is_some())
    });
    this.read_with(cx, |p, cx| {
        let state = &p.diff.review.comparison;
        assert!(
            p.quick_open.is_none(),
            "choosing a branch closes the picker"
        );
        assert_eq!(state.base.read(cx).value().as_ref(), "feature");
        assert!(!state.loading);
        let files: Vec<_> = state
            .comparison
            .as_ref()
            .unwrap()
            .files
            .iter()
            .map(|file| file.path.clone())
            .collect();
        assert_eq!(files, [PathBuf::from("b.txt")]);
    });
    pick_revision(cx, handle, &this, "comparison-target-pick", "main");
    settle(cx, Some(handle), |cx| {
        this.read_with(cx, |p, _| p.diff.review.comparison.comparison.is_some())
    });
    this.read_with(cx, |p, cx| {
        let state = &p.diff.review.comparison;
        assert_eq!(state.base.read(cx).value().as_ref(), "feature");
        assert_eq!(state.target.read(cx).value().as_ref(), "main");
        assert!(!state.loading);
    });
}
