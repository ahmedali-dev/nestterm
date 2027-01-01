//! What was open when NestTerm was closed: folders and names of the tabs and,
//! only if chosen, their last output. Commands are never run again.
//!
//! Every window keeps a file of its own, locked while the window is open. The
//! next NestTerm to start takes the latest one which nobody holds.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::SystemTime;

use crate::display::history::{decode, encode};

const FIRST_LINE: &str = "nestterm session 1";
/// Most bytes a file is read to or written with.
const MOST_BYTES: usize = 1 << 20;
const MOST_TABS: usize = 50;
/// Blocks kept for a tab, and lines for each of them.
pub const BLOCKS: usize = 10;
const LINES: usize = 200;

/// What comes back after a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restore {
    Off,
    Tabs,
    Output,
}

impl Restore {
    pub const ALL: [(&'static str, Self); 3] =
        [("off", Self::Off), ("tabs", Self::Tabs), ("output", Self::Output)];

    pub fn name(self) -> &'static str {
        Self::ALL[self as usize].0
    }
}

/// 0 unread, otherwise one more than the place in `Restore::ALL`.
static MODE: AtomicU8 = AtomicU8::new(0);

pub fn mode() -> Restore {
    match MODE.load(Ordering::Relaxed) {
        0 => {
            let stored = (!cfg!(test)).then(|| alacritty_terminal::settings::load("restore"));
            let stored = stored.flatten();
            let found = Restore::ALL.iter().find(|(name, _)| Some(*name) == stored.as_deref());
            let mode = found.map_or(Restore::Tabs, |found| found.1);
            MODE.store(mode as u8 + 1, Ordering::Relaxed);
            mode
        },
        n => Restore::ALL[usize::from(n - 1)].1,
    }
}

pub fn set_mode(mode: Restore) {
    MODE.store(mode as u8 + 1, Ordering::Relaxed);
    if !cfg!(test) {
        if let Err(err) = alacritty_terminal::settings::save("restore", mode.name()) {
            log::warn!("Could not save the setting: {err}");
        }
    }
    if mode != Restore::Output {
        forget();
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Tab {
    pub folder: Option<String>,
    pub name: Option<String>,
    /// The last commands and what they printed.
    pub output: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Saved {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Saved {
    fn to_text(&self) -> String {
        let mut text = format!("{FIRST_LINE}\nactive\t{}\n", self.active);
        for tab in &self.tabs {
            text.push_str("tab\n");
            for (key, value) in [("folder", &tab.folder), ("name", &tab.name)] {
                if let Some(value) = value {
                    text.push_str(&format!("{key}\t{}\n", encode(value)));
                }
            }
            let line = format!("output\t{}\n", encode(&tab.output));
            if !tab.output.is_empty() && text.len() + line.len() < MOST_BYTES {
                text.push_str(&line);
            }
        }
        text
    }

    /// Whatever can be understood; `None` if that is nothing.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != FIRST_LINE {
            return None;
        }
        let mut saved = Self::default();
        for line in lines {
            let (key, value) = line.split_once('\t').unwrap_or((line, ""));
            let count = saved.tabs.len();
            match (key, saved.tabs.last_mut()) {
                ("active", _) => saved.active = value.parse().unwrap_or(0),
                ("tab", _) if count < MOST_TABS => saved.tabs.push(Tab::default()),
                ("tab", _) => break,
                ("folder", Some(tab)) => tab.folder = Some(decode(value)),
                ("name", Some(tab)) => tab.name = Some(decode(value)),
                ("output", Some(tab)) => tab.output = decode(value),
                _ => (),
            }
        }
        saved.active = saved.active.min(saved.tabs.len().checked_sub(1)?);
        Some(saved)
    }
}

/// One block as it is saved, without what looks secret.
pub fn block_text(command: &str, output: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    let skipped = lines.len().saturating_sub(LINES);
    let mut text = format!("❯ {}\n", command.trim_end());
    if skipped > 0 {
        text.push_str(&format!("⋯ {skipped} lines left out\n"));
    }
    for line in &lines[skipped..] {
        text.push_str(line);
        text.push('\n');
    }
    crate::display::secrets::mask(&text)
}

/// What the terminal is fed to show saved output: dim, below a line which says
/// what it is. Nothing in the file can act on the terminal.
pub fn replay(output: &str, when: &str) -> String {
    let mut text = format!("\x1b[2m── Previous session · closed {when} ──\r\n");
    for line in output.lines() {
        text.extend(line.chars().filter(|c| !c.is_control()));
        text.push_str("\r\n");
    }
    text.push_str("\x1b[0m\r\n");
    text
}

/// Open a session file and hold it; `None` while another window does.
fn hold(path: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    // Windows refuses a second opening by itself.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    let file = options.open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor belongs to `file`, which is open.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return None;
        }
    }
    Some(file)
}

fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    alacritty_terminal::settings::directory().map(|dir| dir.join("sessions"))
}

/// Session files, the latest first.
fn files(dir: &Path) -> Vec<(SystemTime, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ending| ending == "session"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files
}

/// Delete what closed windows have left. Open ones keep only their tabs' names
/// and folders in theirs.
pub fn forget() {
    if let Some(dir) = folder() {
        forget_in(&dir);
    }
}

