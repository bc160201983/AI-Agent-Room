//! Pictures that agents mention. They open when someone clicks them, and only from this computer's own folders.

use crate::glyphs as glyph;
use crate::icons::icon;
use crate::theme::*;
use crate::window::{RoomWindow, icon_button, pressable, tip};
use gpui_kit::*;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

const KINDS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];

/// Whether this names one picture file. A pattern such as `*.png` names none.
pub fn is_picture(name: &str) -> bool {
    let Some((before, kind)) = name.rsplit_once('.') else { return false };
    let file = before.rsplit(['/', '\\']).next().unwrap_or_default();
    // Only a full Windows path can have spaces here. Anything else with spaces is a command or a sentence.
    let spaced = name.contains(char::is_whitespace) && drive(name).is_none();
    !file.is_empty() && !spaced && KINDS.iter().any(|known| kind.eq_ignore_ascii_case(known)) && !name.contains(|c: char| c.is_control() || "*?<>|\"{}[]`".contains(c))
}

/// The part after `C:` in `C:/a` or `C:\a`.
pub fn drive(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(|c: char| c.is_ascii_alphabetic())?.strip_prefix(':')?;
    rest.starts_with(['/', '\\']).then_some(rest)
}

/// A path as the address of a link.
pub fn link_address(path: &str) -> String {
    let mut address = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'\\' => address.push('/'),
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b':' | b'.' | b'-' | b'_' | b'~' => address.push(char::from(byte)),
            _ => address += &format!("%{byte:02X}"),
        }
    }
    address
}

