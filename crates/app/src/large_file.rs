//! Restricted viewing (开发说明「大文件与降级」, A18): files the editor does not open — over
//! 8 MB, with a line over 256 KiB, or not UTF-8 — are shown read-only, without highlighting,
//! or wrapping. One pass builds a bounded sparse index by line and byte distance.
//! The viewer reads a window around the screen; copying and search use the full text.

use crate::files::FileStamp;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

/// Minimum spacing. Each table has its own budget, so dense newlines never evict long-line ends.
pub const STRIDE: usize = 1024;
const BYTE_STRIDE: u64 = 256 * 1024;
const MAX_CHECKPOINTS: usize = 32 * 1024;
const PREFETCH_BYTES: u64 = 2 * BYTE_STRIDE;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Checkpoint {
    line: usize,
    offset: u64,
}

/// Bytes of a line that are shown; the rest of a longer line is cut with `…`.
pub const SHOWN_LINE_BYTES: usize = 4096;
/// Lines read at most per request (a screen is well under this).
pub const MAX_READ_LINES: usize = 4096;
/// The prefix checked for NUL bytes: a file with one is binary and not shown.
pub const BINARY_PROBE: usize = 64 * 1024;
const CHUNK: usize = 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct LineIndex {
    pub bytes: u64,
    pub lines: usize,
    /// `checkpoints[k]` is the byte offset where line `k * stride` starts.
    stride: usize,
    checkpoints: Vec<u64>,
    /// First line start after each byte span. The origin and EOF are implicit.
    byte_checkpoints: Vec<Checkpoint>,
    /// The file as indexed; a read that finds it different reports `Changed`.
    pub stamp: FileStamp,
}

impl LineIndex {
    fn byte_checkpoint(&self, line: usize) -> Checkpoint {
        let before = self.byte_checkpoints.partition_point(|p| p.line <= line);
        self.byte_checkpoints[..before]
            .last()
            .copied()
            .unwrap_or_default()
    }

    fn checkpoint(&self, line: usize) -> Checkpoint {
        let slot = (line / self.stride).min(self.checkpoints.len() - 1);
        let byte = self.byte_checkpoint(line);
        if byte.line > slot * self.stride {
            byte
        } else {
            Checkpoint {
                line: slot * self.stride,
                offset: self.checkpoints[slot],
            }
        }
    }

    /// Keep optional rows within a byte span on either side. Only the last row of a
    /// span can exceed its stride; leave that row out when its end is too far away.
    pub fn viewport(&self, visible: Range<usize>, margin: usize) -> Range<usize> {
        let end = visible.end.min(self.lines);
        let start = visible.start.min(end);
        let room = MAX_READ_LINES.saturating_sub(end - start);
        if byte_stride(self.bytes) > PREFETCH_BYTES {
            return start..end;
        }
        let first = start
            .saturating_sub(margin.min(room))
            .max(self.byte_checkpoint(start).line);
        let next = self.byte_checkpoints.partition_point(|p| p.line <= end);
        let boundary = self
            .byte_checkpoints
            .get(next)
            .copied()
            .unwrap_or(Checkpoint {
                line: self.lines,
                offset: self.bytes,
            });
        let span = boundary.offset - self.byte_checkpoint(end).offset;
        let last = boundary
            .line
            .saturating_sub(usize::from(span > PREFETCH_BYTES));
        first
            ..end
                .saturating_add(margin)
                .min(last.max(end))
                .min(first.saturating_add(MAX_READ_LINES))
    }
}

fn byte_stride(bytes: u64) -> u64 {
    BYTE_STRIDE.max(bytes.div_ceil(MAX_CHECKPOINTS as u64))
}

/// A line as shown: lossily decoded, tabs expanded, cut at `SHOWN_LINE_BYTES`.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub cut: bool,
}

#[derive(Debug)]
pub enum ReadError {
    /// The file changed since it was indexed: index it again.
    Changed,
    Io(io::Error),
}

impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> Self {
        ReadError::Io(error)
    }
}

