//! What agents may see of a project. Mirrors `electron/services/projectFiles.ts` and the reading half of `workspaceService.ts`.
//!
//! Every path an agent names is checked here: it stays inside the project, and private files, links and generated
//! folders are left out.

use crate::attachments::{MAX_IMAGE, image_type};
use crate::trouble::{Outcome, fail, pattern};
use agent_room_agents::Cancel;
use agent_room_core::context::{js_len, js_start};
use std::cmp::Reverse;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_READ: u64 = 180 * 1024;

#[rustfmt::skip]
const IGNORED_FOLDERS: &[&str] = &[
    ".git", ".cache", "coverage", ".gradle", ".pytest_cache", ".nuxt", ".hg", ".svn", ".vs", ".idea", "node_modules", "dist", "dist-electron", ".next",
    "build", "out", "obj", "x64", "Debug", "Release", "target", ".turbo", "__pycache__", ".venv", "shader-corpus", "logs",
];
#[rustfmt::skip]
const BINARY_ENDINGS: &[&str] = &[
    "exe", "woff", "woff2", "ttf", "db", "sqlite", "apk", "class", "jar", "wav", "ogg", "flac", "mpg", "mkv", "mov", "glb", "fbx", "psd", "dll", "so", "dylib",
    "pdb", "obj", "o", "a", "lib", "bin", "pkg", "png", "jpg", "jpeg", "gif", "webp", "ico", "zip", "tar", "gz", "7z", "wasm", "mp4", "mp3", "pdf", "lock",
];

pattern!(IGNORED, r"(?i)^target-|^wt-|^scratch-|^pkg-|-build(-|$)|-captures$|-logs$|-scratch$|^cmake-build-|\.git$");
// Also prod.env and prod.env.local, but not a source file such as config.env.ts.
pattern!(ENV_FILE, r"(?i)^\.env(\.|$)|\.env(\.(local|dev(elopment)?|prod(uction)?|staging|test))?$");
pattern!(ENV_SAMPLE, r"(?i)^\.env\.(example|sample|template)$|^(.+\.)?(example|sample|template)\.env$");
pattern!(
    PRIVATE,
    r"(?ix)^(\.git|\.aws|\.ssh|\.gnupg|\.kube|\.azure|\.npmrc|\.netrc|\.pypirc|\.git-credentials|\.docker|\.envrc|\.pgpass|\.htpasswd|key\.properties|id_(rsa|dsa|ecdsa|ed25519)(_sk)?
        |(credentials|secrets?|service[-_]?account)(\.(json|ya?ml|ini|txt|toml|xml|conf))?)$
    |\.(pem|p8|p12|pfx|ppk|key|keystore|jks|kdbx|tfvars|tfstate)$"
);
pattern!(BULKY, r"(?i)\.(log|trace|csv|tsv|jsonl|ndjson|dump|out)$");

pub fn is_ignored_folder(name: &str) -> bool {
    IGNORED_FOLDERS.contains(&name) || IGNORED.is_match(name)
}

/// Common places for passwords and keys. They never go to an agent, not even when it asks for one by name.
pub fn is_private(name: &str) -> bool {
    // Windows opens "secrets.json." and "secrets.json " as secrets.json.
    let name = name.trim_end_matches(['.', ' ']);
    if ENV_FILE.is_match(name) { !ENV_SAMPLE.is_match(name) } else { PRIVATE.is_match(name) }
}

/// Whether a command names one of those files, such as Get-Content .env. The folder .git is no secret here.
pub fn names_private(command: &str) -> bool {
    let names = command.split(|c: char| c.is_whitespace() || "\"'`=,:;|&<>(){}/\\".contains(c)).map(|name| name.trim_end_matches('*'));
    names.filter(|name| (name.contains('.') || name.starts_with("id_")) && !name.eq_ignore_ascii_case(".git")).any(is_private)
}

/// Whether other programs start what stands in this file by themselves: hooks of the agents' own programs and of Git, and
/// the programs that an agent connects to.
pub fn starts_programs(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| [".claude", ".codex", ".gemini", ".agents", ".husky", ".githooks", ".mcp.json"].iter().any(|name| part.trim_end_matches(['.', ' ']).eq_ignore_ascii_case(name)))
}

/// The path without "." and "..". The disk isn't asked.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

pub fn absolute(root: &str) -> PathBuf {
    tidy(&std::path::absolute(root).unwrap_or_else(|_| root.into()))
}

