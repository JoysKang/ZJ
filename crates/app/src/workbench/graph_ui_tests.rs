//! Git Graph in a headless window, on a temporary repository with a merged branch.

use super::super::test_support::{open, settle};
use super::super::*;
use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, base::Root, test::TestWindowExt};

fn git(dir: &std::path::Path, args: &[&str]) {
    git_env(dir, args, None);
}

/// `date` pins author and committer time, so --date-order is deterministic.
fn git_env(dir: &std::path::Path, args: &[&str], date: Option<&str>) {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1");
    if let Some(date) = date {
        command.env("GIT_AUTHOR_DATE", date);
        command.env("GIT_COMMITTER_DATE", date);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// main: one → two, with feature (one → feat) merged back: a two-lane graph.
fn fixture(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("zj-graph-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Fixture"),
        ("user.email", "fixture@example.invalid"),
        ("commit.gpgsign", "false"),
        ("tag.gpgSign", "false"),
        ("core.hooksPath", ".git/hooks"),
    ] {
        git(&repo, &["config", key, value]);
    }
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git_env(
        &repo,
        &["commit", "-q", "-m", "one"],
        Some("2024-01-01T00:00:00Z"),
    );
    git_env(
        &repo,
        &["commit", "-q", "--allow-empty", "-m", "two"],
        Some("2024-01-02T00:00:00Z"),
    );
    git(&repo, &["switch", "-q", "-c", "feature", "HEAD~1"]);
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    git(&repo, &["add", "."]);
    git_env(
        &repo,
        &["commit", "-q", "-m", "feat"],
        Some("2024-01-03T00:00:00Z"),
    );
    git(&repo, &["switch", "-q", "main"]);
    git_env(
        &repo,
        &["merge", "-q", "--no-ff", "-m", "merge", "feature"],
        Some("2024-01-04T00:00:00Z"),
    );
    std::fs::canonicalize(repo).unwrap()
}

#[gpui_kit::test]
async fn graph_search_runs_repository_filters_and_rejects_invalid_dates(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("search");
    let (handle, this) = open(cx, repo.clone());
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 4)
        })
    });
    // The filter field is folded by default; the header's 筛选 button reveals it.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("graph-filters", cx);
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            let input = p.graph.as_ref().unwrap().search_input.clone().unwrap();
            input.update(cx, |input, cx| {
                input.set_value(
                    "author:Fixture since:2024-01-01 until:2024-01-01 path:a.txt one",
                    window,
                    cx,
                )
            });
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        window.render_frame(cx);
        window.click("graph-search", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 1)
        })
    });
    this.read_with(cx, |p, _| {
        assert_eq!(p.graph.as_ref().unwrap().commits[0].subject, "one")
    });
    cx.update_window(handle.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.graph
                .as_ref()
                .unwrap()
                .search_input
                .clone()
                .unwrap()
                .update(cx, |input, cx| {
                    input.set_value("since:2024-02-30", window, cx)
                });
        });
        window.render_frame(cx);
        window.click("graph-search", cx);
        assert!(this.read(cx).graph.as_ref().unwrap().commits.is_empty());
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.error.is_some())
        })
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("graph-search-clear", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 4)
        })
    });
    std::fs::remove_dir_all(repo.parent().unwrap()).unwrap();
}

#[gpui_kit::test]
async fn graph_query_enter_applies_author_since_and_message(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("query-enter");
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 4)
        })
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("graph-filters", cx);
        window.render_frame(cx);
        this.update(cx, |p, cx| {
            p.graph
                .as_ref()
                .unwrap()
                .search_input
                .clone()
                .unwrap()
                .update(cx, |input, cx| input.focus(window, cx));
        });
        window.render_frame(cx);
        // Typed into the one field; Enter applies instead of a separate button.
        window.input("author:x since:2026-01-01 fix", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.graph.as_ref().is_some_and(|g| !g.loading))
    });
    this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        assert_eq!(graph.search.author, "x");
        assert_eq!(graph.search.since, "2026-01-01");
        assert_eq!(graph.search.message, "fix");
        assert_eq!(graph.search.until, "");
        assert_eq!(graph.search.hash, "");
        assert_eq!(graph.search.path, None);
        assert_eq!(graph.active_filter_count(), 3);
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("graph-filters").label(), Some("筛选 · 3"));
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

