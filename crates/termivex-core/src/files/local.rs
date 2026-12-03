use super::{
    DeleteOutcome, ERR_EXISTS, ERR_TOO_LARGE, FileContent, FileEntry, FileStat, FsBackend,
    MAX_EDITABLE_BYTES, decode_text, encode_text, files_err, is_stale, system_time_ms,
};
use crate::error::{AppError, AppResult};
use async_trait::async_trait;
use std::io::{ErrorKind, Write};
use std::path::Path;

pub struct LocalFs {
    pub use_recycle_bin: bool,
}

fn is_wsl_path(path: &str) -> bool {
    super::wsl::unc_to_linux(path).is_some()
}

pub fn rename_would_overwrite(from: &str, to: &str, to_exists: bool) -> bool {
    if !to_exists {
        return false;
    }
    let case_only_change = from.to_lowercase() == to.to_lowercase();
    !(cfg!(windows) && case_only_change && !is_wsl_path(to))
}

pub fn can_recycle(path: &str) -> bool {
    !path.starts_with(r"\\")
}

fn exists_err(path: &str) -> AppError {
    files_err(ERR_EXISTS, format!("'{path}' already exists"))
}

fn stat_path(path: &str) -> AppResult<FileStat> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(FileStat {
            path: path.to_string(),
            exists: true,
            is_dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            mtime_ms: meta.modified().ok().and_then(system_time_ms),
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(FileStat {
            path: path.to_string(),
            exists: false,
            is_dir: false,
            size: 0,
            mtime_ms: None,
        }),
        Err(e) => Err(e.into()),
    }
}

#[async_trait]
impl FsBackend for LocalFs {
    async fn list_dir(&self, path: &str) -> AppResult<Vec<FileEntry>> {
        let mut entries = Vec::new();
        for item in std::fs::read_dir(path)?.flatten() {
            let Ok(file_type) = item.file_type() else {
                continue;
            };
            let full = item.path();
            let is_symlink = file_type.is_symlink();
            let meta = std::fs::metadata(&full).or_else(|_| item.metadata());
            let (is_dir, size, mtime_ms) = match meta {
                Ok(m) => (
                    m.is_dir(),
                    if m.is_dir() { 0 } else { m.len() },
                    m.modified().ok().and_then(system_time_ms),
                ),
                Err(_) => (false, 0, None),
            };
            entries.push(FileEntry {
                name: item.file_name().to_string_lossy().to_string(),
                path: full.to_string_lossy().to_string(),
                is_dir,
                is_symlink,
                size,
                mtime_ms,
            });
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(entries)
    }

    async fn read_text(&self, path: &str) -> AppResult<FileContent> {
        let meta = std::fs::metadata(path)?;
        if meta.len() > MAX_EDITABLE_BYTES {
            return Err(files_err(
                ERR_TOO_LARGE,
                format!(
                    "File is {} bytes; the editor opens files up to 5 MB",
                    meta.len()
                ),
            ));
        }
        let bytes = std::fs::read(path)?;
        let (text, line_ending) = decode_text(&bytes)?;
        Ok(FileContent {
            text,
            line_ending: line_ending.to_string(),
            size: meta.len(),
            mtime_ms: meta.modified().ok().and_then(system_time_ms),
        })
    }

    async fn write_text(
        &self,
        path: &str,
        text: &str,
        line_ending: &str,
        expected_mtime_ms: Option<i64>,
    ) -> AppResult<FileStat> {
        let current = stat_path(path)?;
        if is_stale(expected_mtime_ms, current.mtime_ms) {
            return Err(files_err(
                super::ERR_CONFLICT,
                format!("'{path}' changed on disk since it was opened"),
            ));
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        file.write_all(&encode_text(text, line_ending))?;
        file.flush()?;
        drop(file);
        stat_path(path)
    }

    async fn create_file(&self, path: &str) -> AppResult<()> {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(exists_err(path)),
            Err(e) => Err(e.into()),
        }
    }

    async fn create_dir(&self, path: &str) -> AppResult<()> {
        match std::fs::create_dir(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(exists_err(path)),
            Err(e) => Err(e.into()),
        }
    }

    async fn rename(&self, from: &str, to: &str) -> AppResult<()> {
        if rename_would_overwrite(from, to, Path::new(to).exists()) {
            return Err(exists_err(to));
        }
        std::fs::rename(from, to)?;
        Ok(())
    }

    async fn delete(&self, path: &str, is_dir: bool) -> AppResult<DeleteOutcome> {
        if self.use_recycle_bin && can_recycle(path) {
            trash::delete(path).map_err(|e| {
                AppError::Files(format!("Could not move '{path}' to the Recycle Bin: {e}"))
            })?;
            return Ok(DeleteOutcome { recycled: true });
        }
        if is_dir {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
        Ok(DeleteOutcome { recycled: false })
    }

    async fn stat(&self, path: &str) -> AppResult<FileStat> {
        stat_path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{FsBackend, MAX_EDITABLE_BYTES};
    use std::path::{Path, PathBuf};
    use uuid::Uuid;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("termivex-files-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn p(path: &Path) -> String {
        path.to_string_lossy().to_string()
    }

    fn err_string<T: std::fmt::Debug>(r: crate::error::AppResult<T>) -> String {
        r.expect_err("expected an error").to_string()
    }

    #[tokio::test]
    async fn crud_roundtrip_with_spaces_and_unicode() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let dir = root.join("My Projects");
        let file = dir.join("café.ts");

        fs.create_dir(&p(&dir)).await.unwrap();
        fs.create_file(&p(&file)).await.unwrap();
        fs.write_text(&p(&file), "a\nb", "lf", None).await.unwrap();
        assert_eq!(fs.read_text(&p(&file)).await.unwrap().text, "a\nb");

        let renamed = dir.join("kopi.ts");
        fs.rename(&p(&file), &p(&renamed)).await.unwrap();
        let entries = fs.list_dir(&p(&dir)).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "kopi.ts");

        let outcome = fs.delete(&p(&renamed), false).await.unwrap();
        assert!(!outcome.recycled);
        assert!(!fs.stat(&p(&renamed)).await.unwrap().exists);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn crlf_and_conflict_and_limits() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let file = root.join("w.txt");
        std::fs::write(&file, "x\r\ny\r\n").unwrap();
        let content = fs.read_text(&p(&file)).await.unwrap();
        assert_eq!(content.text, "x\ny\n");
        assert_eq!(content.line_ending, "crlf");

        let bin = root.join("x.bin");
        std::fs::write(&bin, [b'a', 0u8, b'b']).unwrap();
        assert!(err_string(fs.read_text(&p(&bin)).await).starts_with("BINARY"));

        let big = root.join("big.txt");
        std::fs::write(&big, vec![b'a'; (MAX_EDITABLE_BYTES + 1) as usize]).unwrap();
        assert!(err_string(fs.read_text(&p(&big)).await).starts_with("TOO_LARGE"));
        let _ = std::fs::remove_dir_all(root);
    }
}
