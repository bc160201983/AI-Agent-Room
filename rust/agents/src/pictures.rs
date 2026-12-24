//! Pictures an agent opened. Mirrors `electron/providers/pictures.ts`.

use crate::types::{Image, Request, Role};
use agent_room_core::model::ProviderId;
use std::path::PathBuf;

/// They go with every later request of the same run, so only the newest ones are sent.
const MOST: usize = 8;
const MOST_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) const GONE: &str = "\n[This picture is no longer attached. Open it again if you need to see it.]";

/// Local and OpenRouter models often can't take pictures, and one would fail the whole request.
pub fn sees_pictures(provider: &ProviderId) -> bool {
    matches!(provider, ProviderId::Claude | ProviderId::ChatGpt | ProviderId::Gemini)
}

/// The pictures to send, newest first, each with the place of the tool result it came with.
pub(crate) fn opened(request: &Request) -> Vec<(usize, &Image)> {
    let mut left = MOST_BYTES;
    let mut shown = Vec::new();
    if !sees_pictures(&request.provider) {
        return shown;
    }
    for (at, turn) in request.messages.iter().enumerate().rev() {
        let Some(image) = turn.image.as_ref().filter(|_| turn.role == Role::Tool) else { continue };
        let Ok(about) = std::fs::metadata(&image.path) else { continue };
        if shown.len() >= MOST || about.len() > left {
            break;
        }
        left -= about.len();
        shown.push((at, image));
    }
    shown
}

/// Every picture of a request, the attached ones first, in the order Codex gets them.
pub(crate) fn all(request: &Request) -> Vec<&Image> {
    request.images.iter().chain(opened(request).into_iter().map(|(_, image)| image)).collect()
}

/// The folders a command-line agent needs to see them. They hold nothing else.
pub(crate) fn folders(request: &Request) -> Vec<String> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for folder in all(request).into_iter().filter_map(|image| image.path.parent()) {
        if !folders.iter().any(|known| known == folder) {
            folders.push(folder.to_owned());
        }
    }
    folders.into_iter().map(|folder| folder.display().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{build_args, build_prompt};
    use crate::types::Turn;
    use std::path::Path;

    #[test]
    fn sends_only_the_newest_and_gives_no_other_folder() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["own", "opened"] {
            std::fs::create_dir(dir.path().join(folder)).unwrap();
        }
        let image = |name: String| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            Image { path, mime: "image/png".into() }
        };
        let mut request = Request { images: vec![image("own/1.png".into())], messages: vec![Turn::user("Look")], read_only: true, ..Default::default() };
        request.messages.extend((0..11).map(|n| Turn { role: Role::Tool, content: format!("Picture {n}"), image: Some(image(format!("opened/{n}.png"))), ..Default::default() }));
        let prompt = build_prompt(&request, true);
        assert_eq!((prompt.matches("Open this copy").count(), prompt.matches("no longer attached").count()), (8, 3));
        assert!(prompt.find("no longer attached") < prompt.find("Open this copy"));
        let after = |args: &[String], flag: &str| args.windows(2).filter(|pair| pair[0] == flag).map(|pair| pair[1].clone()).collect::<Vec<_>>();
        let both = ["own", "opened"].map(|name| dir.path().join(name).display().to_string());
        assert_eq!(after(&build_args(&request, Path::new("claude.exe")), "--add-dir"), both);
        request.provider = ProviderId::Gemini;
        assert_eq!(after(&build_args(&request, Path::new("agy.exe")), "--add-dir"), both);
        // Codex gets the pictures themselves. The number in the text is their place.
        request.provider = ProviderId::ChatGpt;
        let given = after(&build_args(&request, Path::new("codex.exe")), "--image");
        assert_eq!(given.len(), 9);
        let place = given.iter().position(|path| path.ends_with("10.png")).unwrap() + 1;
        assert!(build_prompt(&request, true).contains(&format!("Picture 10\n[It is attached image {place}.]")));
        request.provider = ProviderId::Ollama;
        assert!(opened(&request).is_empty() && build_prompt(&request, true).matches("no longer attached").count() == 11);
    }
}