#[gpui_kit::test]
async fn the_graph_shows_lanes_refs_details_and_diffs(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("lanes");
    let (window, this) = open(cx, repo.clone());

    // The repository header's graph button opens the tab and loads the first page.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.error.is_none() && !g.commits.is_empty())
        })
    });
    this.read_with(cx, |p, _| assert_eq!(p.active, Pane::Graph));

    let (subjects, shape, refs, branches) = this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        (
            graph
                .commits
                .iter()
                .map(|commit| commit.subject.clone())
                .collect::<Vec<_>>(),
            graph
                .rows
                .iter()
                .map(|row| {
                    let down: Vec<_> = row.down.iter().map(|&(from, to, _)| (from, to)).collect();
                    (row.lane, down)
                })
                .collect::<Vec<_>>(),
            graph.commits[0]
                .refs
                .iter()
                .map(|r| (r.name.clone(), r.head))
                .collect::<Vec<_>>(),
            graph
                .branches
                .iter()
                .map(|branch| branch.name.clone())
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(subjects, ["merge", "feat", "two", "one"]);
    // main stays on lane 0; the feature line runs beside "two" and curves into "one".
    assert_eq!(
        shape,
        [
            (0, vec![(0, 0), (0, 1)]),
            (1, vec![(0, 0), (1, 1)]),
            (0, vec![(0, 0), (1, 0)]),
            (0, vec![]),
        ]
    );
    assert!(refs.iter().any(|(name, head)| name == "main" && *head));
    // for-each-ref sorts by committerdate: the merge (main) is newer than feat (feature).
    assert_eq!(branches, ["main", "feature"]);

    // Selecting a commit loads its details; the merge lists the feature's file.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.graph_select(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.details_loading && g.details.is_some())
        })
    });
    let files = this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        match graph.details.as_ref().unwrap() {
            Ok(details) => details
                .files
                .iter()
                .map(|file| file.path.display().to_string())
                .collect::<Vec<_>>(),
            Err(error) => panic!("{error}"),
        }
    });
    assert_eq!(files, ["b.txt"]);

    // The details panel sizes to its content up to the maximum, leaving the rest to the list.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let details = window.find("graph-details").bounds();
        assert!(
            details.size.height < theme::GRAPH_DETAILS_MAX,
            "details took the {max:?} maximum instead of its content: {details:?}",
            max = theme::GRAPH_DETAILS_MAX
        );
        assert!(details.size.height > theme::SECTION_HEIGHT);
        // The content is laid out in full, not squeezed to a sliver under the header.
        let file = window.find(("graph-file", 0usize)).bounds();
        assert!(
            file.size.height == theme::ROW_HEIGHT
                && file.origin.y >= details.origin.y
                && file.bottom() <= details.bottom(),
            "the changed file row is clipped: {file:?} in {details:?}"
        );
    })
    .unwrap();

    // Clicking the file opens the commit's diff for it; the graph tab stays open.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.graph_open_diff(0, window, cx));
    })
    .unwrap();
    this.read_with(cx, |p, _| {
        assert_eq!(p.active, Pane::Diff);
        assert!(p.graph.is_some());
        let diff = p.diff.tab.as_ref().unwrap();
        assert!(diff.label.contains("b.txt"), "{}", diff.label);
        assert!(
            matches!(
                diff.checkpoint,
                Some(crate::session::review_progress::ComparisonSource::Commit { .. })
            ),
            "commit Diff has no persistent source"
        );
        let Some(request) = diff.request() else {
            panic!("the tab is not a Git diff");
        };
        let Operation::CommitDiff { commit, path, .. } = &request.operation else {
            panic!("not a commit diff");
        };
        assert_eq!(path, &PathBuf::from("b.txt"));
        assert_eq!(commit.len(), 40);
    });
    // A commit's diff offers no staging, once loaded either.
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.diff.doc.is_some())
    });
    this.read_with(cx, |p, _| assert!(!p.diff_partial_ok()));

    // The branch filter narrows the history to one branch.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.graph_set_scope(GraphScope::Branch("refs/heads/feature".into()), window, cx)
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph.as_ref().is_some_and(|g| {
                !g.loading && g.commits.len() == 2 && g.commits[0].subject == "feat"
            })
        })
    });

    // Closing the graph tab in the background leaves the diff tab active.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.close_graph(window, cx));
    })
    .unwrap();
    this.read_with(cx, |p, _| {
        assert!(p.graph.is_none());
        assert_eq!(p.active, Pane::Diff);
    });
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

