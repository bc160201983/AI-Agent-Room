//! AI Agent Room's desktop app, in Rust. The window is drawn by the program itself: there is no web page and no
//! browser engine in it. It runs rooms and workstreams with the agents installed on this computer.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod archive;
mod browse;
mod changes;
mod composer;
mod console;
mod council;
mod dock;
mod drafts;
mod editor;
mod figures;
mod find;
mod fit;
mod format;
mod frame;
mod general;
mod github;
mod glyphs;
mod guide;
mod icons;
mod inspector;
mod live;
mod manage;
mod menu;
mod news;
mod opening;
mod palette;
mod pictures;
#[cfg(feature = "driver")]
mod played;
mod remote;
mod rules;
mod settings;
mod setup;
mod sidebar;
mod suggest;
mod task_view;
mod tasks;
mod text;
mod theme;
mod timeline;
mod topbar;
mod tray;
mod usage;
mod window;
mod work;

use agent_room_engine::github::Program;
use agent_room_engine::{Brain, Connected};
use gpui_kit::*;
use std::env;
use std::path::PathBuf;
use std::sync::Arc;

/// A shortcut with Cmd on a Mac and Ctrl on other systems.
macro_rules! shortcut {
    ($key:literal) => {
        if MAC { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}

/// Opens a room by its place in the list.
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = rooms, no_json)]
pub struct OpenRoom(pub usize);

gpui_kit::actions!(rooms, [ToggleSidebar, ToggleInspector, ClosePicture, NewRoom, NewStream, PreviousRoom, NextRoom, OpenSettings, OpenPalette, OpenShortcuts, FindInChat, QuoteSelection, SaveFile]);

const START: Size<Pixels> = size(px(1480.), px(940.));
const MAC: bool = cfg!(target_os = "macos");
const PLACES: [&str; 9] = [shortcut!("1"), shortcut!("2"), shortcut!("3"), shortcut!("4"), shortcut!("5"), shortcut!("6"), shortcut!("7"), shortcut!("8"), shortcut!("9")];

/// A test looks at a window that is never shown, so nobody's work is covered and no click of theirs lands in it.
/// It doesn't make sounds or system alerts either.
pub fn watched() -> bool {
    cfg!(feature = "driver") && env::var_os("GPUI_KIT_DRIVER").is_some()
}

/// How a shortcut is written on this system.
pub fn keys(key: &str) -> String {
    with_keys(&format!("Ctrl {key}"), MAC)
}

/// A text that names shortcuts, with the key that this system has.
pub fn here(text: &str) -> String {
    with_keys(text, MAC)
}

fn with_keys(text: &str, mac: bool) -> String {
    if mac { text.replace("Ctrl", "Cmd") } else { text.to_owned() }
}

/// Where Electron keeps an app's data on each system.
fn app_data() -> PathBuf {
    let home = || env::home_dir().unwrap_or_default();
    if cfg!(windows) {
        env::var_os("APPDATA").map_or_else(|| home().join("AppData").join("Roaming"), PathBuf::from)
    } else if MAC {
        home().join("Library/Application Support")
    } else {
        env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from)
    }
}

/// The agents. A test can ask for stand-ins that only play their part, so that nothing real is used.
fn brain() -> Arc<dyn Brain> {
    #[cfg(feature = "driver")]
    if env::args_os().any(|arg| arg == "--stand-ins") {
        return Arc::new(played::Played::default());
    }
    Arc::new(Connected::default())
}

/// The program that talks to GitHub. Another folder, such as a copy for a test, gets only the one it is told to use.
pub fn github_program() -> Program {
    if env::args_os().any(|arg| arg == "--data") { Program::Only(env::var_os("AGENT_ROOM_GH").map(PathBuf::from)) } else { Program::Installed }
}

fn main() {
    // Another folder to show, such as a copy: agent-room --data <folder>
    let mut args = env::args_os().skip(1);
    let chosen = args.find(|arg| arg == "--data").and_then(|_| args.next()).map(PathBuf::from);
    let folder = chosen.unwrap_or_else(|| app_data().join("ai-agent-room"));
    // It may still run without its window.
    if tray::wake(&folder) {
        return;
    }
    gpui_kit::application().with_assets(icons::Assets).run(move |cx| {
        gpui_kit::init(cx);
        theme::init(fit::saved_look(&folder), cx);
        // Cmd on a Mac, Ctrl on other systems.
        cx.bind_keys([
            KeyBinding::new(shortcut!("b"), ToggleSidebar, None),
            KeyBinding::new(shortcut!("n"), NewRoom, None),
            KeyBinding::new(shortcut!("shift-n"), NewStream, None),
            KeyBinding::new(shortcut!(","), OpenSettings, None),
            KeyBinding::new(shortcut!("k"), OpenPalette, None),
            KeyBinding::new(shortcut!("shift-p"), OpenPalette, None),
            KeyBinding::new(shortcut!("/"), OpenShortcuts, None),
            KeyBinding::new(shortcut!("f"), FindInChat, None),
            KeyBinding::new(shortcut!("l"), QuoteSelection, None),
            KeyBinding::new(shortcut!("j"), ToggleInspector, None),
            KeyBinding::new(shortcut!("pageup"), PreviousRoom, None),
            KeyBinding::new(shortcut!("pagedown"), NextRoom, None),
            KeyBinding::new(shortcut!("s"), SaveFile, None),
            KeyBinding::new("escape", ClosePicture, None),
        ]);
        cx.bind_keys(PLACES.into_iter().enumerate().map(|(at, keys)| KeyBinding::new(keys, OpenRoom(at), None)));
        cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach();
        let watched = watched();
        let options = WindowOptions {
            focus: !watched,
            show: !watched,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, START, cx))),
            window_min_size: Some(size(px(600.), px(440.))),
            // On Linux the desktop finds the app's name and icon by this.
            app_id: Some("ai-agent-room-rust".into()),
            titlebar: Some(TitlebarOptions { title: Some("AI Agent Room".into()), appears_transparent: frame::OWN, ..Default::default() }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| window::RoomWindow::new(folder, brain(), window, cx))).detach_and_log_err(cx);
        if !watched {
            cx.activate(true);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::with_keys;

    #[test]
    fn names_the_key_this_system_has() {
        let text = "Press Ctrl + K, or Ctrl + / for all";
        assert_eq!([with_keys(text, true), with_keys(text, false)], ["Press Cmd + K, or Cmd + / for all", text]);
    }
}
