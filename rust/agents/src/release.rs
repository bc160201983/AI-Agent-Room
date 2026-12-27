//! The app's own updates, from its GitHub releases. Mirrors `electron/services/appUpdates.ts`.
//! Nothing downloads or installs until the user chooses to.

use crate::cancel::Cancel;
use crate::updates::compare;
use crate::web::{self, Ask};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const RELEASES: &str = "https://github.com/bc160201983/AI-Agent-Room/releases";
const LATEST: &str = "https://api.github.com/repos/bc160201983/AI-Agent-Room/releases/latest";
/// How the files of this program start in a release. A release without them is for the other version.
const FILES: &str = "AI-Agent-Room-Rust-";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Step {
    /// This copy runs from source, so it doesn't update itself.
    #[default]
    Off,
    Idle,
    Checking,
    Current,
    Available,
    /// How much of it is here, in percent.
    Downloading(u8),
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppUpdate {
    pub current: String,
    pub step: Step,
    /// The newer version, once one is found.
    pub latest: Option<String>,
    /// The app downloads and installs the update itself. Otherwise Update opens the release page.
    pub installs: bool,
    pub checked_at: Option<f64>,
    pub page: Option<String>,
}

/// The newest release that is for this program.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub file: Option<File>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub url: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Changed(AppUpdate),
    /// Something worth a notification: its title and text.
    Say(String, String),
}

/// What the updater needs from outside, so that tests can stand in for it.
pub trait Host: Send + Sync {
    fn latest(&self, version: &str) -> Result<Option<Release>, String>;
    fn download(&self, url: &str, to: &Path, cancel: &Cancel, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<(), String>;
    /// This program's own file, when it can be replaced.
    fn program(&self) -> Option<PathBuf>;
}

/// The name of this system in a release's files.
const SYSTEM: &str = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" };
const CHIP: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };

/// Reads GitHub's answer. A release without files for this program is not an update of it.
fn release(answer: &serde_json::Value) -> Option<Release> {
    let version = answer["tag_name"].as_str()?.trim_start_matches(['v', 'V']).to_owned();
    let files = answer["assets"].as_array()?;
    let name = |file: &serde_json::Value| file["name"].as_str().unwrap_or_default().to_owned();
    if !files.iter().any(|file| name(file).starts_with(FILES)) {
        return None;
    }
    let own = format!("{FILES}{version}-{SYSTEM}-{CHIP}{}", std::env::consts::EXE_SUFFIX);
    let file = files.iter().find(|file| name(file) == own).and_then(|file| {
        let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
        Some(File { url: file["browser_download_url"].as_str()?.to_owned(), sha256 })
    });
    Some(Release { page: answer["html_url"].as_str().map_or_else(|| RELEASES.to_owned(), str::to_owned), version, file })
}

struct Real;

impl Host for Real {
    fn latest(&self, version: &str) -> Result<Option<Release>, String> {
        let agent = format!("AI-Agent-Room/{version}");
        match web::fetch(&Ask { agent: Some(&agent), ..Ask::get(LATEST) })? {
            (404, _) => Ok(None),
            (200, answer) => Ok(release(&answer)),
            (status, _) => Err(format!("GitHub answered {status}.")),
        }
    }