#[gpui_kit::test]
async fn tag_details_follow_selection_and_cancel_closed_requests(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("tag-details");
    git(
        &repo,
        &["tag", "-a", "release", "-m", "发布摘要\n\n完整中文说明"],
    );
    git(&repo, &["tag", "light"]);
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && !g.commits.is_empty())
        })
    });
    let id = this.read_with(cx, |p, _| p.graph.as_ref().unwrap().repo.id.clone());
    let chip = this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        let ref_index = graph.commits[0]
            .refs
            .iter()
            .position(|reference| reference.name == "release")
            .unwrap();
        SharedString::from(format!("graph-tag-chip-0-{ref_index}"))
    });
    let chip_ready = chip.clone();
    settle(cx, Some(window), |cx| {
        cx.update_window(window.into(), |_, window, _| {
            window.try_find(chip_ready.clone()).is_some()
        })
        .unwrap()
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(chip, cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.details_loading && g.tag_details.is_some())
        })
    });
    this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        assert_eq!(graph.tag.as_deref(), Some("release"));
        assert!(
            graph.selected.is_none(),
            "tag click must not bubble into commit selection"
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.graph_select_tag(&id, "release".into(), window, cx);
            let first = p.graph.as_ref().unwrap().details_cancel.clone();
            p.graph_select_tag(&id, "light".into(), window, cx);
            assert!(first.load(Ordering::Relaxed));
            p.graph_select_tag(&id, "release".into(), window, cx);
            assert!(!Arc::ptr_eq(
                &first,
                &p.graph.as_ref().unwrap().details_cancel
            ));
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.details_loading && g.tag_details.is_some())
        })
    });
    this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        assert_eq!(graph.tag.as_deref(), Some("release"));
        assert!(graph.selected.is_none());
        assert_eq!(
            graph
                .tag_details
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .message,
            "发布摘要\n\n完整中文说明\n"
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.graph_select_tag(&id, "release".into(), window, cx);
            let old = p.graph.as_ref().unwrap().details_cancel.clone();
            p.close_graph(window, cx);
            assert!(old.load(Ordering::Relaxed));
            p.open_git_graph(0, window, cx);
            p.graph_select_tag(&id, "light".into(), window, cx);
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && !g.details_loading && g.tag_details.is_some())
        })
    });
    this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        assert_eq!(graph.tag.as_deref(), Some("light"));
        let details = graph.tag_details.as_ref().unwrap().as_ref().unwrap();
        assert!(!details.annotated);
        assert!(details.message.is_empty());
    });
    git(&repo, &["tag", "-d", "release"]);
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.graph_select_tag(&id, "release".into(), window, cx)
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.details_loading && g.tag_details.is_some())
        })
    });
    this.read_with(cx, |p, _| {
        assert!(
            p.graph
                .as_ref()
                .unwrap()
                .tag_details
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap_err()
                .contains("不存在")
        )
    });
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.graph_select_tag(&id, "light".into(), window, cx);
            let old = p.graph.as_ref().unwrap().details_cancel.clone();
            p.graph_select(0, window, cx);
            assert!(old.load(Ordering::Relaxed));
            assert!(p.graph.as_ref().unwrap().tag.is_none());
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.details_loading && g.details.is_some())
        })
    });
    this.read_with(cx, |p, _| {
        assert!(p.graph.as_ref().unwrap().tag_details.is_none())
    });
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