fn forget_in(dir: &Path) {
    for (_, path) in files(dir) {
        if hold(&path).is_some() {
            _ = fs::remove_file(path);
        }
    }
}

/// Take the session closed last, and when that was. Older ones are dropped.
pub fn take() -> Option<(Saved, SystemTime)> {
    if mode() == Restore::Off {
        return None;
    }
    take_in(&folder()?)
}

fn take_in(dir: &Path) -> Option<(Saved, SystemTime)> {
    let mut taken = None;
    for (when, path) in files(dir) {
        let Some(mut file) = hold(&path) else { continue };
        if taken.is_none() {
            let mut bytes = Vec::new();
            let read = Read::by_ref(&mut file).take(MOST_BYTES as u64 + 1024).read_to_end(&mut bytes);
            if read.is_ok() {
                taken = Saved::parse(&String::from_utf8_lossy(&bytes)).map(|saved| (saved, when));
            }
        }
        _ = fs::remove_file(path);
    }
    taken
}

/// The file of an open window, written away from the window's thread.
#[derive(Debug)]
pub struct Keeper {
    sender: Option<Sender<String>>,
    writer: Option<JoinHandle<()>>,
    last: Saved,
}

impl Keeper {
    pub fn new(window: u64) -> Option<Self> {
        Self::new_in(&folder()?, window)
    }

    fn new_in(dir: &Path, window: u64) -> Option<Self> {
        let path = dir.join(format!("{}-{window}.session", std::process::id()));
        let dir = dir.to_path_buf();
        let (sender, texts) = mpsc::channel::<String>();
        let work = move || {
            if let Err(err) = make_private(&dir) {
                log::warn!("Could not keep the session: {err}");
                return;
            }
            let Some(mut file) = hold(&path) else { return };
            for text in texts {
                let written = file
                    .set_len(0)
                    .and_then(|()| file.rewind())
                    .and_then(|()| file.write_all(text.as_bytes()));
                if let Err(err) = written {
                    log::warn!("Could not keep the session: {err}");
                }
            }
        };
        let writer = std::thread::Builder::new().name("session".into()).spawn(work).ok()?;
        Some(Self { sender: Some(sender), writer: Some(writer), last: Saved::default() })
    }

    /// Write `saved` if it is anything new.
    pub fn save(&mut self, saved: Saved) {
        if saved != self.last {
            if let Some(sender) = &self.sender {
                _ = sender.send(saved.to_text());
            }
            self.last = saved;
        }
    }
}

impl Drop for Keeper {
    /// Everything is on disk, and the file free, once this returns.
    fn drop(&mut self) {
        self.sender = None;
        if let Some(writer) = self.writer.take() {
            _ = writer.join();
        }
    }
}

fn make_private(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Saved {
        let tab = |folder: &str| Tab { folder: Some(folder.into()), ..Tab::default() };
        let named = Tab {
            name: Some("build".into()),
            output: "❯ ls\na\\b\n".into(),
            ..tab("/tmp/a\nb")
        };
        Saved { tabs: vec![tab("/a"), named], active: 1 }
    }

    #[test]
    fn comes_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let mut keeper = Keeper::new_in(dir.path(), 1).unwrap();
        keeper.save(saved());
        // Nobody else gets the session of an open window.
        let begin = std::time::Instant::now();
        while files(dir.path()).is_empty() && begin.elapsed().as_secs() < 5 {
            std::thread::yield_now();
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(take_in(dir.path()).is_none());
        drop(keeper);
        #[cfg(unix)]
        for path in [dir.path().to_path_buf(), files(dir.path())[0].1.clone()] {
            let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(path).unwrap().permissions());
            assert_eq!(mode & 0o077, 0);
        }
        assert_eq!(take_in(dir.path()).unwrap().0, saved());
        // It comes back once.
        assert!(take_in(dir.path()).is_none());
    }

    #[test]
    fn damaged_files_do_no_harm() {
        let dir = tempfile::tempdir().unwrap();
        let text = saved().to_text();
        for end in 0..text.len() {
            _ = Saved::parse(&String::from_utf8_lossy(&text.as_bytes()[..end]));
        }
        for bad in ["", "x", FIRST_LINE, "nestterm session 1\nactive\t99\nname\tx\n"] {
            assert_eq!(Saved::parse(bad), None);
        }
        let odd = Saved::parse("nestterm session 1\nactive\t99\ntab\nfolder\n??\n").unwrap();
        assert_eq!((odd.active, odd.tabs.len()), (0, 1));
        fs::write(dir.path().join("1.session"), [0xff, 0, 0x1b, 7]).unwrap();
        assert!(take_in(dir.path()).is_none());
        forget_in(dir.path());
    }

    #[test]
    fn saved_output_cannot_act() {
        let text = replay("a\x1b]52;c;x\x07b\x1b[31m\n", "now");
        assert!(text.contains("a]52;c;xb[31m\r\n"));
        let block = block_text("login --password hunter22", &"x\n".repeat(300));
        assert!(block.starts_with("❯ login --password ••••••\n⋯ 100 lines left out\nx\n"));
    }
}