/// Indexes `path` in one pass. `cancel` stops it (the viewer was closed or reopened).
pub fn index(path: &Path, cancel: &AtomicBool) -> io::Result<LineIndex> {
    let mut file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("不是普通文件"));
    }
    let stamp = FileStamp::of(&metadata);
    // An unchanged tail cannot prove that earlier line breaks were not rewritten.
    let mut buffer = vec![0; CHUNK];
    let mut checkpoints = vec![0];
    let mut stride = STRIDE;
    let mut byte_checkpoints = Vec::new();
    let byte_stride = byte_stride(stamp.len);
    let mut last_byte = 0;
    let (mut offset, mut newlines) = (0u64, 0usize);
    let mut ends_with_break = true;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
        }
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        // A growing file could otherwise outgrow the byte table's initial budget.
        if offset + read as u64 > stamp.len {
            return Err(io::Error::other("索引期间文件已变化，请重试"));
        }
        let chunk = &buffer[..read];
        if offset < BINARY_PROBE as u64 {
            let probe = (BINARY_PROBE as u64 - offset).min(read as u64) as usize;
            if chunk[..probe].contains(&0) {
                return Err(io::Error::other("二进制文件，不显示"));
            }
        }
        for (at, _) in chunk.iter().enumerate().filter(|(_, byte)| **byte == b'\n') {
            newlines += 1;
            let start = offset + at as u64 + 1;
            if newlines == checkpoints.len() * stride {
                if checkpoints.len() == MAX_CHECKPOINTS {
                    // Keep every other offset in place. The current slot is even, too.
                    for i in 1..MAX_CHECKPOINTS / 2 {
                        checkpoints[i] = checkpoints[i * 2];
                    }
                    checkpoints.truncate(MAX_CHECKPOINTS / 2);
                    stride *= 2;
                }
                checkpoints.push(start);
            }
            if start - last_byte >= byte_stride {
                byte_checkpoints.push(Checkpoint {
                    line: newlines,
                    offset: start,
                });
                last_byte = start;
            }
        }
        ends_with_break = chunk.last() == Some(&b'\n');
        offset += read as u64;
    }
    if FileStamp::of(&file.metadata()?) != stamp {
        return Err(io::Error::other("索引期间文件已变化，请重试"));
    }
    Ok(LineIndex {
        bytes: offset,
        // A final line without a newline still counts; an empty file shows one empty line.
        lines: (newlines + usize::from(!ends_with_break)).max(1),
        stride,
        checkpoints,
        byte_checkpoints,
        stamp,
    })
}

/// Reads the lines in `range` (clamped to the file and to `MAX_READ_LINES`).
pub fn read_lines(
    path: &Path,
    index: &LineIndex,
    range: Range<usize>,
) -> Result<Vec<Line>, ReadError> {
    let file = open_indexed(path, index)?;
    display_lines(file, index, range).map_err(ReadError::Io)
}

fn display_lines(
    file: impl Read + Seek,
    index: &LineIndex,
    range: Range<usize>,
) -> io::Result<Vec<Line>> {
    let end = range
        .end
        .min(index.lines)
        .min(range.start.saturating_add(MAX_READ_LINES));
    if range.start >= end {
        return Ok(Vec::new());
    }
    let mut reader = reader_at(file, index, range.start)?;
    let mut lines = Vec::with_capacity(end - range.start);
    for number in range.start..end {
        let line = read_line(&mut reader)?;
        if line.cut && number + 1 < end {
            let next = index.checkpoint(number + 1);
            if next.line == number + 1 {
                reader.seek(SeekFrom::Start(next.offset))?;
            } else {
                reader.skip_until(b'\n')?;
            }
        }
        lines.push(line);
    }
    Ok(lines)
}

/// Most text copied out of a large file at once.
pub const MAX_COPY_BYTES: usize = 16 * 1024 * 1024;

fn open_indexed(path: &Path, index: &LineIndex) -> Result<fs::File, ReadError> {
    let file = fs::File::open(path)?;
    if FileStamp::of(&file.metadata()?) != index.stamp {
        return Err(ReadError::Changed);
    }
    Ok(file)
}