fn same_part(a: Component, b: Component) -> bool {
    let (a, b) = (a.as_os_str(), b.as_os_str());
    if cfg!(any(windows, target_os = "macos")) { a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() } else { a == b }
}

/// The part of `path` below `root`, or None when it is somewhere else.
fn below(root: &Path, path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for part in root.components() {
        if !parts.next().is_some_and(|p| same_part(p, part)) {
            return None;
        }
    }
    Some(parts.collect())
}

fn slashes(path: &Path) -> String {
    path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Where a file is, if the name an agent gave stays inside the project.
pub fn safe_path(root: &str, target: &str) -> Outcome<PathBuf> {
    let base = absolute(root);
    let given = Path::new(target);
    let full = given.is_absolute() || given.has_root() || matches!(given.components().next(), Some(Component::Prefix(_)));
    let candidate = if full { std::path::absolute(given).map(|p| tidy(&p)).unwrap_or_else(|_| given.into()) } else { tidy(&base.join(given)) };
    let Some(rest) = below(&base, &candidate) else { return fail(format!("Path \"{target}\" escapes workspace root.")) };
    // On Windows "a.txt:x" is a hidden second content of a.txt.
    if cfg!(windows) && rest.to_string_lossy().contains(':') {
        return fail(format!("Path \"{target}\" is not a file name."));
    }
    Ok(base.join(rest))
}

/// As `safe_path`, without private files and links.
pub fn project_path(root: &str, target: &str) -> Outcome<PathBuf> {
    let path = safe_path(root, target)?;
    let base = absolute(root);
    let mut current = base.clone();
    let mut real = base.clone();
    let rest = below(&base, &path).unwrap_or_default();
    if rest.components().any(|part| is_private(&part.as_os_str().to_string_lossy())) {
        return fail("Private project files are excluded.");
    }
    for part in rest.components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(about) if about.file_type().is_symlink() => return fail("Project links are excluded."),
            Ok(_) => real.clone_from(&current),
            Err(_) => break,
        }
    }
    // Windows also knows files by a short name such as SECRET~1.JSO, so check what is really there.
    if cfg!(windows) && target.contains('~')
        && let (Ok(base), Ok(real)) = (fs::canonicalize(&base), fs::canonicalize(&real))
    {
        let private = below(&base, &real).is_none_or(|rest| rest.components().any(|c| is_private(&c.as_os_str().to_string_lossy())));
        if private {
            return fail("Private project files are excluded.");
        }
    }
    Ok(path)
}

/// The name of a project file as the app writes it: relative, with forward slashes.
pub fn relative_path(root: &str, file: &str) -> Outcome<String> {
    Ok(below(&absolute(root), &project_path(root, file)?).map(|p| slashes(&p)).unwrap_or_default())
}

pub fn exists(root: &str, file: &str) -> Outcome<bool> {
    Ok(project_path(root, file)?.exists())
}

#[derive(Clone, Debug, Default)]
pub struct PageOptions {
    pub folder: String,
    pub recursive: bool,
    pub offset: usize,
    pub filter: String,
}

struct Entry {
    path: PathBuf,
    /// Folders end in a slash.
    name: String,
    folder: bool,
}

/// Every file and folder an agent may see, folder by folder, in the same order each time so that an offset can continue.
struct Walk {
    root: PathBuf,
    recursive: bool,
    filter: String,
    folders: VecDeque<PathBuf>,
    found: std::vec::IntoIter<Entry>,
    /// A folder could not be read.
    partial: bool,
    /// Only files that changed after this.
    since: Option<SystemTime>,
}

impl Walk {
    fn new(root: &str, options: &PageOptions) -> Outcome<Self> {
        let first = project_path(root, &options.folder)?;
        Ok(Walk { root: absolute(root), recursive: options.recursive, filter: options.filter.to_lowercase(), folders: [first].into(), found: vec![].into_iter(), partial: false, since: None })
    }

    /// Pictures are listed only when they are asked for by their ending, because a project can have thousands.
    fn wants_picture(&self, path: &Path) -> bool {
        let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        ["png", "jpg", "jpeg", "webp"].contains(&ending.as_str()) && self.filter.ends_with(&format!(".{ending}"))
    }

