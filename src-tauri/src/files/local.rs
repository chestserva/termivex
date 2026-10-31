//! Local disk backend. Also serves WSL through `\\wsl.localhost\<distro>\...` paths
//! (with `use_recycle_bin: false`, since the Recycle Bin doesn't cover that share).

use super::{
    decode_text, encode_text, files_err, is_stale, system_time_ms, DeleteOutcome, FileContent,
    FileEntry, FileStat, FsBackend, ERR_EXISTS, ERR_TOO_LARGE, MAX_EDITABLE_BYTES,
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

/// Would renaming `from` -> `to` clobber another file? Windows drives are case-insensitive,
/// so "a.txt" -> "A.txt" is the same file; on WSL (Linux) it is a different one.
pub fn rename_would_overwrite(from: &str, to: &str, to_exists: bool) -> bool {
    if !to_exists {
        return false;
    }
    let case_only_change = from.to_lowercase() == to.to_lowercase();
    !(cfg!(windows) && case_only_change && !is_wsl_path(to))
}

/// The Recycle Bin only covers local drives; UNC paths (network shares,
/// `\\wsl.localhost`) are deleted permanently.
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
            // Follow symlinks for is_dir/size so linked folders can be expanded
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
        // Update the file itself (like VS Code): replacing it with a new file would drop
        // the Linux mode bits on WSL (+x), break symlinks/hard links, lose ACLs, and fail
        // on files another process holds open.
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
        let dir = std::env::temp_dir().join(format!("terminux-files-{}", Uuid::new_v4()));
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
    async fn create_and_rename_refuse_to_overwrite() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        std::fs::write(&a, "A").unwrap();
        std::fs::write(&b, "B").unwrap();

        assert!(err_string(fs.create_file(&p(&a)).await).starts_with("EXISTS"));
        assert!(err_string(fs.create_dir(&p(&a)).await).starts_with("EXISTS"));
        assert!(err_string(fs.rename(&p(&a), &p(&b)).await).starts_with("EXISTS"));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "B");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn crlf_is_preserved() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let file = root.join("w.txt");
        std::fs::write(&file, "x\r\ny\r\n").unwrap();

        let content = fs.read_text(&p(&file)).await.unwrap();
        assert_eq!(content.text, "x\ny\n");
        assert_eq!(content.line_ending, "crlf");

        fs.write_text(&p(&file), "x\ny\nz", "crlf", content.mtime_ms)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"x\r\ny\r\nz");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn stale_write_is_a_conflict() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let file = root.join("c.txt");
        std::fs::write(&file, "original").unwrap();
        let old_mtime = fs.read_text(&p(&file)).await.unwrap().mtime_ms;

        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&file, "changed by claude").unwrap();

        let err = err_string(fs.write_text(&p(&file), "mine", "lf", old_mtime).await);
        assert!(err.starts_with("CONFLICT"), "got: {err}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "changed by claude");

        fs.write_text(&p(&file), "mine", "lf", None).await.unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Final review #3: saving must update the file itself, not swap in a new one.
    #[tokio::test]
    async fn save_updates_the_file_in_place() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let file = root.join("a.txt");
        let link = root.join("b.txt");
        std::fs::write(&file, "old").unwrap();
        std::fs::hard_link(&file, &link).unwrap();

        fs.write_text(&p(&file), "new", "lf", None).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(&link).unwrap(),
            "new",
            "hard link still shares the data"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "no temp files left behind");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Final review #3: a WSL save keeps the executable bit.
    #[tokio::test]
    #[ignore = "needs WSL installed"]
    async fn wsl_save_keeps_the_file_mode() {
        let linux = format!("/tmp/tx-mode-{}.sh", Uuid::new_v4());
        let run = |cmd: String| {
            std::process::Command::new("wsl.exe")
                .args(["-e", "sh", "-c", &cmd])
                .output()
                .unwrap()
        };
        run(format!("printf 'echo hi' > {linux} && chmod 755 {linux}"));
        let unc = crate::files::wsl::linux_to_unc("Ubuntu-24.04", &linux);
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        fs.write_text(&unc, "echo hello", "lf", None).await.unwrap();
        let mode = String::from_utf8_lossy(&run(format!("stat -c %a {linux}")).stdout)
            .trim()
            .to_string();
        run(format!("rm -f {linux}"));
        assert_eq!(mode, "755");
    }

    /// Final review #14: a case-only rename is harmless on Windows (same file) but on WSL
    /// `readme.md` and `README.md` are two files — renaming onto it must be refused.
    #[cfg(windows)]
    #[test]
    fn case_only_rename_is_allowed_only_on_case_insensitive_paths() {
        assert!(!rename_would_overwrite(
            r"C:\p\readme.md",
            r"C:\p\README.md",
            true
        ));
        assert!(rename_would_overwrite(
            r"\\wsl.localhost\Ubuntu-24.04\p\readme.md",
            r"\\wsl.localhost\Ubuntu-24.04\p\README.md",
            true
        ));
        assert!(rename_would_overwrite(r"C:\p\a.md", r"C:\p\b.md", true));
        assert!(!rename_would_overwrite(r"C:\p\a.md", r"C:\p\b.md", false));
    }

    /// On Linux `readme.md` and `README.md` are two different files.
    #[cfg(not(windows))]
    #[test]
    fn case_only_rename_cannot_overwrite_on_linux() {
        assert!(rename_would_overwrite("/p/readme.md", "/p/README.md", true));
        assert!(!rename_would_overwrite("/p/readme.md", "/p/README.md", false));
    }

    /// Final review #17: network shares (and \\wsl.localhost) have no Recycle Bin.
    #[test]
    fn recycle_bin_only_for_local_drives() {
        assert!(can_recycle(r"C:\Users\dev\a.txt"));
        assert!(can_recycle(r"D:\terminux\src"));
        assert!(!can_recycle(r"\\server\share\a.txt"));
        assert!(!can_recycle(r"\\wsl.localhost\Ubuntu-24.04\home\dev\a.txt"));
    }

    #[tokio::test]
    async fn binary_and_large_files_are_refused() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let bin = root.join("x.bin");
        std::fs::write(&bin, [b'a', 0u8, b'b']).unwrap();
        assert!(err_string(fs.read_text(&p(&bin)).await).starts_with("BINARY"));

        let big = root.join("big.txt");
        std::fs::write(&big, vec![b'a'; (MAX_EDITABLE_BYTES + 1) as usize]).unwrap();
        assert!(err_string(fs.read_text(&p(&big)).await).starts_with("TOO_LARGE"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn list_dir_is_one_level() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        std::fs::create_dir_all(root.join("a").join("b")).unwrap();
        std::fs::write(root.join("a").join("b").join("c.txt"), "deep").unwrap();

        let entries = fs.list_dir(&p(&root.join("a"))).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "b");
        assert!(entries[0].is_dir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn missing_path_stat() {
        let root = temp_dir();
        let fs = LocalFs {
            use_recycle_bin: false,
        };
        let stat = fs.stat(&p(&root.join("nope.txt"))).await.unwrap();
        assert!(!stat.exists);
        let _ = std::fs::remove_dir_all(root);
    }
}
