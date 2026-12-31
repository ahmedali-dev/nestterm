//! Completion lookups away from the window's thread. A quick one is waited for,
//! so the menu never flickers; a slow one (a manual page, a network folder)
//! arrives later and wakes the window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::display::paths::{Entry, ShellInfo};

/// How long a key press may wait for its menu.
const PATIENCE: Duration = Duration::from_millis(5);

type Waker = Box<dyn Fn() + Send + Sync>;
static WAKER: OnceLock<Waker> = OnceLock::new();

/// Set once at start: tells the windows that something arrived.
pub fn on_arrival(waker: impl Fn() + Send + Sync + 'static) {
    _ = WAKER.set(Box::new(waker));
}

pub fn wake() {
    if let Some(waker) = WAKER.get() {
        waker();
    }
}

/// A lookup which took too long to wait for.
#[derive(Debug)]
pub struct Pending<T = Vec<Entry>> {
    receiver: Receiver<T>,
}

impl<T: Default> Pending<T> {
    /// What was found, once it is there; nothing when the lookup failed.
    pub fn poll(&self) -> Option<T> {
        match self.receiver.try_recv() {
            Ok(found) => Some(found),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(T::default()),
        }
    }
}

/// Look up what can complete `line`.
pub fn start(
    line: String,
    history: Vec<String>,
    cwd: Option<String>,
    shell: Arc<ShellInfo>,
) -> Result<Vec<Entry>, Pending> {
    let work =
        move || super::completion_candidates_in(&line, &history, cwd.as_deref(), &shell);
    away(work)
}

/// Do `work`, which may touch a slow disk, away from the window's thread.
pub fn away<T: Default + Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Pending<T>> {
    // Tests want the answer, whatever it takes.
    if cfg!(test) {
        return Ok(work());
    }
    wait(work, PATIENCE)
}

fn wait<T: Default + Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    patience: Duration,
) -> Result<T, Pending<T>> {
    let (send, receiver) = mpsc::channel();
    let late = Arc::new(AtomicBool::new(false));
    let is_late = late.clone();
    let spawned = std::thread::Builder::new().name("completion".into()).spawn(move || {
        let found = work();
        _ = send.send(found);
        if is_late.load(Ordering::SeqCst) {
            wake();
        }
    });
    if spawned.is_err() {
        return Ok(T::default());
    }
    match receiver.recv_timeout(patience) {
        Ok(found) => Ok(found),
        Err(RecvTimeoutError::Disconnected) => Ok(T::default()),
        Err(RecvTimeoutError::Timeout) => {
            late.store(true, Ordering::SeqCst);
            // It may have finished just before the flag was set.
            match receiver.try_recv() {
                Ok(found) => Ok(found),
                Err(_) => Err(Pending { receiver }),
            }
        },
    }
}

/// What a folder holds: names, whether each is a folder, and how many more.
pub type Listing = (Vec<(String, bool)>, usize);

/// The first entries of a folder. `None` until it was read, which wakes the
/// window when it is done.
pub fn folder(path: &std::path::Path, most: usize) -> Option<Arc<Listing>> {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Instant;
    type Kept = HashMap<PathBuf, (Instant, Option<Arc<Listing>>)>;
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

    let mut guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = guard.get_or_insert_with(HashMap::new);
    if let Some((when, listing)) = kept.get(path) {
        // Looked at again after a while, as files come and go.
        if when.elapsed() < Duration::from_secs(5) || listing.is_none() {
            return listing.clone();
        }
    }
    let old = kept.get(path).and_then(|(_, listing)| listing.clone());
    if kept.len() > 200 {
        kept.clear();
    }
    kept.insert(path.into(), (Instant::now(), old.clone()));
    drop(guard);

    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let listing = Arc::new(list_folder(&path, most));
        let mut guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert_with(HashMap::new).insert(path, (Instant::now(), Some(listing)));
        drop(guard);
        wake();
    });
    old
}

fn list_folder(path: &std::path::Path, most: usize) -> Listing {
    let Ok(entries) = std::fs::read_dir(path) else { return (Vec::new(), 0) };
    let mut found: Vec<(bool, String)> = entries
        .flatten()
        .take(5000)
        .map(|entry| {
            let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (!folder, entry.file_name().to_string_lossy().into_owned())
        })
        .filter(|(_, name)| !name.starts_with('.'))
        .collect();
    found.sort();
    let more = found.len().saturating_sub(most);
    found.truncate(most);
    (found.into_iter().map(|(file, name)| (name, !file)).collect(), more)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_summed_up() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        for name in ["a", "b", ".git"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let (names, more) = list_folder(dir.path(), 2);
        assert_eq!(names, [("src".to_string(), true), ("a".to_string(), false)]);
        assert_eq!(more, 1);
    }

    #[test]
    fn a_slow_lookup_does_not_hold_the_window() {
        let entry = || vec![("a".to_string(), "file", String::new())];
        assert_eq!(wait(entry, Duration::from_secs(5)).unwrap().len(), 1);

        let slow = move || {
            std::thread::sleep(Duration::from_millis(120));
            entry()
        };
        let began = std::time::Instant::now();
        let pending = wait(slow, Duration::from_millis(5)).unwrap_err();
        assert!(began.elapsed() < Duration::from_millis(100));
        assert!(pending.poll().is_none());
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(pending.poll().unwrap().len(), 1);
    }
}