fn git_out(dir: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Types into the focused picker, then presses Enter (input events land between updates).
fn type_and_enter(cx: &mut TestAppContext, window: WindowHandle<Root>, text: Option<&str>) {
    if let Some(text) = text {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.input(text, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn tags_on(cx: &mut TestAppContext, this: &Entity<Workbench>, index: usize) -> Vec<String> {
    this.read_with(cx, |p, _| {
        p.graph.as_ref().map_or(Vec::new(), |graph| {
            graph.commits.get(index).map_or(Vec::new(), |commit| {
                commit
                    .refs
                    .iter()
                    .filter(|r| matches!(r.kind, RefKind::Tag))
                    .map(|r| r.name.clone())
                    .collect()
            })
        })
    })
}

#[gpui_kit::test]
async fn tags_are_added_and_deleted_from_the_graph(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("tags");
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 4)
        })
    });
    let (id, merge, one) = this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        (
            graph.repo.id.clone(),
            graph.commits[0].hash.clone(),
            graph.commits[3].hash.clone(),
        )
    });

    // 添加标签…: the name, then a message, makes an annotated tag shown on the commit.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.open_create_tag(&id, merge.clone(), window, cx)
        });
    })
    .unwrap();
    type_and_enter(cx, window, Some("v1"));
    let labels: Vec<bool> = this.read_with(cx, |p, _| {
        let (items, _) = p.quick_open.as_ref().unwrap().items.as_ref().unwrap();
        items
            .iter()
            .map(|item| matches!(item.pick, super::super::quick_open::Pick::CreateTag { push, .. } if push))
            .collect()
    });
    assert_eq!(labels, [false, true]);
    type_and_enter(cx, window, Some("第一版"));
    settle(cx, None, |cx| tags_on(cx, &this, 0) == ["v1"]);
    assert_eq!(git_out(&repo, &["cat-file", "-t", "v1"]), "tag");
    assert_eq!(
        git_out(&repo, &["tag", "-l", "--format=%(contents)", "v1"]),
        "第一版"
    );

    // Without a message the tag is lightweight.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_create_tag(&id, one.clone(), window, cx));
    })
    .unwrap();
    type_and_enter(cx, window, Some("v0"));
    type_and_enter(cx, window, None);
    settle(cx, None, |cx| tags_on(cx, &this, 3) == ["v0"]);
    assert_eq!(git_out(&repo, &["cat-file", "-t", "v0"]), "commit");

    // 删除标签… asks first; 删除本地标签 removes it from the repository and the graph.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.scm_delete_tag(&id, "v1".into(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("删除本地标签");
    settle(cx, None, |cx| tags_on(cx, &this, 0).is_empty());
    assert_eq!(git_out(&repo, &["tag", "--list"]), "v0");
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

#[gpui_kit::test]
async fn a_new_scope_replaces_a_page_still_loading(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("scope");
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && !g.commits.is_empty())
        })
    });
    // "加载更多" is still running when the branch filter changes.
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| {
            p.graph_load(false, window, cx);
            p.graph_set_scope(GraphScope::Branch("refs/heads/feature".into()), window, cx);
        });
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.graph.as_ref().is_some_and(|g| !g.loading))
    });
    let subjects = this.read_with(cx, |p, _| {
        p.graph
            .as_ref()
            .unwrap()
            .commits
            .iter()
            .map(|commit| commit.subject.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(subjects, ["feat", "one"]);
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

#[gpui_kit::test]
async fn a_commit_made_elsewhere_reloads_the_open_graph(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("follow-head");
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    let top = |cx: &mut TestAppContext| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .filter(|g| !g.loading)
                .and_then(|g| g.commits.first().map(|c| c.subject.clone()))
        })
    };
    settle(cx, None, |cx| top(cx).as_deref() == Some("merge"));
    // A commit in a terminal; the next status refresh sees HEAD move.
    git(
        &repo,
        &["commit", "-q", "--allow-empty", "-m", "from the terminal"],
    );
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.refresh(window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        top(cx).as_deref() == Some("from the terminal")
    });
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

#[gpui_kit::test]
async fn graph_filters_collapse_by_default_and_toggle_from_the_header(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("filters-toggle");
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 4)
        })
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // The advanced filters are folded; only the header's 筛选 button shows.
        assert!(window.try_find("graph-search-input").is_none());
        assert!(window.try_find("graph-filters").is_some());
        assert_eq!(window.find("graph-filters").label(), Some("筛选"));
        assert!(!this.read(cx).graph.as_ref().unwrap().filters_open);

        window.click("graph-filters", cx);
        window.render_frame(cx);
        assert!(window.try_find("graph-search-input").is_some());
        assert!(this.read(cx).graph.as_ref().unwrap().filters_open);

        window.click("graph-filters", cx);
        window.render_frame(cx);
        assert!(window.try_find("graph-search-input").is_none());
        assert!(!this.read(cx).graph.as_ref().unwrap().filters_open);
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

