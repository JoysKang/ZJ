//! All layouts share one sequence of fixed-height rows, including hunk separators.
use super::*;
use excerpt::Line;
use gpui_kit::component::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Gap(usize),
    Code(usize),
    Empty(usize),
}

impl Row {
    fn index(self) -> usize {
        match self {
            Self::Gap(i) | Self::Code(i) | Self::Empty(i) => i,
        }
    }
}

impl Excerpt {
    fn rows(&self, split: bool, clean: bool) -> impl Iterator<Item = Row> + '_ {
        let count = if split {
            self.split_order.len()
        } else {
            self.lines.len()
        };
        let index = move |row: usize| if split { self.split_order[row] } else { row };
        (0..count).flat_map(move |row| {
            let i = index(row);
            let line = &self.lines[i];
            let first = row == 0 || self.lines[index(row - 1)].hunk != line.hunk;
            let gap = (first && row > 0).then(|| Row::Gap(self.hunks[line.hunk].first));
            let code = if clean && line.new_number().is_none() {
                // A deletion-only hunk still needs a scroll target in the new version.
                (first
                    && self.lines[i..]
                        .iter()
                        .take_while(|l| l.hunk == line.hunk)
                        .all(|l| l.new_number().is_none()))
                .then_some(Row::Empty(i))
            } else {
                Some(Row::Code(i))
            };
            gap.into_iter().chain(code)
        })
    }

    pub(super) fn last_hunk_height(&self, (split, clean): (bool, bool)) -> Pixels {
        let n = self
            .rows(split, clean)
            .filter(|row| self.lines[row.index()].hunk + 1 == self.hunks.len())
            .count();
        theme::ROW_HEIGHT * (n + usize::from(self.note.is_some())).max(1) as f32
    }

    pub(super) fn hunk_row(&self, hunk: usize, split: bool, clean: bool) -> usize {
        self.rows(split, clean)
            .position(|row| self.lines[row.index()].hunk == hunk)
            .unwrap_or(0)
    }

    pub(super) fn hunk_at(&self, row: usize, split: bool, clean: bool) -> usize {
        self.rows(split, clean).nth(row).map_or_else(
            || self.hunks.len().saturating_sub(1),
            |row| self.lines[row.index()].hunk,
        )
    }

    pub(super) fn map_row(&self, row: usize, from: (bool, bool), to: (bool, bool)) -> usize {
        let Some(source) = self.rows(from.0, from.1).nth(row) else {
            // The trailing note follows all source rows regardless of layout.
            return self.rows(to.0, to.1).count();
        };
        let line = &self.lines[source.index()];
        let target = match source {
            Row::Code(i)
                if (to.0 && line.old.is_none()) || (to.1 && line.new_number().is_none()) =>
            {
                Row::Code(line.peer.unwrap_or(i))
            }
            Row::Empty(i) if !to.1 => Row::Code(i),
            _ => source,
        };
        // For a hidden, unpaired deletion use the next surviving line in the same
        // hunk, or the previous one if the deletion ends the hunk.
        let mut previous = 0;
        for (offset, candidate) in self.rows(to.0, to.1).enumerate() {
            if self.lines[candidate.index()].hunk != line.hunk {
                continue;
            }
            if candidate == target || (to.1 && candidate.index() > target.index()) {
                return offset;
            }
            previous = offset;
        }
        previous
    }

    pub(super) fn render_body(&self, split: bool, clean: bool, cx: &App) -> AnyElement {
        let colors = theme::colors(cx);
        let mut block = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .font_family(Theme::global(cx).mono_font_family.clone())
            .line_height(theme::ROW_HEIGHT)
            .whitespace_nowrap();
        for row in self.rows(split, clean) {
            let line = &self.lines[row.index()];
            let content = match row {
                Row::Gap(_) => {
                    let label = &self.hunks[line.hunk].label;
                    band(&colors)
                        .bg(colors.panel)
                        .gap_3()
                        .when(line.skipped > 0, |bar| {
                            bar.child(format!("{} 行未改", line.skipped))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .child(label.clone()),
                        )
                }
                Row::Empty(_) => band(&colors).child("改后没有对应行"),
                Row::Code(_) if split => {
                    let old = line.old.map(|_| line);
                    let new = line
                        .new_number()
                        .map(|_| line)
                        .or_else(|| line.peer.map(|i| &self.lines[i]));
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .h(theme::ROW_HEIGHT)
                        .flex_shrink_0()
                        .child(cell(old, Column::Old, &colors))
                        .child(
                            cell(new, Column::New, &colors)
                                .border_l_1()
                                .border_color(colors.border),
                        )
                }
                Row::Code(_) => cell(
                    Some(line),
                    if clean { Column::Clean } else { Column::Inline },
                    &colors,
                ),
            };
            block = block.child(content);
        }
        if let Some(note) = &self.note {
            block = block
                .child(band(&colors).child(div().min_w_0().text_ellipsis().child(note.clone())));
        }
        block.into_any_element()
    }
}

