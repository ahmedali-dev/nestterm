//! Whether the system is in light or dark mode, for desktops which do not tell
//! their windows. Asked when a window is focused, and only while the theme is
//! set to follow the system.

use winit::event_loop::EventLoopProxy;

use crate::event::Event;

/// Ask in the background; the answer arrives as an event.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn ask(proxy: &EventLoopProxy<Event>) {
    use crate::event::EventType;
    if !crate::display::learn::FOLLOW_SYSTEM.get() {
        return;
    }
    let proxy = proxy.clone();
    std::thread::spawn(move || {
        if let Some(light) = gnome() {
            _ = proxy.send_event(Event::new(EventType::SystemTheme(light), None));
        }
    });
}

/// macOS and Windows report changes themselves.
#[cfg(any(not(unix), target_os = "macos"))]
pub fn ask(_proxy: &EventLoopProxy<Event>) {}

/// Open a file with the program the desktop has for it.
pub fn open(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let (program, first): (_, &[&str]) = ("open", &["-t"]);
    #[cfg(windows)]
    let (program, first): (_, &[&str]) = ("notepad", &[]);
    #[cfg(not(any(windows, target_os = "macos")))]
    let (program, first): (_, &[&str]) = ("xdg-open", &[]);
    let mut command = std::process::Command::new(program);
    command.args(first).arg(path);
    run(command);
}

/// Tell the desktop that a command has finished. Only Linux has a way to do so
/// without a helper; elsewhere the window asks for attention.
pub fn notify(title: &str, body: &str) {
    if cfg!(any(windows, target_os = "macos", test)) {
        return;
    }
    let mut command = std::process::Command::new("notify-send");
    command.args(["--app-name=NestTerm", "--", title, &plain(body)]);
    run(command);
}

/// Text without meaning to the desktop's markup.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Run without waiting for it here.
fn run(mut command: std::process::Command) {
    use std::process::Stdio;
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    std::thread::spawn(move || {
        if let Err(err) = command.status() {
            log::warn!("Could not run {:?}: {err}", command.get_program());
        }
    });
}

/// The setting GNOME and the desktops which follow it share.
#[cfg(all(unix, not(target_os = "macos")))]
fn gnome() -> Option<bool> {
    let output = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    parse(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn parse(answer: &str) -> Option<bool> {
    match answer.trim().trim_matches('\'') {
        "prefer-dark" => Some(false),
        "prefer-light" | "default" => Some(true),
        _ => None,
    }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    #[test]
    fn commands_are_not_markup() {
        assert_eq!(super::plain("a <b> && c"), "a &lt;b&gt; &amp;&amp; c");
    }

    #[test]
    fn reads_the_desktops_answer() {
        assert_eq!(super::parse("'prefer-dark'\n"), Some(false));
        assert_eq!(super::parse("'default'"), Some(true));
        assert_eq!(super::parse(""), None);
    }
}