    fn open(&mut self, folder: &Path) {
        let Ok(items) = fs::read_dir(folder) else {
            self.partial = true;
            return;
        };
        let mut found = Vec::new();
        for item in items {
            let Ok(item) = item else {
                self.partial = true;
                continue;
            };
            let name = item.file_name().to_string_lossy().into_owned();
            let Ok(kind) = item.file_type() else { continue };
            if is_private(&name) || kind.is_symlink() {
                continue;
            }
            let path = item.path();
            if kind.is_dir() {
                if is_ignored_folder(&name) {
                    continue;
                }
            } else if !kind.is_file() || (is_binary(&path) && !self.wants_picture(&path)) {
                continue;
            } else if let Some(since) = self.since {
                // A copied file keeps its old time of change, but it is new here.
                let new = item.metadata().is_ok_and(|about| [about.modified(), about.created()].into_iter().flatten().any(|at| at > since));
                if !new {
                    continue;
                }
            }
            found.push((Reverse(kind.is_dir()), name.to_lowercase(), name, path));
        }
        found.sort();
        self.folders.extend(found.iter().filter(|(folder, ..)| self.recursive && folder.0).map(|(.., path)| path.clone()));
        let entries: Vec<Entry> = found.into_iter().map(|(Reverse(folder), _, _, path)| {
            let name = below(&self.root, &path).map(|p| slashes(&p)).unwrap_or_default() + if folder { "/" } else { "" };
            Entry { path, name, folder }
        }).filter(|e| self.filter.is_empty() || e.name.to_lowercase().contains(&self.filter)).collect();
        self.found = entries.into_iter();
    }
}

impl Iterator for Walk {
    type Item = Entry;

    fn next(&mut self) -> Option<Entry> {
        loop {
            if let Some(entry) = self.found.next() {
                return Some(entry);
            }
            let folder = self.folders.pop_front()?;
            self.open(&folder);
        }
    }
}

/// The picture in a file, or nothing when the file holds text. Other files can't be shown to an agent.
pub fn picture(root: &str, file: &str) -> Outcome<Option<(Vec<u8>, &'static str)>> {
    let path = project_path(root, file)?;
    let Ok(mut open) = File::open(&path) else { return Ok(None) };
    let about = open.metadata()?;
    if !about.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    (&mut open).take(8192).read_to_end(&mut bytes)?;
    let Some(mime) = image_type(&bytes) else {
        // Text saved as UTF-16 has empty bytes too. It starts with a mark.
        let wide = matches!(bytes[..], [0xff, 0xfe, ..] | [0xfe, 0xff, ..]);
        return if bytes.contains(&0) && !wide { fail("This file isn’t text, so it can’t be read here. PNG, JPEG and WebP pictures can be opened.") } else { Ok(None) };
    };
    if about.len() > MAX_IMAGE as u64 {
        return fail("This picture is larger than 5 MB. Open a smaller copy of it.");
    }
    open.read_to_end(&mut bytes)?;
    Ok(Some((bytes, mime)))
}

/// Whether the name an agent gave stays inside the project.
pub fn inside(root: &str, target: &str) -> bool {
    let given = Path::new(target);
    let full = given.is_absolute() || given.has_root() || matches!(given.components().next(), Some(Component::Prefix(_)));
    let base = absolute(root);
    below(&base, &if full { absolute(target) } else { tidy(&base.join(given)) }).is_some()
}

/// Files and folders whose path contains the text, for choosing one by its name. Stops after a moment in a huge project.
pub fn find(root: &str, text: &str, cancel: &Cancel) -> Outcome<Vec<String>> {
    const MOST: usize = 3000;
    let until = Instant::now() + Duration::from_millis(1500);
    let options = PageOptions { recursive: true, filter: text.into(), ..Default::default() };
    let walk = Walk::new(root, &options)?;
    Ok(walk.take_while(|_| !cancel.is_set() && Instant::now() < until).take(MOST).map(|entry| entry.name).collect())
}

/// What is directly in a folder, its folders first, for looking through the project.
pub fn list(root: &str, folder: &str) -> Outcome<Vec<String>> {
    Ok(Walk::new(root, &PageOptions { folder: folder.into(), ..Default::default() })?.take(2000).map(|entry| entry.name).collect())
}