fn band(colors: &theme::Colors) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .h(theme::ROW_HEIGHT)
        .flex_shrink_0()
        .px_3()
        .overflow_hidden()
        .text_color(colors.muted)
}

enum Column {
    Old,
    New,
    Inline,
    Clean,
}

fn cell(line: Option<&Line>, column: Column, colors: &theme::Colors) -> Div {
    let mut cell = h_flex().min_w_0().h(theme::ROW_HEIGHT).overflow_hidden();
    cell = match column {
        Column::Old | Column::New => cell.flex_1(),
        Column::Inline | Column::Clean => cell.w_full().flex_shrink_0(),
    };
    let Some(line) = line else {
        return cell.bg(pattern_slash(
            colors.diff_filler,
            theme::DIFF_HATCH.0,
            theme::DIFF_HATCH.1,
        ));
    };
    let number = |n: Option<usize>| {
        div()
            .w(theme::DIFF_GUTTER)
            .flex_shrink_0()
            .text_right()
            .text_color(colors.muted)
            .children(n.map(|n| n.to_string()))
    };
    if matches!(column, Column::Old | Column::Inline) {
        cell = cell.child(number(line.old));
    }
    if !matches!(column, Column::Old) {
        cell = cell.child(number(line.new_number()));
    }
    let mut text = StyledText::new(line.code().to_owned());
    let change = match (line.old, line.new_number()) {
        (None, _) => Some(("+", colors.added, colors.diff_added, colors.diff_added_text)),
        (_, None) => Some((
            "−",
            colors.deleted,
            colors.diff_deleted,
            colors.diff_deleted_text,
        )),
        _ => None,
    };
    if !matches!(column, Column::Clean)
        && let Some((sign, fg, bg, mark)) = change
    {
        cell = cell.bg(bg).child(
            div()
                .w(theme::DIFF_INDICATOR)
                .flex_shrink_0()
                .text_center()
                .text_color(fg)
                .child(sign),
        );
        if !line.marks.is_empty() {
            text = text.with_highlights(line.marks.iter().cloned().map(|range| {
                (
                    range,
                    HighlightStyle {
                        background_color: Some(mark),
                        ..Default::default()
                    },
                )
            }));
        }
    } else {
        cell = cell.child(div().w(theme::DIFF_INDICATOR).flex_shrink_0());
    }
    cell.child(
        div()
            .flex_1()
            .min_w_0()
            .text_color(colors.code)
            .text_ellipsis()
            .child(text),
    )
}

#[cfg(test)]
mod tests {
    use super::{Excerpt, Row};

    const INLINE: (bool, bool) = (false, false);
    const SPLIT: (bool, bool) = (true, false);
    const CLEAN: (bool, bool) = (false, true);

