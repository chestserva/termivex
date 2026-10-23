//! Real-time sync for local tabs: watch the expanded folders and open files (never
//! recursively) and report changed paths, debounced.

use crate::error::{AppError, AppResult};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(150);

pub struct LocalWatcher {
    watcher: RecommendedWatcher,
    watched: Vec<PathBuf>,
}

impl LocalWatcher {
    pub fn new(on_change: impl Fn(Vec<String>) + Send + 'static) -> AppResult<Self> {
        let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                let _ = tx.send(event.paths);
            }
        })
        .map_err(|e| AppError::Files(format!("Could not start file watcher: {e}")))?;

        // Collect bursts (an editor save is several events) into one deduplicated report.
        // Ends when the watcher (and with it `tx`) is dropped.
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut paths: BTreeSet<String> = first
                    .into_iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                while let Ok(more) = rx.recv_timeout(DEBOUNCE) {
                    paths.extend(more.into_iter().map(|p| p.to_string_lossy().to_string()));
                }
                on_change(paths.into_iter().collect());
            }
        });

        Ok(Self {
            watcher,
            watched: Vec::new(),
        })
    }

    /// Replace the watched set. Paths that no longer exist are skipped silently.
    pub fn set_paths(&mut self, dirs: &[String], files: &[String]) -> AppResult<()> {
        for old in self.watched.drain(..) {
            let _ = self.watcher.unwatch(&old);
        }
        let wanted: BTreeSet<&String> = dirs.iter().chain(files.iter()).collect();
        for path in wanted {
            let path = PathBuf::from(path);
            if self
                .watcher
                .watch(&path, RecursiveMode::NonRecursive)
                .is_ok()
            {
                self.watched.push(path);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn watch_reports_new_file() {
        let dir = std::env::temp_dir().join(format!("terminux-watch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = mpsc::channel::<Vec<String>>();
        let mut watcher = LocalWatcher::new(move |paths| {
            let _ = tx.send(paths);
        })
        .unwrap();
        watcher
            .set_paths(&[dir.to_string_lossy().to_string()], &[])
            .unwrap();

        let new_file = dir.join("new.txt");
        std::fs::write(&new_file, "hi").unwrap();

        let expected = new_file.to_string_lossy().to_lowercase();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut seen = false;
        while std::time::Instant::now() < deadline && !seen {
            if let Ok(paths) = rx.recv_timeout(Duration::from_millis(200)) {
                seen = paths.iter().any(|p| p.to_lowercase() == expected);
            }
        }
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(seen, "no change event for {expected}");
    }
}
