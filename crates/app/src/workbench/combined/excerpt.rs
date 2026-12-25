//! Bounded rendering data for Git's three-line-context patch.
use std::ops::Range;

const MAX_LINES: usize = 64;
const MAX_BYTES: usize = 512;

pub(super) struct Hunk {
    pub first: usize,
    pub start: usize,
    pub end: usize,
    pub label: String,
    pub added: usize,
    pub deleted: usize,
}

impl Hunk {
    /// Count the entire hunk, but link only to visible changes. Prefer the new
    /// range as soon as an insertion is visible, even after leading deletions.
    fn record(&mut self, prefix: u8, number: usize, visible: bool) {
        let count = match prefix {
            b'+' => &mut self.added,
            b'-' => &mut self.deleted,
            _ => return,
        };
        *count += 1;
        let first = *count == 1;
        if visible && (prefix == b'+' || self.added == 0) {
            if first {
                self.start = number;
            }
            self.end = number;
        }
    }
}

pub(super) struct Line {
    /// Old line for deletions, new line otherwise. Text includes the patch prefix.
    pub number: usize,
    pub text: String,
    pub skipped: usize,
    pub hunk: usize,
    pub old: Option<usize>,
    /// Index of the opposite side in a replacement. Context needs no copy.
    pub peer: Option<usize>,
    /// Byte ranges in code(), without the patch prefix.
    pub marks: Vec<Range<usize>>,
}

impl Line {
    pub fn new_number(&self) -> Option<usize> {
        (!self.text.starts_with('-')).then_some(self.number)
    }

    pub fn code(&self) -> &str {
        self.text.get(1..).unwrap_or_default()
    }
}

#[derive(Default)]
pub(super) struct Excerpt {
    pub lines: Vec<Line>,
    pub hunks: Vec<Hunk>,
    pub split_order: Vec<usize>,
    pub added: usize,
    pub deleted: usize,
    pub note: Option<String>,
}

fn header(line: &str) -> Option<(usize, usize, &str)> {
    let (ranges, label) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (a, b) = ranges.split_once(" +")?;
    // A zero-length range points *before* the next line on that side.
    let cursor = |s: &str| {
        let (start, count) = s.split_once(',').unwrap_or((s, "1"));
        start
            .parse::<usize>()
            .ok()?
            .checked_add(usize::from(count == "0"))
    };
    Some((cursor(a)?, cursor(b)?, label.trim()))
}

impl Excerpt {
    fn pair(&mut self, old: usize, new: usize) {
        let (before, after) = self.lines.split_at_mut(new);
        let (a, b) = (&mut before[old], &mut after[0]);
        a.peer = Some(new);
        b.peer = Some(old);
        (a.marks, b.marks) = crate::diff_doc::char_changes(a.code(), b.code());
    }

    // Resolve insertions before a similar line without reordering the unified patch.
    // Store only indices. Unpaired additions may precede a match in the right column.
    fn align_lines(&mut self) {
        let mut i = 0;
        while i < self.lines.len() {
            if self.lines[i].new_number().is_some() {
                self.split_order.push(i);
                i += 1;
                continue;
            }
            let hunk = self.lines[i].hunk;
            let start = i;
            while self
                .lines
                .get(i)
                .is_some_and(|l| l.hunk == hunk && l.new_number().is_none())
            {
                i += 1;
            }
            let mid = i;
            while self
                .lines
                .get(i)
                .is_some_and(|l| l.hunk == hunk && l.old.is_none())
            {
                i += 1;
            }
            let codes =
                |range: Range<usize>| self.lines[range].iter().map(Line::code).collect::<Vec<_>>();
            let anchors = crate::diff_doc::align(&codes(start..mid), &codes(mid..i));
            let (mut left, mut right) = (start, mid);
            for (a, b) in anchors.into_iter().chain([(mid - start, i - mid)]) {
                let (x, y) = (start + a, mid + b);
                while left < x || right < y {
                    self.split_order.push(if left < x { left } else { right });
                    if left < x && right < y {
                        self.pair(left, right);
                    }
                    left += usize::from(left < x);
                    right += usize::from(right < y);
                }
                if x < mid {
                    self.split_order.push(x);
                    self.pair(x, y);
                    left += 1;
                    right += 1;
                }
            }
        }
    }

