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
    fn reads_the_desktops_answer() {
        assert_eq!(super::parse("'prefer-dark'\n"), Some(false));
        assert_eq!(super::parse("'default'"), Some(true));
        assert_eq!(super::parse(""), None);
    }
}