pub fn decoded(address: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(address.len());
    let mut rest = address.as_bytes();
    while let [first, after @ ..] = rest {
        let hex = |at: usize| after.get(at).and_then(|digit| char::from(*digit).to_digit(16));
        if let (b'%', Some(high), Some(low)) = (first, hex(0), hex(1)) {
            bytes.push((high * 16 + low) as u8);
            rest = &after[2..];
        } else {
            bytes.push(*first);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok()
}

/// The picture a link points to. An address on another computer is refused, because only asking for it would tell that
/// computer who is signed in here.
pub fn local_picture(address: &str, project: Option<&str>) -> Option<PathBuf> {
    let target = address.split('#').next()?;
    let target = match target.get(..5) {
        Some(scheme) if scheme.eq_ignore_ascii_case("file:") => {
            let rest = target[5..].strip_prefix("//").unwrap_or(&target[5..]);
            // Anything else after `file://` is another computer's name.
            rest.starts_with('/').then_some(rest)?
        }
        _ => target,
    };
    let path = decoded(target)?.replace('\\', "/");
    // `file:///C:/a.png` leaves a slash before the drive.
    let path = path.strip_prefix('/').filter(|rest| drive(rest).is_some()).unwrap_or(&path);
    if !is_picture(path) || path.starts_with("//") || (path.contains(':') && !drive(path).is_some_and(|rest| !rest.contains(':'))) {
        return None;
    }
    let whole = drive(path).is_some() || (cfg!(not(windows)) && path.starts_with('/'));
    let found = if whole { PathBuf::from(path) } else { Path::new(project?).join(path.trim_start_matches('/')) };
    // With the same slashes throughout.
    Some(found.components().collect())
}

/// Whether a file starts like a picture. The toolkit would draw anything else as SVG, which can point to other files.
fn pictured(start: &[u8]) -> bool {
    start.starts_with(b"\x89PNG") || start.starts_with(b"\xff\xd8\xff") || start.starts_with(b"GIF8") || start.starts_with(b"BM") || (start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP"))
}

/// The size of a picture on this PC, or why it can't be shown.
fn check(path: &Path) -> std::result::Result<String, String> {
    let gone = || format!("This picture isn’t on this PC, or it was moved: {}", path.display());
    let size = path.metadata().ok().filter(|file| file.is_file()).ok_or_else(gone)?.len();
    let mut start = Vec::new();
    File::open(path).and_then(|file| file.take(12).read_to_end(&mut start)).map_err(|error| format!("This picture can’t be read: {error}"))?;
    if pictured(&start) { Ok(file_size(size)) } else { Err(format!("This file isn’t a picture: {}", path.display())) }
}

/// A picture that is open over the window.
pub struct OpenPicture {
    path: PathBuf,
    size: String,
}

pub fn file_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

impl RoomWindow {
    /// Opens what a link in an answer points to.
    pub fn follow(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        let lower = address.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            return cx.open_url(address);
        }
        // What strangers write must not open a file of this computer.
        if self.github.open.is_some() {
            return self.tell("This link only works on github.com.".into(), cx);
        }
        if let Some(pc) = self.away() {
            return self.tell(format!("This file is on {pc}. Open it there."), cx);
        }
        let room = self.room();
        let Some(path) = local_picture(address, room.workspace_path.as_deref()) else {
            if decoded(address).is_some_and(|name| is_picture(&name)) {
                return self.say("This picture is on another computer, so it doesn’t open from here.".into(), cx);
            }
            return self.open_reference(address, window, cx);
        };
        self.show_picture(path, cx);
    }

    pub fn show_picture(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match check(&path) {
            Ok(size) => {
                self.picture = Some(OpenPicture { path, size });
                cx.notify();
            }
            Err(problem) => self.say(problem, cx),
        }
    }

    pub fn close_picture(&mut self, cx: &mut Context<Self>) {
        self.picture = None;
        cx.notify();
    }

    pub fn render_picture(&self, picture: &OpenPicture, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let path = picture.path.clone();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let full = path.display().to_string();
        let view = window.viewport_size();
        let words = |text: &'static str| move || div().p(px(40.)).text_color(c(MUTED)).child(text).into_any_element();
        let card = div()
            .id("picture")
            .role(Role::Dialog)
            .aria_label(name.clone())
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(420.))
            .max_w(view.width * 0.9)
            .max_h(view.height * 0.9)
            .overflow_hidden()
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(px(14.))
            .bg(c(CARD))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .pl(px(18.))
                    .pr(px(14.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(c(LINE))
                    .child(icon(glyph::IMAGE, 20.0, MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                            .child(div().id("picture-path").truncate().text_size(px(12.)).text_color(c(MUTED)).tooltip(tip(full.clone())).child(format!("{} · {full}", picture.size))),
                    )
                    .child({
                        let path = path.clone();
                        pressable("open-outside", "Open in your picture viewer").flex_none().h(px(32.)).px(px(12.)).flex().items_center().rounded(px(8.)).text_size(px(13.)).text_color(c(SOFT)).hover(|s| s.bg(c(HOVER)).text_color(c(TEXT))).child("Open in your picture viewer").on_click(move |_, _, cx| cx.open_with_system(&path))
                    })
                    .child(icon_button("close-picture", glyph::X, "Close · Esc").on_click(cx.listener(|this, _, _, cx| this.close_picture(cx)))),
            )
            // The cache belongs to this view, so a picture that changed on disk is read again the next time.
            .child(
                div().image_cache(retain_all("picture-cache")).flex().items_center().justify_center().p(px(18.)).child(
                    img(path)
                        .max_w(view.width * 0.9 - px(38.))
                        .max_h(view.height * 0.9 - px(98.))
                        .object_fit(ObjectFit::Contain)
                        .with_loading(words("Opening the picture…"))
                        .with_fallback(words("This picture can’t be shown here. It may be damaged or too large.")),
                ),
            );
        div()
            .id("picture-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x08080ac2))
            .on_click(cx.listener(|this, _, _, cx| this.close_picture(cx)))
            .child(card.on_click(|_, _, cx| cx.stop_propagation()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn knows_a_picture_by_its_name() {
        for name in ["a.png", "runs/x/shots/frame-0027.PNG", "C:\\my shots\\a.jpeg", "../b.webp", "ü.gif"] {
            assert!(is_picture(name), "{name}");
        }
        for name in [".png", "shots/.png", "*.png", "frame-{n}.png", "python a.py b.png", "a.png.exe", "a.svg", "a", "png", "a.png\n"] {
            assert!(!is_picture(name), "{name}");
        }
    }

    #[test]
    fn finds_the_picture_a_link_means() {
        let find = |address: &str| local_picture(address, Some("C:/work")).map(|path| path.to_string_lossy().replace('\\', "/"));
        assert_eq!(find("shots/a.png").as_deref(), Some("C:/work/shots/a.png"));
        assert_eq!(find("F:/x/a%20b.png").as_deref(), Some("F:/x/a b.png"));
        assert_eq!(find("F:%5Cx%5Ca.png").as_deref(), Some("F:/x/a.png"));
        assert_eq!(find("file:///F:/x/a.png#L3").as_deref(), Some("F:/x/a.png"));
        assert_eq!(find(&link_address("F:\\x (1)\\é 100%.png")).as_deref(), Some("F:/x (1)/é 100%.png"));
        assert_eq!(local_picture("a.png", None), None);
    }

    #[test]
    fn never_asks_another_computer_for_a_picture() {
        for address in ["//host/share/a.png", "\\\\host\\share\\a.png", "%5C%5Chost%5Ca.png", "file://host/share/a.png", "file:////host/a.png", "file:%2F%2Fhost/a.png", "///host/a.png", "//?/C:/a.png", "\\\\.\\pipe\\a.png", "smb://host/a.png", "C:/a:b.png", "ms-settings:a.png", "https://a.b/c.png"] {
            assert_eq!(local_picture(address, Some("C:/work")), None, "{address}");
        }
    }

    #[test]
    fn opens_only_what_is_a_picture_inside() {
        assert!([&b"\x89PNG\r\n\x1a\n...."[..], b"\xff\xd8\xff\xe0........", b"GIF89a......", b"RIFF\0\0\0\0WEBPVP8 ", b"BM.........."].iter().all(|start| pictured(start)));
        assert!(![&b"<svg xmlns="[..], b"MZ\x90\0", b"RIFF\0\0\0\0WAVE", b""].iter().any(|start| pictured(start)));
    }

    #[test]
    fn says_how_big_a_file_is() {
        assert_eq!([12, 2000, 3_500_000].map(file_size), ["12 B", "2 KB", "3.3 MB"]);
    }
}