    pub fn parse(bytes: &[u8]) -> Self {
        let mut body = Self::default();
        let Ok(text) = std::str::from_utf8(bytes) else {
            body.note = Some("非 UTF-8 内容，请打开单文件比较".into());
            return body;
        };
        let mut skipped = 0;
        let mut in_hunk = false;
        let mut pending = None;
        let (mut left, mut right) = (0usize, 0usize);
        for line in text.lines() {
            if line.starts_with("diff --git ") {
                in_hunk = false;
                continue;
            }
            if line.starts_with("@@") {
                let Some((a, b, label)) = header(line) else {
                    in_hunk = false;
                    continue;
                };
                skipped = if in_hunk { b.saturating_sub(right) } else { 0 };
                (left, right) = (a, b);
                in_hunk = true;
                pending = Some(label);
                continue;
            }
            if !in_hunk {
                continue;
            }
            let prefix = line.as_bytes().first().copied().unwrap_or(b' ');
            match prefix {
                b'+' => body.added += 1,
                b'-' => body.deleted += 1,
                b' ' => (),
                _ => continue, // Includes Git's no-newline marker.
            }
            let index = body.lines.len();
            let number = if prefix == b'-' { left } else { right };
            if index < MAX_LINES
                && let Some(label) = pending.take()
            {
                body.hunks.push(Hunk {
                    first: index,
                    start: number,
                    end: number,
                    label: label[..label.floor_char_boundary(MAX_BYTES)].into(),
                    added: 0,
                    deleted: 0,
                });
            }
            if pending.is_none()
                && let Some(hunk) = body.hunks.last_mut()
            {
                hunk.record(prefix, number, index < MAX_LINES);
            }
            if (line.len() > MAX_BYTES || index == MAX_LINES) && body.note.is_none() {
                body.note = Some("部分内容已省略，点击文件名查看完整差异".into());
            }
            if index == MAX_LINES {
                continue;
            }
            body.lines.push(Line {
                number,
                text: line[..line.floor_char_boundary(MAX_BYTES)].to_owned(),
                skipped: std::mem::take(&mut skipped),
                hunk: body.hunks.len() - 1,
                old: (prefix != b'+').then_some(left),
                peer: None,
                marks: Vec::new(),
            });
            left = left.saturating_add(usize::from(prefix != b'+'));
            right = right.saturating_add(usize::from(prefix != b'-'));
        }
        body.align_lines();
        if body.lines.is_empty() {
            body.note = Some(
                if bytes.is_empty() {
                    "当前没有差异"
                } else {
                    "无可预览的文本行，请打开单文件比较"
                }
                .into(),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_excerpt_pairs_only_within_a_change_and_tracks_both_sides() {
        let body = Excerpt::parse(
            concat!(
                "diff --git a/test b/test\n--- a/test\n+++ b/test\n",
                "@@ -8,5 +12,5 @@ fn 示例() {\n before\n-值 = 3;\n-drop\n",
                "\\ No newline at end of file\n+值 = 42;\n middle\n+extra\n after\n",
                "@@ -20,2 +23,0 @@ remove\n-one\n-two\n",
                "@@ -27,0 +29 @@ insert\n+new\n"
            )
            .as_bytes(),
        );
        assert_eq!(body.hunks.len(), 3);
        let h = &body.hunks[0];
        assert_eq!(h.label, "fn 示例() {");
        assert_eq!((h.start, h.end, h.added, h.deleted), (13, 15, 2, 2));
        let lines = &body.lines;
        assert_eq!(lines[1].peer, Some(3));
        assert_eq!(lines[3].peer, Some(1));
        assert_eq!(&lines[1].code()[lines[1].marks[0].clone()], "3");
        assert_eq!(&lines[3].code()[lines[3].marks[0].clone()], "42");
        assert_eq!((lines[4].old, lines[4].new_number()), (Some(11), Some(14)));
        assert_eq!((lines[2].peer, lines[5].peer), (None, None));
        assert_eq!((lines[7].skipped, lines[9].skipped), (7, 5));
        assert_eq!((lines[8].peer, lines[9].peer), (None, None));
        assert_eq!((body.hunks[1].start, body.hunks[1].end), (20, 21));
        assert_eq!((body.hunks[2].start, body.hunks[2].end), (29, 29));
    }

    #[test]
    fn combined_excerpt_bounds_text_without_losing_totals_or_coordinates() {
        let text = format!(
            "@@ -5,2 +6,2 @@\n context\n-old\n+{}\n@@ -90,0 +95,100 @@\n{}@@ -250 +350,0 @@\n-hidden\n",
            "测".repeat(200),
            "+item\n".repeat(100)
        );
        let body = Excerpt::parse(text.as_bytes());
        assert_eq!((body.deleted, body.added), (2, 101));
        assert_eq!(body.hunks.len(), 2);
        let last = &body.hunks[1];
        assert_eq!((last.added, last.deleted), (100, 0));
        assert_eq!(last.end, body.lines.last().unwrap().number);
        assert_eq!(body.lines.len(), MAX_LINES);
        assert_eq!(
            (body.lines[1].number, body.lines[1].text.as_str()),
            (6, "-old")
        );
        assert!(body.lines[2].text.len() <= MAX_BYTES);
        assert_eq!(body.lines[2].number, 7);
        assert_eq!(body.lines[3].number, 95);
        assert_eq!(body.lines[3].skipped, 87);
        assert!(body.note.is_some());
        for bytes in [&[255u8][..], b"Binary files differ", b""] {
            assert!(Excerpt::parse(bytes).note.is_some());
        }
    }
}