#[gpui_kit::test]
async fn graph_filter_count_stays_visible_when_the_filters_are_folded(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("filters-count");
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 4)
        })
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("graph-filters", cx);
        window.render_frame(cx);
        this.update(cx, |p, cx| {
            p.graph
                .as_ref()
                .unwrap()
                .search_input
                .clone()
                .unwrap()
                .update(cx, |input, cx| {
                    input.set_value("author:Fixture path:a.txt", window, cx)
                });
        });
        window.render_frame(cx);
        window.click("graph-search", cx);
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.graph.as_ref().is_some_and(|g| !g.loading))
    });
    this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        let count = graph.active_filter_count();
        assert_eq!(count, 2);
        assert_eq!(filter_label(count), "筛选 · 2");
        assert!(
            graph.filters_open,
            "applying a filter keeps the inputs open"
        );
    });

    // Folding the inputs leaves the applied count on the header button.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("graph-filters", cx);
        window.render_frame(cx);
    })
    .unwrap();
    this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        assert!(!graph.filters_open);
        assert_eq!(graph.active_filter_count(), 2);
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("graph-search-input").is_none());
        assert_eq!(window.find("graph-filters").label(), Some("筛选 · 2"));
        // Clearing is one click away once the filters are open again.
        window.click("graph-filters", cx);
        window.render_frame(cx);
        assert!(window.try_find("graph-search-clear").is_some());
        window.click("graph-search-clear", cx);
        window.render_frame(cx);
        assert_eq!(window.find("graph-filters").label(), Some("筛选"));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| p.graph.as_ref().is_some_and(|g| !g.loading))
    });
    this.read_with(cx, |p, _| {
        let graph = p.graph.as_ref().unwrap();
        assert_eq!(graph.active_filter_count(), 0);
        assert_eq!(filter_label(graph.active_filter_count()), "筛选");
    });
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}

#[gpui_kit::test]
async fn graph_row_hover_fills_the_whole_row_with_the_stronger_tint(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let repo = fixture("row-hover");
    let (window, this) = open(cx, repo.clone());
    cx.update_window(window.into(), |_, window, cx| {
        this.update(cx, |p, cx| p.open_git_graph(0, window, cx));
    })
    .unwrap();
    settle(cx, None, |cx| {
        this.read_with(cx, |p, _| {
            p.graph
                .as_ref()
                .is_some_and(|g| !g.loading && g.commits.len() == 4)
        })
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let hover: gpui_kit::Background = theme::colors(cx).graph_row_hover.into();
        let scale = window.scale_factor();
        let first = window.find(("graph-row", 0usize)).bounds();
        let second = window.find(("graph-row", 1usize)).bounds();
        let covers = |window: &Window, bounds: gpui::Bounds<gpui::Pixels>| {
            let center = bounds.center().scale(scale);
            window.painted_quads().iter().any(|quad| {
                quad.background == hover
                    && quad.bounds.contains(&center)
                    && quad.content_mask.bounds.contains(&center)
            })
        };
        assert!(
            !covers(window, first) && !covers(window, second),
            "a graph row is tinted before the pointer is over it"
        );

        window.hover(("graph-row", 0usize), cx);
        assert!(
            covers(window, first),
            "hovering a graph row did not paint graph_row_hover over its full width"
        );
        let row = window.find(("graph-row", 0usize)).bounds();
        for x in [row.left() + gpui::px(1.), row.right() - gpui::px(1.)] {
            let edge = gpui::point(x, row.center().y).scale(scale);
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .any(|quad| { quad.background == hover && quad.bounds.contains(&edge) }),
                "the hover tint stops short of the row's edge"
            );
        }
        assert!(!covers(window, second), "only the hovered row is tinted");

        window.hover(("graph-row", 1usize), cx);
        assert!(
            covers(window, second),
            "the pointer's new row is not tinted"
        );
        assert!(
            !covers(window, first),
            "the tint stayed on the row the pointer left"
        );
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(repo.parent().unwrap());
}