/// Seek to the closer checkpoint, then scan only the remaining short gap.
fn reader_at<R: Read + Seek>(
    mut file: R,
    index: &LineIndex,
    line: usize,
) -> io::Result<BufReader<R>> {
    let checkpoint = index.checkpoint(line);
    file.seek(SeekFrom::Start(checkpoint.offset))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    for _ in checkpoint.line..line {
        reader.skip_until(b'\n')?;
    }
    Ok(reader)
}

/// The full text of the lines in `range` (lossily decoded), for copying; refused over
/// `MAX_COPY_BYTES`.
pub fn read_text(path: &Path, index: &LineIndex, range: Range<usize>) -> Result<String, ReadError> {
    let end = range.end.min(index.lines);
    let mut reader = reader_at(open_indexed(path, index)?, index, range.start.min(end))?;
    let mut bytes = Vec::new();
    let mut left = end.saturating_sub(range.start);
    // Chunk by chunk, so one huge line stops at the limit instead of being read whole.
    while left > 0 {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            break;
        }
        let (take, line_ends) = match buffer.iter().position(|b| *b == b'\n') {
            Some(at) => (at + 1, true),
            None => (buffer.len(), false),
        };
        if bytes.len() + take > MAX_COPY_BYTES {
            return Err(ReadError::Io(io::Error::other(format!(
                "选中的行超过 {} MB，没有复制",
                MAX_COPY_BYTES / 1024 / 1024
            ))));
        }
        bytes.extend_from_slice(&buffer[..take]);
        reader.consume(take);
        if line_ends {
            left -= 1;
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether `line` contains `query`: case-sensitive when the query has an uppercase letter,
/// otherwise ASCII case-insensitive (VS Code's smart case).
fn contains(line: &[u8], query: &[u8], sensitive: bool) -> bool {
    !query.is_empty()
        && line.windows(query.len()).any(|window| {
            if sensitive {
                window == query
            } else {
                window.eq_ignore_ascii_case(query)
            }
        })
}

/// The next (`forward`) or previous line after / before `from` that contains `query`,
/// wrapping around the file; `from` itself is checked last. `cancel` stops the scan.
pub fn find(
    path: &Path,
    index: &LineIndex,
    query: &str,
    from: usize,
    forward: bool,
    cancel: &AtomicBool,
) -> Result<Option<usize>, ReadError> {
    let sensitive = query.chars().any(char::is_uppercase);
    let query = query.as_bytes();
    let lines = index.lines;
    let from = from.min(lines.saturating_sub(1));
    // One pass from the top keeps the scan sequential; it remembers the matches it needs.
    let mut reader = reader_at(open_indexed(path, index)?, index, 0)?;
    let (mut first, mut last_before, mut first_after, mut last) = (None, None, None, None);
    for number in 0..lines {
        if number % STRIDE == 0 && cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Io(io::Error::new(
                io::ErrorKind::Interrupted,
                "已取消",
            )));
        }
        if !line_contains(&mut reader, query, sensitive, cancel)? {
            continue;
        }
        first.get_or_insert(number);
        last = Some(number);
        if number < from {
            last_before = Some(number);
        } else if number > from && first_after.is_none() {
            first_after = Some(number);
            if forward {
                break;
            }
        }
    }
    Ok(if forward {
        first_after.or(first)
    } else {
        last_before.or(last)
    })
}

/// Consumes the next line and says whether it contains `query`, holding at most a buffer
/// and `query.len() - 1` carried bytes however long the line is.
fn line_contains(
    reader: &mut impl BufRead,
    query: &[u8],
    sensitive: bool,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    let keep = query.len().saturating_sub(1);
    let mut window: Vec<u8> = Vec::new();
    let mut found = false;
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok(found);
        }
        let (take, line_ends) = match buffer.iter().position(|b| *b == b'\n') {
            Some(at) => (at, true),
            None => (buffer.len(), false),
        };
        if !found {
            window.extend_from_slice(&buffer[..take]);
            found = contains(&window, query, sensitive);
            let drop = window.len().saturating_sub(keep);
            window.drain(..drop);
        }
        reader.consume(if line_ends { take + 1 } else { take });
        if line_ends {
            return Ok(found);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
        }
    }
}

