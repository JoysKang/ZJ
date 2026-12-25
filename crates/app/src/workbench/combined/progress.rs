//! A preview is not a Git-index checkpoint. Only the disk side of a complete,
//! current patch can establish a disk checkpoint without reopening the file.
use super::*;
use crate::session::review_progress::ReviewCheckpoint;
use std::{os::unix::fs::MetadataExt, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct DiskTag {
    stamp: files::FileStamp,
    changed: (i64, i64),
}

impl DiskTag {
    // Bracket Git's read and the explicit fingerprint read. Include ctime so
    // restoring the old mtime after a same-length write doesn't validate it.
    pub(super) fn read(path: &Path) -> Option<Self> {
        let m = std::fs::symlink_metadata(path).ok()?;
        (m.is_file() && m.len() <= files::MAX_FILE_BYTES as u64).then(|| Self {
            stamp: files::FileStamp::of(&m),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }

    fn capture(self, root: &Path, relative: &Path) -> Result<ReviewCheckpoint, String> {
        let path = root.join(relative);
        let changed = "磁盘文件已变化，请刷新后重新审阅";
        if Self::read(&path) != Some(self) {
            return Err(changed.into());
        }
        let record = ReviewCheckpoint::capture(root, &path, None).map_err(|e| e.to_string())?;
        if record.repo != root || record.path != relative || Self::read(&path) != Some(self) {
            return Err(changed.into());
        }
        Ok(record)
    }
}

impl Workbench {
    fn dirty_review_path(&self, path: &Path) -> bool {
        self.documents
            .iter()
            .any(|doc| doc.path == path && (doc.dirty || doc.deleted))
    }

    pub(super) fn toggle_reviewed(
        &mut self,
        i: usize,
        advance: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Pane::Combined {
            return;
        }
        let Some(r) = &self.combined else { return };
        let Some(s) = r.sections.get(i) else { return };
        let path = r.repo.worktree.join(&s.key.path);
        if r.mark.is_some() {
            return;
        }
        if s.reviewed {
            self.clear_review_path(&path, window, cx);
            return;
        }
        let cached = r.cache.get(&i).filter(|c| c.fresh);
        let reason = if s.key.staged {
            Some("暂存区不是磁盘版本，请审阅未暂存段或打开原文件标记已读")
        } else if s.key.conflict || s.deleted {
            Some("冲突或已删除的文件无法标记为已阅")
        } else if self.dirty_review_path(&path) {
            Some("文件有未保存的编辑，请先核对原文件")
        } else if cached.is_none() || s.collapsed || r.current_index() != Some(i) {
            Some("已定位文件，请阅读差异后再标记")
        } else if cached
            .is_some_and(|c| c.body.note.is_some() || c.body.lines.is_empty() || c.disk.is_none())
        {
            Some("无法校验完整变更，请打开原文件核对后标记已读")
        } else {
            None
        };
        if let Some(reason) = reason {
            if let Some(r) = &mut self.combined {
                r.jump(i);
            }
            self.message = reason.into();
            cx.notify();
            return;
        }
        let Some(tag) = cached.and_then(|c| c.disk) else {
            return;
        };
        let token = r.cancel.clone();
        let root = r.repo.worktree.clone();
        let relative = s.key.path.clone();
        let job = cx.background_spawn(async move { tag.capture(&root, &relative) });
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(r) = &mut this.combined else { return };
                if !Arc::ptr_eq(&r.cancel, &token) {
                    return;
                }
                r.mark = None;
                cx.notify();
                if this.active != Pane::Combined
                    || r.sections[i].reviewed
                    || !r
                        .cache
                        .get(&i)
                        .is_some_and(|c| c.fresh && c.disk == Some(tag))
                {
                    return;
                }
                let advance = advance && r.current_index() == Some(i) && r.focus.is_focused(window);
                if this.dirty_review_path(&path) {
                    this.message = "文件有未保存的编辑，未标记已读".into();
                    return;
                }
                match result {
                    Ok(record) => {
                        this.store_reviewed(record, window, cx);
                        if advance {
                            this.step_review(Some(i), true, true, window, cx);
                        }
                    }
                    Err(e) => this.message = format!("未能标记已阅：{e}"),
                }
            });
        });
        self.combined.as_mut().unwrap().mark = Some(task);
        cx.notify();
    }
}