    fn download(&self, url: &str, to: &Path, cancel: &Cancel, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<(), String> {
        web::download(url, to, cancel, progress)
    }

    fn program(&self) -> Option<PathBuf> {
        // A signed Mac app can't replace itself, and a copy a package manager installed isn't the user's to change.
        let own = std::env::current_exe().ok().filter(|_| !cfg!(target_os = "macos"))?;
        let probe = own.with_extension("probe");
        std::fs::write(&probe, "").ok()?;
        std::fs::remove_file(probe).ok()?;
        Some(own)
    }
}

/// A copy that was built here and not installed.
fn from_source() -> bool {
    cfg!(debug_assertions) || std::env::current_exe().is_ok_and(|own| built_here(&own))
}

/// Cargo puts what it builds into target/debug and target/release, or into target/<system>/release. A copy that
/// someone put beside those to work with is a program like any other, so it updates itself.
fn built_here(own: &Path) -> bool {
    let parts: Vec<_> = own.components().map(|part| part.as_os_str().to_string_lossy()).collect();
    let Some(at) = parts.iter().rposition(|part| part == "target") else { return false };
    parts[at + 1..].iter().any(|part| matches!(part.as_ref(), "debug" | "release"))
}

struct Inner {
    update: AppUpdate,
    file: Option<File>,
    /// Each version is announced once.
    announced: Option<String>,
    fetched: Option<PathBuf>,
}

pub struct AppUpdates {
    host: Box<dyn Host>,
    inner: Mutex<Inner>,
    tell: Box<dyn Fn(News) + Send + Sync>,
    cancel: Cancel,
}

impl AppUpdates {
    pub fn new(version: &str, tell: Box<dyn Fn(News) + Send + Sync>) -> Arc<Self> {
        Self::with(Box::new(Real), version, !from_source(), tell)
    }

    fn with(host: Box<dyn Host>, version: &str, installed: bool, tell: Box<dyn Fn(News) + Send + Sync>) -> Arc<Self> {
        let update = AppUpdate { current: version.into(), step: if installed { Step::Idle } else { Step::Off }, ..Default::default() };
        Arc::new(AppUpdates { host, inner: Mutex::new(Inner { update, file: None, announced: None, fetched: None }), tell, cancel: Cancel::new() })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self) -> AppUpdate {
        self.inner().update.clone()
    }

    fn set(&self, change: impl FnOnce(&mut Inner)) {
        let update = {
            let mut inner = self.inner();
            change(&mut inner);
            inner.update.clone()
        };
        (self.tell)(News::Changed(update));
    }

    /// Only reads the newest version number.
    pub fn check(&self) {
        {
            let mut inner = self.inner();
            if matches!(inner.update.step, Step::Off | Step::Checking | Step::Downloading(_) | Step::Ready) {
                return;
            }
            inner.update.step = Step::Checking;
        }
        self.set(|_| {});
        let version = self.get().current;
        let found = self.host.latest(&version);
        let now = Some(agent_room_core::rooms::now_ms());
        match found {
            Err(error) => self.set(|inner| (inner.update.step, inner.update.checked_at) = (Step::Failed(format!("Could not check for updates: {}", one_line(&error))), now)),
            Ok(Some(release)) if compare(&release.version, &version) == Ordering::Greater => {
                let installs = release.file.is_some() && self.host.program().is_some();
                let mut new = false;
                self.set(|inner| {
                    new = inner.announced.as_ref() != Some(&release.version);
                    inner.announced = Some(release.version.clone());
                    inner.file = release.file.clone();
                    inner.update = AppUpdate { step: Step::Available, latest: Some(release.version.clone()), page: Some(release.page.clone()), installs, checked_at: now, current: version.clone() };
                });
                if new {
                    (self.tell)(News::Say(format!("AI Agent Room {} is available", release.version), format!("You have {version}. Open Settings → General to update. Nothing changes until you choose Update.")));
                }
            }
            Ok(_) => self.set(|inner| inner.update = AppUpdate { step: Step::Current, current: version, checked_at: now, ..Default::default() }),
        }
    }

