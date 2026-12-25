//! File navigation follows the visible Changes tree, not porcelain or tab order.
use super::*;
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
};

gpui_kit::actions!(diff_files, [PreviousFile, NextFile]);

pub fn key_bindings() -> [KeyBinding; 2] {
    let context = Some("WorkspaceEditor && !Input && !Terminal");
    [
        KeyBinding::new("cmd-alt-up", PreviousFile, context),
        KeyBinding::new("cmd-alt-down", NextFile, context),
    ]
}

/// Recomputed on status/tree changes or a new Diff, never from the render callback.
pub(super) struct Neighbors {
    previous: Option<usize>,
    next: Option<usize>,
    number: usize,
    count: usize,
}

impl Workbench {
    pub(super) fn diff_neighbors(&self) -> Option<Neighbors> {
        let request = self.diff.tab.as_ref()?.request()?;
        let (side, path, original, untracked) = match &request.operation {
            Operation::Diff {
                side,
                path,
                original_path,
            } => (*side, path, original_path.as_ref(), false),
            Operation::UntrackedDiff { path } => (DiffSide::Worktree, path, None, true),
            _ => return None,
        };
        let g = self.group_of(&request.repo.id)?;
        let status = self.groups[g].status.as_ref()?.as_ref().ok()?;
        let mut route = Neighbors {
            previous: None,
            next: None,
            number: 0,
            count: 0,
        };
        for (row, item) in self.rows.iter().enumerate() {
            let Row::File(group, index, kind, _) = item else {
                continue;
            };
            if *group != g || matches!(kind, DiffSide::Staged) != matches!(side, DiffSide::Staged) {
                continue;
            }
            let change = status.changes.get(*index)?;
            if change.kind == ChangeKind::Conflict {
                continue;
            }
            route.count += 1;
            if change.path == *path
                && change.original_path.as_ref() == original
                && (change.kind == ChangeKind::Untracked) == untracked
            {
                route.number = route.count;
            } else if route.number == 0 {
                route.previous = Some(row);
            } else if route.next.is_none() {
                route.next = Some(row);
            }
        }
        (route.number != 0 && route.count > 1).then_some(route)
    }

    pub(super) fn step_diff_file(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(files) = self
            .diff
            .files
            .as_ref()
            .filter(|_| self.active == Pane::Diff)
        else {
            cx.propagate();
            return;
        };
        let Some(row) = (if forward { files.next } else { files.previous }) else {
            return;
        };
        let Some(&Row::File(group, index, side, _)) = self.rows.get(row) else {
            return;
        };
        self.scm_selected = self.scm_target(row);
        self.scm_list.scroll_to_reveal_item(row);
        self.open_diff(group, index, side, window, cx);
        // Resolve the edge only once folding and whitespace filtering have finished.
        self.diff.pending_scroll = Some(if forward {
            diff_view::PendingScroll::FirstChange
        } else {
            diff_view::PendingScroll::LastChange
        });
    }

    pub(super) fn render_diff_files(
        &self,
        files: &Neighbors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button =
            |forward: bool, row: Option<usize>| {
                let (id, icon, name) = if forward {
                    (
                        "diff-next-file",
                        IconName::ChevronRight,
                        "下一个变更文件 (⌘⌥↓)",
                    )
                } else {
                    (
                        "diff-previous-file",
                        IconName::ChevronLeft,
                        "上一个变更文件 (⌘⌥↑)",
                    )
                };
                let label = row.and_then(|r| {
                    let Row::File(g, i, ..) = self.rows.get(r)? else {
                        return None;
                    };
                    let status = self.groups.get(*g)?.status.as_ref()?.as_ref().ok()?;
                    let path = &status.changes.get(*i)?.path;
                    Some(format!(
                        "{name} · {}",
                        path.to_string_lossy().replace(SINGLE_LINE, "⏎")
                    ))
                });
                Button::new(id)
                    .ghost()
                    .xsmall()
                    .icon(icon)
                    .accessibility_label(name)
                    .tooltip(label.unwrap_or_else(|| name.to_owned()))
                    .disabled(row.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.step_diff_file(forward, window, cx)
                    }))
            };
        h_flex()
            .flex_shrink_0()
            .child(button(false, files.previous))
            .child(
                div()
                    .id("diff-file-position")
                    .test_support()
                    .text_size(theme::TEXT_CAPTION)
                    .aria_label(format!(
                        "变更文件，第 {} 个，共 {} 个",
                        files.number, files.count
                    ))
                    .child(format!("{}/{}", files.number, files.count)),
            )
            .child(button(true, files.next))
            .into_any_element()
    }
}