/// One byte of lookahead distinguishes an exact fit from a truncated line. On a cut
/// the caller can seek to the next line, or stop without scanning the remainder.
fn read_line(reader: &mut impl BufRead) -> io::Result<Line> {
    let mut bytes = Vec::new();
    reader
        .take(SHOWN_LINE_BYTES as u64 + 1)
        .read_until(b'\n', &mut bytes)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    } else if bytes.len() > SHOWN_LINE_BYTES
        && bytes.last() == Some(&b'\r')
        && reader.fill_buf()?.first() == Some(&b'\n')
    {
        // An exact fit with CRLF: the lookahead held only the CR.
        reader.consume(1);
        bytes.pop();
    }
    let cut = bytes.len() > SHOWN_LINE_BYTES;
    bytes.truncate(SHOWN_LINE_BYTES);
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    let text = String::from_utf8_lossy(&bytes);
    // A cut may split a character: drop the replacement character it leaves at the end.
    let text = if cut {
        text.trim_end_matches('\u{fffd}')
    } else {
        &text
    };
    Ok(Line {
        text: text.replace('\t', "    "),
        cut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str, contents: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("zj-large-{name}-{}", std::process::id()));
        fs::write(&path, contents).unwrap();
        path
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn indexes_sparsely_and_reads_any_range() {
        let mut contents = String::new();
        for n in 0..(STRIDE * 4 + 10) {
            contents.push_str(&format!("line {n}\r\n"));
        }
        let path = temp("ranges", contents.as_bytes());
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(index.lines, STRIDE * 4 + 10);
        assert_eq!(index.checkpoints.len(), 5);
        assert_eq!(index.bytes, contents.len() as u64);
        let read = |range| read_lines(&path, &index, range).unwrap();
        assert_eq!(texts(&read(0..2)), ["line 0", "line 1"]);
        let across = read(STRIDE - 1..STRIDE + 1);
        assert_eq!(
            texts(&across),
            [format!("line {}", STRIDE - 1), format!("line {STRIDE}")]
        );
        let tail = read(STRIDE * 4 + 8..usize::MAX);
        assert_eq!(
            texts(&tail),
            [
                format!("line {}", STRIDE * 4 + 8),
                format!("line {}", STRIDE * 4 + 9)
            ]
        );
        assert!(read(index.lines..index.lines + 5).is_empty());
        assert_eq!(read(0..usize::MAX).len(), MAX_READ_LINES);
        fs::remove_file(path).unwrap();
    }

    /// Count actual reads below BufReader, including any read-ahead across a newline.
    struct Meter {
        file: fs::File,
        bytes: usize,
    }

    impl Read for Meter {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let read = self.file.read(buffer)?;
            self.bytes += read;
            Ok(read)
        }
    }

    impl Seek for Meter {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.file.seek(position)
        }
    }

    #[test]
    fn viewport_skips_long_tails_and_keeps_all_visible_lines() {
        let mut contents = String::from("head\r\n");
        for n in 0..5 {
            contents.push_str(&format!("{n}{}needle{n}\r\n", "a".repeat(CHUNK)));
        }
        contents.push_str("after\r\nlast");
        let path = temp("sql", contents.as_bytes());
        let cancel = AtomicBool::new(false);
        let index = index(&path, &cancel).unwrap();
        assert_eq!(index.lines, 8);
        assert_eq!(index.byte_checkpoints.len(), 5);
        let read = |visible| {
            let range = index.viewport(visible, 512);
            let mut meter = Meter {
                file: fs::File::open(&path).unwrap(),
                bytes: 0,
            };
            let rows = display_lines(&mut meter, &index, range.clone()).unwrap();
            assert!(
                meter.bytes <= range.len() * 64 * 1024,
                "{} bytes",
                meter.bytes
            );
            (range, rows)
        };
        let (range, rows) = read(2..5);
        assert_eq!(range, 2..5);
        for (n, row) in rows.iter().enumerate() {
            assert!(row.cut);
            assert_eq!(row.text.len(), SHOWN_LINE_BYTES);
            assert!(row.text.starts_with(&(n + 1).to_string()));
        }
        let (range, rows) = read(6..7);
        assert_eq!(range, 6..8);
        assert_eq!(texts(&rows), ["after", "last"]);
        let (_, rows) = read(0..1);
        assert_eq!(texts(&rows), ["head"]);
        // The first span also contains a short line before the overlong one.
        assert_eq!(read(0..3).1[2].text.as_bytes()[0], b'1');
        assert_eq!(
            read_text(&path, &index, 2..4).unwrap(),
            contents
                .split_inclusive('\n')
                .skip(2)
                .take(2)
                .collect::<String>()
        );
        assert_eq!(
            find(&path, &index, "needle2", 0, true, &cancel).unwrap(),
            Some(3)
        );
        assert_eq!(read_text(&path, &index, 6..8).unwrap(), "after\r\nlast");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn exact_fit_crlf_and_cut_rows_leave_the_next_row_aligned() {
        let full = "x".repeat(SHOWN_LINE_BYTES);
        let contents = format!("{full}\r\n{full}y\r\n{full}\n{full}");
        let path = temp("boundary", contents.as_bytes());
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        let rows = read_lines(&path, &index, 0..4).unwrap();
        assert_eq!(
            rows.iter().map(|row| row.cut).collect::<Vec<_>>(),
            [false, true, false, false]
        );
        assert!(rows.iter().all(|row| row.text == full));
        assert_eq!(read_text(&path, &index, 0..4).unwrap(), contents);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_single_unterminated_long_line_needs_only_one_buffer() {
        let path = temp("json", &vec![b'x'; 4 * CHUNK]);
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        let mut meter = Meter {
            file: fs::File::open(&path).unwrap(),
            bytes: 0,
        };
        let rows = display_lines(&mut meter, &index, index.viewport(0..1, 512)).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].cut);
        assert_eq!(rows[0].text.len(), SHOWN_LINE_BYTES);
        assert_eq!(meter.bytes, 64 * 1024);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn dense_newlines_compact_offsets_without_losing_byte_checkpoints() {
        let count = STRIDE * MAX_CHECKPOINTS;
        let path = temp("dense", &vec![b'\n'; count]);
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&vec![b'x'; CHUNK]).unwrap();
        file.write_all(b"\nlast").unwrap();
        drop(file);
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(index.stride, STRIDE * 2);
        assert!(index.checkpoints.capacity() <= MAX_CHECKPOINTS);
        assert!(index.byte_checkpoints.capacity() <= MAX_CHECKPOINTS);
        assert_eq!(
            index.checkpoint(count - 1).offset,
            (count - index.stride) as u64
        );
        assert_eq!(
            index.checkpoint(count + 1).offset,
            (count + CHUNK + 1) as u64
        );
        assert_eq!(
            texts(&read_lines(&path, &index, count + 1..count + 2).unwrap()),
            ["last"]
        );
        assert_eq!(
            index.viewport(1000..1000 + MAX_READ_LINES, 512),
            1000..1000 + MAX_READ_LINES
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn copies_whole_lines_and_finds_with_smart_case_wrapping_around() {
        let mut contents = String::new();
        for n in 0..(STRIDE * 2) {
            contents.push_str(&format!(
                "{}\n",
                if n % 700 == 5 { "Error here" } else { "fine" }
            ));
        }
        let path = temp("find", contents.as_bytes());
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            read_text(&path, &index, 4..7).unwrap(),
            "fine\nError here\nfine\n"
        );
        let find = |query, from, forward| {
            find(&path, &index, query, from, forward, &AtomicBool::new(false)).unwrap()
        };
        // Matches at 5, 705, 1405.
        assert_eq!(find("error", 0, true), Some(5));
        assert_eq!(find("error", 5, true), Some(705));
        assert_eq!(find("error", 1405, true), Some(5));
        assert_eq!(find("error", 705, false), Some(5));
        assert_eq!(find("error", 5, false), Some(1405));
        assert_eq!(find("ERROR", 0, true), None);
        assert_eq!(find("Error", 0, true), Some(5));
        assert_eq!(find("missing", 0, true), None);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn long_lines_are_searched_and_copied_without_holding_them_whole() {
        // The match straddles the 64 KiB buffer boundary of a long line.
        let mut contents = "a".repeat(64 * 1024 - 3);
        contents.push_str("needle");
        contents.push_str(&"a".repeat(100_000));
        contents.push_str("\nshort\n");
        let path = temp("long-find", contents.as_bytes());
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            find(&path, &index, "needle", 1, true, &cancel).unwrap(),
            Some(0)
        );
        assert_eq!(
            find(&path, &index, "short", 0, true, &cancel).unwrap(),
            Some(1)
        );
        assert_eq!(read_text(&path, &index, 1..2).unwrap(), "short\n");
        // A line over the copy limit is refused, not read whole.
        let huge = temp("long-copy", &vec![b'x'; MAX_COPY_BYTES + 1]);
        let huge_index = super::index(&huge, &AtomicBool::new(false)).unwrap();
        assert!(read_text(&huge, &huge_index, 0..1).is_err());
        fs::remove_file(path).unwrap();
        fs::remove_file(huge).unwrap();
    }

    #[test]
    fn growing_and_rewritten_files_get_fresh_line_indexes() {
        let mut contents = String::new();
        for n in 0..(STRIDE + 5) {
            contents.push_str(&format!("line {n}\n"));
        }
        contents.push_str("partial");
        let path = temp("grow", contents.as_bytes());
        let cancel = AtomicBool::new(false);
        let old = index(&path, &cancel).unwrap();
        // Appended: the partial line gets its end, and more lines follow.
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        for n in 0..(STRIDE + 3) {
            writeln!(file, " end {n}").unwrap();
        }
        drop(file);
        let grown = index(&path, &cancel).unwrap();
        assert!(grown.lines > old.lines);
        assert_eq!(grown.lines, 2 * STRIDE + 8);
        // Rewritten with the same length: indexed from the start, not "appended".
        let bytes = fs::read(&path).unwrap();
        let rewritten: Vec<u8> = bytes
            .iter()
            .map(|b| if *b == b'e' { b'\n' } else { *b })
            .collect();
        fs::write(&path, &rewritten).unwrap();
        let rewritten_index = index(&path, &cancel).unwrap();
        assert_eq!(
            rewritten_index.lines,
            rewritten.iter().filter(|byte| **byte == b'\n').count()
                + usize::from(rewritten.last() != Some(&b'\n'))
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn last_line_without_newline_and_empty_files_count() {
        let path = temp("tail", b"a\nb");
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(index.lines, 2);
        assert_eq!(texts(&read_lines(&path, &index, 0..9).unwrap()), ["a", "b"]);
        fs::write(&path, b"").unwrap();
        let index = super::index(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(index.lines, 1);
        assert_eq!(texts(&read_lines(&path, &index, 0..1).unwrap()), [""]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn long_lines_are_cut_and_the_next_line_still_reads() {
        let mut contents = "é".repeat(SHOWN_LINE_BYTES); // two bytes each
        contents.push_str("\tafter\nnext\n");
        let path = temp("long", contents.as_bytes());
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        let lines = read_lines(&path, &index, 0..2).unwrap();
        assert!(lines[0].cut);
        assert_eq!(lines[0].text, "é".repeat(SHOWN_LINE_BYTES / 2));
        assert_eq!(
            lines[1],
            Line {
                text: "next".into(),
                cut: false
            }
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn non_utf8_shows_lossily_binary_is_refused_and_changes_are_noticed() {
        let path = temp("gbk", b"\xc4\xe3\xba\xc3\tok\n");
        let index = index(&path, &AtomicBool::new(false)).unwrap();
        let line = &read_lines(&path, &index, 0..1).unwrap()[0];
        assert!(line.text.ends_with("    ok"));
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"more\n").unwrap();
        drop(file);
        assert!(matches!(
            read_lines(&path, &index, 0..1),
            Err(ReadError::Changed)
        ));
        fs::write(&path, b"text\0binary").unwrap();
        assert!(super::index(&path, &AtomicBool::new(false)).is_err());
        assert!(super::index(&path, &AtomicBool::new(true)).is_err());
        fs::remove_file(path).unwrap();
    }
}