    /// Downloads the update and checks that it is the file GitHub lists. The program stays as it is until `install`.
    pub fn download(&self) {
        let Some(program) = self.host.program() else { return };
        let (file, latest) = {
            let mut inner = self.inner();
            if !inner.update.installs || !matches!(inner.update.step, Step::Available | Step::Failed(_)) {
                return;
            }
            let (Some(file), Some(latest)) = (inner.file.clone(), inner.update.latest.clone()) else { return };
            inner.update.step = Step::Downloading(0);
            (file, latest)
        };
        self.set(|_| {});
        let new = program.with_extension("new");
        let mut shown = 0;
        let done = self
            .host
            .download(&file.url, &new, &self.cancel, &mut |done, total| {
                let percent = total.filter(|total| *total > 0).map_or(0, |total| (done * 100 / total).min(100) as u8);
                if percent > shown {
                    shown = percent;
                    self.set(|inner| inner.update.step = Step::Downloading(percent));
                }
            })
            .and_then(|()| {
                let bytes = std::fs::read(&new).map_err(|e| e.to_string())?;
                let sum: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
                if sum == file.sha256 { Ok(()) } else { Err("The file is not the one GitHub lists.".into()) }
            });
        match done {
            Ok(()) => {
                self.set(|inner| (inner.fetched, inner.update.step) = (Some(new), Step::Ready));
                (self.tell)(News::Say(format!("AI Agent Room {latest} is ready to install"), "Save your work, then choose Restart to update in Settings → General.".into()));
            }
            Err(error) => {
                let _ = std::fs::remove_file(new);
                self.set(|inner| inner.update.step = Step::Failed(format!("The update could not be downloaded: {} You can download it from the release page instead.", one_line(&error))));
            }
        }
    }

    pub fn page(&self) -> String {
        self.get().page.unwrap_or_else(|| RELEASES.to_owned())
    }

    /// Puts the new version in this one's place. The app has to start again after it.
    pub fn install(&self) -> Result<PathBuf, String> {
        let (Some(program), Some(new)) = (self.host.program(), self.inner().fetched.clone()) else { return Err("There is no update to install.".into()) };
        replace(&program, &new).map_err(|error| format!("The update could not be installed: {error}"))?;
        Ok(program)
    }

    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

/// A running program can't be overwritten on Windows, but it can be moved aside.
fn replace(program: &Path, new: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))?;
    }
    let old = program.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old)?;
    std::fs::rename(new, program).inspect_err(|_| drop(std::fs::rename(&old, program)))
}

/// Removes what the last update left. The old version can still be ending when the new one starts.
pub fn clean_up() {
    let Ok(own) = std::env::current_exe() else { return };
    if from_source() {
        return;
    }
    for left in ["old", "new", "part"] {
        let _ = std::fs::remove_file(own.with_extension(left));
    }
}