    #[test]
    fn combined_excerpt_layouts_keep_hunk_separators_and_empty_targets() {
        let body = Excerpt::parse(
            b"@@ -1,4 +1,3 @@\n a\n-b\n-c\n+B\n d\n@@ -10,2 +8,0 @@\n-x\n-y\n@@ -20,0 +18 @@\n+z\n",
        );
        use Row::*;
        assert_eq!(
            body.rows(true, false).collect::<Vec<_>>(),
            [
                Code(0),
                Code(1),
                Code(2),
                Code(4),
                Gap(5),
                Code(5),
                Code(6),
                Gap(7),
                Code(7)
            ]
        );
        assert_eq!(
            body.rows(false, true).collect::<Vec<_>>(),
            [Code(0), Code(3), Code(4), Gap(5), Empty(5), Gap(7), Code(7)]
        );
        for ((split, clean), starts) in
            [(INLINE, [0, 5, 8]), (SPLIT, [0, 4, 7]), (CLEAN, [0, 3, 5])]
        {
            for (hunk, row) in starts.into_iter().enumerate() {
                assert_eq!(body.hunk_row(hunk, split, clean), row);
                assert_eq!(body.hunk_at(row, split, clean), hunk);
                assert_eq!(body.hunk_at(row + 1, split, clean), hunk);
                assert_eq!(body.map_row(row, (split, clean), CLEAN), [0, 3, 5][hunk]);
            }
        }
        assert_eq!(body.map_row(3, INLINE, SPLIT), 1);
        assert_eq!(body.map_row(1, SPLIT, CLEAN), 1);
        assert_eq!(body.map_row(1, CLEAN, INLINE), 3);
        assert_eq!(body.map_row(2, INLINE, CLEAN), 1);
        assert_eq!(body.map_row(7, INLINE, CLEAN), 4);
        assert_eq!(body.map_row(4, CLEAN, INLINE), 6);
    }

    #[test]
    fn combined_excerpt_aligns_after_an_insert_without_reordering_either_side() {
        let b = Excerpt::parse(
            b"@@ -1 +1,2 @@\n-let count = items.len();\n+log();\n+let count = items.len() + 1;\n",
        );
        assert_eq!(b.lines[0].peer, Some(2));
        assert_eq!(b.split_order, [1, 0]);
        assert_eq!(b.map_row(0, INLINE, SPLIT), 1);
        assert_eq!(b.map_row(1, INLINE, SPLIT), 0);
        assert_eq!(b.map_row(2, INLINE, SPLIT), 1);
        assert_eq!(b.map_row(1, SPLIT, CLEAN), 1);
    }

    #[gpui_kit::test]
    fn combined_excerpt_paints_fixed_height_rows(cx: &mut gpui_kit::TestAppContext) {
        use crate::theme;
        use gpui_kit::*;

        cx.update(gpui_kit::init);
        let cx = cx.add_empty_window();
        let patch = format!(
            "@@ -1 +1 @@\n-x = 0;\n+x = 1;{}\n@@ -5,2 +4,0 @@\n-a\n-b\n",
            "测".repeat(200)
        );
        let body = Excerpt::parse(patch.as_bytes());
        let space = size(
            AvailableSpace::Definite(theme::SIDEBAR_WIDTH),
            AvailableSpace::MaxContent,
        );
        // Includes a separator, a deletion-only hunk and the truncation note.
        for ((split, clean), rows) in [(INLINE, 6.), (SPLIT, 5.), (CLEAN, 4.)] {
            let (_, hitbox) = cx.draw(Default::default(), space, |_, cx| {
                div()
                    .w_full()
                    .occlude()
                    .child(body.render_body(split, clean, cx))
            });
            assert_eq!(hitbox.unwrap().bounds.size.height, theme::ROW_HEIGHT * rows);
        }
    }

    #[test]
    fn combined_excerpt_maps_note_and_deletion_with_no_surviving_row() {
        let mut body = Excerpt::parse(b"@@ -1,2 +0,0 @@\n-a\n-b\n");
        body.note = Some("partial".into());
        assert_eq!(body.map_row(1, INLINE, CLEAN), 0);
        assert_eq!(body.map_row(2, INLINE, CLEAN), 1);
        assert_eq!(body.map_row(1, CLEAN, SPLIT), 2);
        assert_eq!(body.hunk_at(1, false, true), 0);
        assert_eq!(Excerpt::default().hunk_at(0, true, false), 0);
    }
}