fn is_binary(path: &Path) -> bool {
    path.extension().is_some_and(|e| BINARY_ENDINGS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageFile {
    pub path: String,
    pub text: String,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub paths: Vec<String>,
    pub files: Vec<PageFile>,
    pub next_offset: Option<usize>,
    pub partial: bool,
}

/// One page of the project's paths, with the files' text when asked for.
pub fn page(root: &str, options: &PageOptions, with_text: bool, cancel: &Cancel) -> Outcome<Page> {
    let mut walk = Walk::new(root, options)?;
    let mut page = Page::default();
    let mut left: usize = if with_text { 16_000 } else { 8500 };
    let mut position = 0;
    let mut unread = false;
    while let Some(item) = walk.next() {
        if cancel.is_set() {
            return Err(crate::Trouble::Stopped);
        }
        if with_text && item.folder {
            continue;
        }
        position += 1;
        if position <= options.offset {
            continue;
        }
        let cost = item.name.len() + 10;
        let full = page.paths.len() >= if with_text { 60 } else { 300 } || left < cost + if with_text { 512 } else { 0 };
        if !page.paths.is_empty() && full {
            page.next_offset = Some(position - 1);
            break;
        }
        if with_text {
            let room = left.saturating_sub(cost).max(1);
            let read = File::open(&item.path).and_then(|file| {
                let size = file.metadata()?.len();
                let mut bytes = Vec::new();
                if page.files.is_empty() || size <= room as u64 {
                    file.take(room as u64).read_to_end(&mut bytes)?;
                }
                Ok((size, bytes))
            });
            let Ok((size, bytes)) = read else {
                unread = true;
                continue;
            };
            if !page.files.is_empty() && size > room as u64 {
                page.next_offset = Some(position - 1);
                break;
            }
            if bytes.contains(&0) {
                continue;
            }
            let truncated = size > bytes.len() as u64;
            left = left.saturating_sub(bytes.len());
            page.files.push(PageFile { path: item.name.clone(), text: whole_text(&bytes, truncated), truncated });
        }
        page.paths.push(item.name);
        left = left.saturating_sub(cost);
    }
    page.partial = walk.partial || unread;
    Ok(page)
}

/// The files that changed after a time in milliseconds. None when there are more than `most`, or when it takes too long to
/// find out.
pub fn changed(root: &str, since: f64, most: usize, cancel: &Cancel) -> Option<Vec<String>> {
    let mut walk = Walk::new(root, &PageOptions { recursive: true, ..Default::default() }).ok()?;
    walk.since = Some(UNIX_EPOCH + Duration::from_millis(since.max(0.0) as u64));
    let started = Instant::now();
    let mut files = Vec::new();
    for item in &mut walk {
        if cancel.is_set() || files.len() > most || started.elapsed() > Duration::from_secs(3) {
            return None;
        }
        if !item.folder {
            files.push(item.name);
        }
    }
    (files.len() <= most && !walk.partial).then_some(files)
}

/// Text from bytes. When more follows, a character that was cut in half at the end is left out.
fn whole_text(bytes: &[u8], more: bool) -> String {
    if more && let Err(error) = std::str::from_utf8(bytes) && error.error_len().is_none() {
        return String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Clone, Debug, Default)]
pub struct SearchOptions {
    pub folder: String,
    pub limit: usize,
    pub offset: usize,
    /// Where an earlier, partial search stopped.
    pub cursor: Option<String>,
    pub time_limit: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub path: String,
    pub line: usize,
    pub preview: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResult {
    pub matches: Vec<Match>,
    pub truncated: bool,
    pub next_offset: Option<usize>,
    pub next_cursor: Option<String>,
}

/// Where to go on: the file by its place in the walk, the byte where a line starts, and that line's number.
/// Only numbers, so a cursor never names a file.
fn position(cursor: Option<&str>) -> Outcome<(usize, u64, usize)> {
    let Some(cursor) = cursor.filter(|c| !c.is_empty()) else { return Ok((0, 0, 1)) };
    let read = || {
        let mut parts = cursor.split('.');
        let place = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok().filter(|line| *line > 0)?);
        parts.next().is_none().then_some(place)
    };
    read().map_or_else(|| fail("Invalid search cursor. Start the search again."), Ok)
}

/// A line longer than this is searched in pieces.
const LONGEST_LINE: u64 = 1024 * 1024;

/// Finds text in the project's files, source before logs and other bulky files.
pub fn search(root: &str, query: &str, options: &SearchOptions, cancel: &Cancel, mut progress: impl FnMut(usize, usize)) -> Outcome<SearchResult> {
    let needle = query.trim().to_lowercase();
    let mut result = SearchResult::default();
    if needle.is_empty() {
        return Ok(result);
    }
    let limit = options.limit.clamp(1, 60);
    let (first_file, first_byte, first_line) = position(options.cursor.as_deref())?;
    let mut skip = options.offset;
    let started = Instant::now();
    let mut report_at = Duration::from_millis(500);
    let mut partial = false;
    let mut scanned = false;
    let mut walk = Walk::new(root, &PageOptions { folder: options.folder.clone(), recursive: true, ..Default::default() })?;
    let mut bulky = Vec::new();
    let mut at = 0;
    loop {
        let item = match walk.next() {
            Some(item) if item.folder => continue,
            Some(item) if BULKY.is_match(&item.name) => {
                bulky.push(item);
                continue;
            }
            Some(item) => item,
            None if bulky.is_empty() => break,
            None => bulky.remove(0),
        };
        let file = at;
        at += 1;
        if file < first_file {
            continue;
        }
        let (mut byte, mut line) = if file == first_file { (first_byte, first_line) } else { (0, 1) };
        let opened = File::open(&item.path).and_then(|mut f| f.seek(SeekFrom::Start(byte)).map(|_| f));
        let Ok(opened) = opened else {
            partial = true;
            continue;
        };
        let mut reader = BufReader::with_capacity(64 * 1024, opened);
        let mut bytes = Vec::new();
        let mut matched_line = 0;
        loop {
            if cancel.is_set() {
                return Err(crate::Trouble::Stopped);
            }
            let time = started.elapsed();
            if scanned && options.time_limit.is_some_and(|most| time >= most) {
                result.truncated = true;
                result.next_cursor = Some(format!("{file}.{byte}.{line}"));
                return Ok(result);
            }
            if time >= report_at {
                progress(file - first_file + 1, result.matches.len());
                report_at = time + Duration::from_millis(500);
            }
            bytes.clear();
            let read = reader.by_ref().take(LONGEST_LINE).read_until(b'\n', &mut bytes);
            scanned = true;
            match read {
                Ok(0) => break,
                Err(_) => {
                    partial = true;
                    break;
                }
                // Not a text file.
                Ok(_) if bytes.contains(&0) => break,
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&bytes);
            let lower = text.to_lowercase();
            if matched_line != line && let Some(place) = lower.find(&needle) {
                matched_line = line;
                if skip > 0 {
                    skip -= 1;
                } else if result.matches.len() >= limit {
                    result.truncated = true;
                    if options.cursor.is_some() {
                        result.next_cursor = Some(format!("{file}.{byte}.{line}"));
                    } else {
                        result.next_offset = Some(options.offset + result.matches.len());
                    }
                    return Ok(result);
                } else {
                    let before = lower[..place].chars().count().saturating_sub(75);
                    let preview: String = text.chars().skip(before).take(180).collect();
                    result.matches.push(Match { path: item.name.clone(), line, preview: preview.trim().to_owned() });
                }
            }
            byte += bytes.len() as u64;
            line += usize::from(bytes.ends_with(b"\n"));
        }
    }
    result.truncated = partial || walk.partial;
    Ok(result)
}

/// Lines to read, counted from 1. Without an end, 250 lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub first: Option<usize>,
    pub last: Option<usize>,
}

impl Lines {
    pub fn range(self) -> Option<(usize, usize)> {
        if self.first.is_none() && self.last.is_none() {
            return None;
        }
        let first = self.first.unwrap_or(1).max(1);
        Some((first, self.last.unwrap_or(first + 249).max(first)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Excerpt {
    pub content: String,
    pub truncated: bool,
    pub total_lines: usize,
}

fn cut_note(text: String, most: usize) -> (String, bool) {
    if js_len(&text) > most { (format!("{}\n...[truncated]", js_start(&text, most)), true) } else { (text, false) }
}

/// A file for an agent: whole when it is small, otherwise its start or the lines asked for, with line numbers.
pub fn read_file(root: &str, name: &str, lines: Lines, most: usize) -> Outcome<Excerpt> {
    let path = project_path(root, name)?;
    let Ok(about) = fs::metadata(&path) else { return fail(format!("File not found: {name}")) };
    if !about.is_file() {
        return fail(format!("Not a file: {name}"));
    }
    let big = about.len() > MAX_READ;
    let range = lines.range().or(big.then_some((1, 250)));
    let mut file = File::open(&path)?;
    let Some((first, last)) = range else {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let all: Vec<&str> = split_lines(&text);
        let total_lines = all.len();
        if js_len(&text) <= most {
            return Ok(Excerpt { content: text, truncated: false, total_lines });
        }
        let start = numbered(&all[..total_lines.min(220)], 1);
        let content = format!("File: {name} ({total_lines} lines, opening excerpt only. Use start_line and end_line to read more.)\n{}", js_start(&start, most));
        return Ok(Excerpt { content, truncated: true, total_lines });
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let (mut line, mut kept, mut size) = (1, Vec::new(), 0);
    loop {
        // Only what is shown is kept in memory, also when one line is as long as the file.
        let block = reader.fill_buf()?;
        if block.is_empty() {
            break;
        }
        let end = block.iter().position(|b| *b == b'\n');
        let piece = &block[..end.map_or(block.len(), |at| at + 1)];
        if (first..=last).contains(&line) && size < most * 4 {
            let piece = &piece[..piece.len().min(most * 4 - size)];
            kept.extend_from_slice(piece);
            size += piece.len();
        }
        line += usize::from(end.is_some());
        let used = piece.len();
        reader.consume(used);
    }
    if first > line {
        return fail(format!("Line out of range. File has {line} lines."));
    }
    let last = last.min(line);
    let text = String::from_utf8_lossy(&kept);
    let shown = split_lines(&text);
    let (content, cut) = cut_note(numbered(&shown[..shown.len().min(last - first + 1)], first), most);
    Ok(Excerpt { content: format!("File: {name} (lines {first}-{last} of {line})\n{content}"), truncated: cut || last < line || first > 1, total_lines: line })
}

/// The same excerpts for a version that isn't on disk.
pub fn read_draft(name: &str, text: &str, lines: Lines, most: usize) -> Outcome<Excerpt> {
    let all = split_lines(text);
    let total_lines = all.len();
    if lines.range().is_none() && js_len(text) <= most {
        return Ok(Excerpt { content: text.into(), truncated: false, total_lines });
    }
    let (first, last) = lines.range().unwrap_or((1, 250));
    if first > total_lines {
        return fail(format!("Line out of range. File has {total_lines} lines."));
    }
    let last = last.min(total_lines);
    let (content, cut) = cut_note(numbered(&all[first - 1..last], first), most);
    Ok(Excerpt { content: format!("File: {name} (lines {first}-{last} of {total_lines})\n{content}"), truncated: cut || first > 1 || last < total_lines, total_lines })
}

fn split_lines(text: &str) -> Vec<&str> {
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).collect()
}

fn numbered(lines: &[&str], first: usize) -> String {
    lines.iter().enumerate().map(|(i, line)| format!("{}: {line}", first + i)).collect::<Vec<_>>().join("\n")
}

/// The complete text of a file, or None if there is none. Changes are compared and undone as text, so a file that text
/// can't represent exactly is refused here instead of being damaged later.
pub fn read_text(root: &str, file: &str) -> Outcome<Option<String>> {
    let path = project_path(root, file)?;
    match fs::metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
        Ok(about) if !about.is_file() => return fail(format!("{file} is a folder. Choose a file.")),
        Ok(_) => {}
    }
    match String::from_utf8(fs::read(&path)?) {
        Ok(text) if !text.contains('\0') => Ok(Some(text)),
        _ => fail(format!("{file} is not a plain text file, so it can only be changed with a command.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let root = dir.path().display().to_string();
        (dir, root)
    }

    fn go() -> Cancel {
        Cancel::new()
    }

    #[test]
    fn tells_which_files_changed() {
        let (dir, root) = project(&[("src/a.ts", "x"), ("b.ts", "x"), ("node_modules/x.js", "x"), (".env", "KEY=1")]);
        let now = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as f64;
        assert_eq!(changed(&root, now() - 60_000.0, 5, &go()).unwrap(), ["b.ts", "src/a.ts"]);
        std::thread::sleep(Duration::from_millis(30));
        let then = now();
        assert!(changed(&root, then, 5, &go()).unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(30));
        fs::write(dir.path().join("src/a.ts"), "y").unwrap();
        assert_eq!(changed(&root, then, 5, &go()).unwrap(), ["src/a.ts"]);
        assert!(changed(&root, 0.0, 1, &go()).is_none());
    }

    #[test]
    fn knows_private_and_starting_files_by_name() {
        for name in [".env", "prod.env", "key.properties", ".envrc", "main.tfvars", "AuthKey_1.p8", "id_ed25519_sk", "secrets.json", "a.ppk"] {
            assert!(is_private(name), "{name}");
        }
        for name in [".env.example", "keys.rs", "config.env.ts", "secret_garden.md", "gradle.properties"] {
            assert!(!is_private(name), "{name}");
        }
        for command in ["Get-Content .env", "type server\\prod.env", "cat ./.env*", "node -r x --env-file=.env a.js", "cat a.txt,.npmrc", "cat \"id_rsa\""] {
            assert!(names_private(command), "{command}");
        }
        for command in ["git status", "rg credentials src", "npm run secrets", "cat .env.example", "find . -not -path ./.git/x", "git clone https://github.com/a/b.git"] {
            assert!(!names_private(command), "{command}");
        }
        assert!([".claude/settings.json", "app/.husky/pre-commit", ".MCP.json", r".codex\config.toml"].into_iter().all(starts_programs));
        assert!(!["claude/a.rs", "src/mcp.json", "husky.md"].into_iter().any(starts_programs));
    }

    #[test]
    fn stays_inside_and_away_from_private_files() {
        let (dir, root) = project(&[("src/a.ts", "x"), ("secrets.json", "key"), (".env", "KEY=1"), (".env.example", "KEY=")]);
        assert_eq!(relative_path(&root, "./src//b/../a.ts").unwrap(), "src/a.ts");
        assert_eq!(relative_path(&root, &dir.path().join("src").join("a.ts").display().to_string()).unwrap(), "src/a.ts");
        for bad in ["prod.env", "db.env.local", "..", "../x", "src/../../x", "/etc/passwd", ".env", "a/.git/config", ".git", "SECRETS.JSON", "id_rsa", "x.pem", "src/service-account.json", ".env.local"] {
            assert!(project_path(&root, bad).is_err(), "{bad}");
        }
        if cfg!(windows) {
            // Elsewhere a backslash is a letter like any other, so these are names inside the project.
            for bad in ["C:\\Windows\\x", "\\\\server\\x", "secrets.json.", "secrets.json ", ".env. ", ".git./config", "src/a.ts:hidden", "C:a"] {
                assert!(project_path(&root, bad).is_err(), "{bad}");
            }
            // The short name Windows may give secrets.json, where that is turned on.
            if dir.path().join("SECRET~1.JSO").exists() {
                assert!(project_path(&root, "SECRET~1.JSO").is_err());
            }
        }
        for good in [".env.example", "example.env", "config.env.ts", "vite-env.d.ts", "keyboard.ts"] {
            assert!(project_path(&root, good).is_ok(), "{good}");
        }
        assert_eq!(read_text(&root, "gone.ts").unwrap(), None);
        assert!(read_text(&root, "src").is_err());
    }

    #[test]
    #[cfg(windows)]
    fn does_not_follow_links_out_of_the_project() {
        let (dir, root) = project(&[("a.txt", "needle")]);
        let (other, _) = project(&[("b.txt", "needle")]);
        let link = dir.path().join("linked");
        std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(other.path()).output().unwrap();
        assert!(link.join("b.txt").exists());
        assert!(project_path(&root, "linked/b.txt").is_err());
        assert_eq!(page(&root, &PageOptions { recursive: true, ..Default::default() }, false, &go()).unwrap().paths, ["a.txt"]);
        assert_eq!(search(&root, "needle", &SearchOptions { limit: 9, ..Default::default() }, &go(), |_, _| ()).unwrap().matches.len(), 1);
    }

    #[test]
    fn lists_in_pages() {
        let many: Vec<(String, String)> = (0..320).map(|n| (format!("src/f{n:03}.ts"), format!("file {n}"))).collect();
        let mut files: Vec<(&str, &str)> = many.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        files.extend([("node_modules/x/a.js", ""), ("pic.png", ""), ("README.md", "Read me"), ("B.md", "b"), (".env", "")]);
        let (_dir, root) = project(&files);
        assert_eq!(page(&root, &PageOptions::default(), false, &go()).unwrap().paths, ["src/", "B.md", "README.md"]);
        let all = PageOptions { recursive: true, ..Default::default() };
        let first = page(&root, &all, false, &go()).unwrap();
        assert_eq!((first.paths.len(), first.next_offset), (300, Some(300)));
        let second = page(&root, &PageOptions { offset: 300, ..all.clone() }, false, &go()).unwrap();
        assert_eq!((second.paths.len(), second.next_offset, second.paths.last().unwrap().as_str()), (23, None, "src/f319.ts"));
        assert_eq!(page(&root, &PageOptions { filter: "F31".into(), ..all.clone() }, false, &go()).unwrap().paths.len(), 10);
        let text = page(&root, &all, true, &go()).unwrap();
        assert_eq!((text.files.len(), text.files[1].text.as_str(), text.next_offset), (60, "Read me", Some(60)));
        let stopped = go();
        stopped.cancel();
        assert!(page(&root, &all, false, &stopped).unwrap_err().stopped());
    }

    #[test]
    fn searches_and_continues() {
        let lines: String = (1..=100).map(|n| if n % 2 == 0 { format!("line {n} Needle é\r\n") } else { "nothing\r\n".into() }).collect();
        let (_dir, root) = project(&[("a.log", "needle in a log"), ("b.ts", &lines), ("c.bin", "needle"), ("d.dat", "a\0needle")]);
        let options = SearchOptions { limit: 30, ..Default::default() };
        let first = search(&root, " needle ", &options, &go(), |_, _| ()).unwrap();
        assert_eq!((first.matches.len(), first.next_offset, first.matches[0].clone()), (30, Some(30), Match { path: "b.ts".into(), line: 2, preview: "line 2 Needle é".into() }));
        let rest = search(&root, "NEEDLE", &SearchOptions { offset: 30, ..options.clone() }, &go(), |_, _| ()).unwrap();
        // Source files come before logs.
        assert_eq!((rest.matches.len(), rest.truncated, rest.matches[20].path.as_str()), (21, false, "a.log"));

        // Out of time, it says where to continue, and nothing is missed or found twice.
        let mut found = vec![];
        let mut cursor = None;
        for _ in 0..500 {
            let page = search(&root, "needle", &SearchOptions { cursor: cursor.clone(), time_limit: Some(Duration::ZERO), ..options.clone() }, &go(), |_, _| ()).unwrap();
            found.extend(page.matches);
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(found.len(), 51);
        for bad in ["1.2", "a.b.c", "1.1.0", "1.1.1.1", "../x"] {
            assert!(search(&root, "x", &SearchOptions { cursor: Some(bad.into()), ..options.clone() }, &go(), |_, _| ()).is_err(), "{bad}");
        }
        assert!(search(&root, "  ", &options, &go(), |_, _| ()).unwrap().matches.is_empty());
    }

    #[test]
    fn reads_whole_files_and_parts() {
        let long: String = (1..=400).map(|n| format!("row {n} {}\n", "x".repeat(60))).collect();
        let (_dir, root) = project(&[("a.txt", "one\r\ntwo\r\nthree"), ("long.txt", &long), ("huge.txt", &"y".repeat(400_000)), ("odd.txt", "a\0b")]);
        let read = |file, first, last| read_file(&root, file, Lines { first, last }, 12_000);
        assert_eq!(read("a.txt", None, None).unwrap(), Excerpt { content: "one\r\ntwo\r\nthree".into(), truncated: false, total_lines: 3 });
        assert_eq!(read("a.txt", Some(2), Some(9)).unwrap().content, "File: a.txt (lines 2-3 of 3)\n2: two\n3: three");
        assert!(read("a.txt", Some(4), None).unwrap_err().to_string().contains("File has 3 lines"));
        let start = read("long.txt", None, None).unwrap();
        assert!(start.truncated && start.content.starts_with("File: long.txt (401 lines, opening excerpt only."));
        let huge = read("huge.txt", None, None).unwrap();
        assert!(huge.content.len() < 13_000 && huge.content.ends_with("...[truncated]") && huge.total_lines == 1);
        assert_eq!(read_draft("a", "1\n2\n3", Lines { first: Some(2), last: None }, 99).unwrap().content, "File: a (lines 2-3 of 3)\n2: 2\n3: 3");
        assert!(read("gone", None, None).is_err() && read("", None, None).is_err());
        assert!(read_text(&root, "odd.txt").unwrap_err().to_string().contains("not a plain text file"));
    }
}