fn one_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    let mut short: String = line.chars().take(199).collect();
    if line.chars().count() > 199 {
        short.push('…');
    } else if !short.is_empty() && !short.ends_with(['.', '!', '?']) {
        short.push('.');
    }
    if short.is_empty() { "Unknown error.".into() } else { short }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Made {
        release: Result<Option<Release>, String>,
        content: &'static str,
        program: Option<PathBuf>,
    }

    impl Host for Made {
        fn latest(&self, _: &str) -> Result<Option<Release>, String> {
            self.release.clone()
        }
        fn download(&self, _: &str, to: &Path, _: &Cancel, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<(), String> {
            progress(1, Some(2));
            std::fs::write(to, self.content).map_err(|e| e.to_string())
        }
        fn program(&self) -> Option<PathBuf> {
            self.program.clone()
        }
    }

    fn found(version: &str, content: &str) -> Release {
        let sha256 = Sha256::digest(content.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        Release { version: version.into(), page: "https://example.test/release".into(), file: Some(File { url: "https://example.test/file".into(), sha256 }) }
    }

    fn updates(made: Made, installed: bool) -> (Arc<AppUpdates>, Arc<Mutex<Vec<News>>>) {
        let heard = Arc::new(Mutex::new(vec![]));
        let to = heard.clone();
        (AppUpdates::with(Box::new(made), "1.2.0", installed, Box::new(move |news| to.lock().unwrap().push(news))), heard)
    }

    fn said(heard: &Mutex<Vec<News>>) -> usize {
        heard.lock().unwrap().iter().filter(|news| matches!(news, News::Say(..))).count()
    }

    #[test]
    fn a_copy_beside_the_builds_updates_itself() {
        for (own, built) in [
            ("/code/rust/target/release/agent-room-desktop.exe", true),
            ("/code/rust/target/debug/deps/agent-room-desktop.exe", true),
            ("/code/rust/target/aarch64-apple-darwin/release/agent-room-desktop", true),
            ("/code/rust/target/shipping/agent-room-desktop.exe", false),
            ("/programs/AI Agent Room Rust/AI Agent Room.exe", false),
            ("/release/AI Agent Room.exe", false),
        ] {
            assert_eq!(built_here(Path::new(own)), built, "{own}");
        }
    }

    #[test]
    fn updates_only_when_asked_and_replaces_the_program() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("room.exe");
        std::fs::write(&program, "old").unwrap();
        let (app, heard) = updates(Made { release: Ok(Some(found("1.10.0", "new"))), content: "new", program: Some(program.clone()) }, true);
        app.check();
        app.check();
        assert_eq!((app.get().step, app.get().latest.as_deref(), app.get().installs, said(&heard)), (Step::Available, Some("1.10.0"), true, 1), "a version is announced once");
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "old");
        app.download();
        assert_eq!((app.get().step, std::fs::read_to_string(&program).unwrap().as_str(), said(&heard)), (Step::Ready, "old", 2));
        assert_eq!(app.install().unwrap(), program);
        assert_eq!((std::fs::read_to_string(&program).unwrap().as_str(), std::fs::read_to_string(folder.path().join("room.old")).unwrap().as_str()), ("new", "old"));
    }

    #[test]
    fn refuses_a_file_that_is_not_the_listed_one() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("room.exe");
        std::fs::write(&program, "old").unwrap();
        let (app, _) = updates(Made { release: Ok(Some(found("2.0.0", "new"))), content: "something else", program: Some(program.clone()) }, true);
        app.check();
        app.download();
        assert!(matches!(app.get().step, Step::Failed(why) if why.contains("not the one GitHub lists")));
        assert!(app.install().is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1, "nothing is left behind");
        // The next try can go ahead.
        app.check();
        assert_eq!(app.get().step, Step::Available);
    }

    #[test]
    fn says_what_it_can_and_cannot_do() {
        let made = |release| Made { release, content: "", program: None };
        let (app, heard) = updates(made(Ok(Some(found("9.0.0", "")))), false);
        app.check();
        assert_eq!((app.get().step, heard.lock().unwrap().len()), (Step::Off, 0), "a copy from source stays as it is");
        let (app, _) = updates(made(Ok(Some(found("9.0.0", "")))), true);
        app.check();
        assert_eq!((app.get().step, app.get().installs, app.page().as_str()), (Step::Available, false, "https://example.test/release"));
        for (release, step) in [(Ok(None), Step::Current), (Ok(Some(found("1.2.0", ""))), Step::Current), (Err("no connection\nmore".into()), Step::Failed("Could not check for updates: no connection.".into()))] {
            let (app, _) = updates(made(release), true);
            app.check();
            assert_eq!(app.get().step, step);
        }
    }

    #[test]
    fn reads_only_releases_for_this_program() {
        let own = format!("{FILES}2.0.0-{SYSTEM}-{CHIP}{}", std::env::consts::EXE_SUFFIX);
        let answer = |files: serde_json::Value| json!({ "tag_name": "v2.0.0", "html_url": "https://example.test/2", "assets": files });
        assert_eq!(release(&answer(json!([{ "name": "AI-Agent-Room-2.0.0-win-x64.exe" }]))), None);
        let good = release(&answer(json!([{ "name": own, "digest": "sha256:AB12", "browser_download_url": "https://example.test/f" }]))).unwrap();
        assert_eq!((good.version.as_str(), good.file.unwrap().sha256.as_str()), ("2.0.0", "ab12"));
        assert_eq!(release(&answer(json!([{ "name": own, "browser_download_url": "https://example.test/f" }]))).unwrap().file, None, "without a checksum it opens the page");
    }
}
