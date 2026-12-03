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
