//! Looks for newer versions of the agents' command-line programs, and updates one when the user asks.
//! Mirrors `shared/agentCli.ts` and `electron/services/agentCliUpdates.ts`.
//!
//! Checking only reads version numbers. Nothing is installed without a click on the exact command.

use crate::accounts::{Answer, ask_with};
use crate::cancel::Cancel;
use crate::events::patterns;
use crate::find::{agent_program, is_agy, on_path};
use crate::gate::Gate;
use crate::web::{self, Ask};
use agent_room_core::catalog::{self, short_label};
use agent_room_core::model::{AppSettings, ProviderId};
use agent_room_core::rooms::now_ms;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub const PROGRAMS: [ProviderId; 3] = [ProviderId::Claude, ProviderId::ChatGpt, ProviderId::Gemini];
const UPDATE_LIMIT: Duration = Duration::from_secs(10 * 60);
const LOG: usize = 6000;

/// How a program was installed, which decides how it can be updated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Npm,
    Bun,
    Homebrew,
    /// It has its own update command.
    Own,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    /// Agents are still using the program. The update starts when they finish.
    Waiting,
    Updating,
    Updated,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CliUpdate {
    pub id: ProviderId,
    /// The program's own name, such as Codex CLI.
    pub name: &'static str,
    pub found: bool,
    pub path: Option<String>,
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub origin: Option<Origin>,
    /// What Update or Install runs, as you would type it.
    pub command: Option<String>,
    /// Why the app can't update it, and what to do instead.
    pub manual: Option<String>,
    /// Why the newest version is unknown.
    pub note: Option<String>,
    pub checked_at: Option<f64>,
    pub state: State,
    pub waiting_for: Option<String>,
    pub log: String,
    pub result: Option<String>,
}

impl CliUpdate {
    pub fn ready(&self) -> bool {
        self.found && matches!((&self.latest, &self.installed), (Some(new), Some(old)) if compare(new, old) == Ordering::Greater)
    }

    pub fn origin_name(&self) -> &'static str {
        match self.origin {
            _ if !self.found => "Not installed",
            Some(Origin::Npm) => "Installed with npm",
            Some(Origin::Bun) => "Installed with Bun",
            Some(Origin::Homebrew) => "Installed with Homebrew",
            Some(Origin::Own) => "Updates itself",
            None => "Installed another way",
        }
    }

    fn busy(&self) -> bool {
        matches!(self.state, State::Updating | State::Waiting)
    }

    /// Whether Update or Install has something to do. A program whose newest version is unknown looks for it itself,
    /// so once it has, there is nothing more to offer until the next check.
    pub fn offers(&self) -> bool {
        let looked = self.found && self.latest.is_none() && self.state == State::Updated;
        self.command.is_some() && !self.busy() && self.state != State::Checking && !looked && (!self.found || self.ready() || self.latest.is_none())
    }
}

/// The version in a text such as "codex-cli 0.177.1".
pub fn version_in(text: &str) -> Option<String> {
    patterns! { VERSION = r"\d+\.\d+(?:\.\d+)?(?:-[0-9A-Za-z.-]+)?"; }
    VERSION.find(text).map(|found| found.as_str().to_owned())
}

/// Orders versions such as 1.2.0 and 1.10.0. A pre-release comes before its release.
pub fn compare(a: &str, b: &str) -> Ordering {
    fn split(version: &str) -> (Vec<u64>, Vec<&str>) {
        let (main, pre) = version.trim().trim_start_matches(['v', 'V']).split_once('-').unwrap_or((version.trim().trim_start_matches(['v', 'V']), ""));
        let mut numbers: Vec<u64> = main.split('.').map(|part| part.parse().unwrap_or(0)).collect();
        while numbers.last() == Some(&0) {
            numbers.pop();
        }
        (numbers, pre.split('.').filter(|p| !p.is_empty()).collect())
    }
    let ((x, p), (y, q)) = (split(a), split(b));
    let part = |(a, b): (&&str, &&str)| match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        _ => a.cmp(b),
    };
    x.cmp(&y).then_with(|| match (p.is_empty(), q.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => p.iter().zip(&q).map(part).find(|o| o.is_ne()).unwrap_or(p.len().cmp(&q.len())),
    })
}

/// A version the app is willing to put in a command.
pub fn exact(version: &str) -> bool {
    patterns! { EXACT = r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?$"; }
    EXACT.is_match(version)
}

#[derive(Clone, Debug, PartialEq)]
struct Step {
    program: PathBuf,
    args: Vec<String>,
}

impl Step {
    fn new(program: PathBuf, args: &[&str]) -> Self {
        Step { program, args: args.iter().map(|a| (*a).to_owned()).collect() }
    }

    /// The command as you would type it.
    fn shown(&self) -> String {
        let name = self.program.file_name().unwrap_or_default().to_string_lossy();
        let lower = name.to_lowercase();
        let ending = [".exe", ".cmd", ".bat", ".ps1"].iter().find(|e| lower.ends_with(**e)).map_or(0, |e| e.len());
        let quoted = |part: &str| if part.contains([' ', '\t', '"']) { format!("\"{}\"", part.replace('"', "\\\"")) } else { part.to_owned() };
        std::iter::once(&name[..name.len() - ending]).chain(self.args.iter().map(String::as_str)).map(quoted).collect::<Vec<_>>().join(" ")
    }
}

#[derive(Debug, Default, PartialEq)]
struct Install {
    origin: Option<Origin>,
    package: Option<&'static str>,
    /// Where npm installed it, so the update replaces that copy.
    prefix: Option<PathBuf>,
    installed: Option<String>,
    /// Homebrew's name for it, and whether that is a cask.
    brew: Option<(String, bool)>,
}

fn package(id: &ProviderId) -> &'static str {
    match id {
        ProviderId::Claude => "@anthropic-ai/claude-code",
        ProviderId::ChatGpt => "@openai/codex",
        _ => "@google/gemini-cli",
    }
}

fn name_of(id: &ProviderId, program: Option<&Path>) -> &'static str {
    match id {
        ProviderId::Claude => "Claude Code",
        ProviderId::ChatGpt => "Codex CLI",
        _ if program.is_none_or(is_agy) => "Antigravity CLI",
        _ => "Gemini CLI",
    }
}

fn homebrew(real: &Path) -> Option<(String, bool)> {
    patterns! { CELLAR = r"/(Cellar|Caskroom)/([^/]+)/"; }
    let real = real.to_string_lossy().replace('\\', "/");
    CELLAR.captures(&real).map(|found| (found[2].to_owned(), &found[1] == "Caskroom"))
}

/// Works out how a program was installed from where its launcher is.
fn install_of(id: &ProviderId, program: &Path, home: &Path) -> Install {
    let own = matches!(id, ProviderId::Claude | ProviderId::ChatGpt) || is_agy(program);
    let package = (*id != ProviderId::Gemini || !is_agy(program)).then(|| package(id));
    let otherwise = Install { origin: own.then_some(Origin::Own), package, ..Default::default() };
    let (Some(name), Some(folder)) = (package, program.parent()) else { return otherwise };
    let version = |file: &Path| serde_json::from_slice::<serde_json::Value>(&std::fs::read(file).ok()?).ok()?["version"].as_str().map(str::to_owned);
    let same = |a: &Path, b: &Path| if cfg!(windows) { a.to_string_lossy().replace('/', "\\").eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\")) } else { a == b };
    let bun = home.join(".bun/install/global/node_modules").join(name).join("package.json");
    if same(folder, &home.join(".bun/bin")) && bun.is_file() {
        return Install { origin: Some(Origin::Bun), package, installed: version(&bun), ..Default::default() };
    }
    // npm puts launchers in its prefix on Windows and in prefix/bin elsewhere, with the packages beside them.
    let prefix = if cfg!(windows) { Some(folder) } else { folder.parent() };
    if let Some(prefix) = prefix {
        let npm = prefix.join(if cfg!(windows) { "node_modules" } else { "lib/node_modules" }).join(name).join("package.json");
        if npm.is_file() {
            return Install { origin: Some(Origin::Npm), package, installed: version(&npm), prefix: Some(prefix.into()), ..Default::default() };
        }
    }
    match homebrew(&program.canonicalize().unwrap_or_else(|_| program.into())) {
        Some(brew) => Install { origin: Some(Origin::Homebrew), package, brew: Some(brew), ..Default::default() },
        None => otherwise,
    }
}

/// What the updater needs from the PC. Tests play their own.
pub trait World: Send + Sync {
    fn home(&self) -> PathBuf;
    fn agent(&self, id: &ProviderId, custom: Option<&str>) -> Option<PathBuf>;
    fn program(&self, name: &str) -> Option<PathBuf>;
    /// Runs a program and gives back whether it worked, None when it took too long, and what it wrote.
    fn run(&self, program: &Path, args: &[&str], limit: Duration, hear: &mut dyn FnMut(&str)) -> (Option<bool>, String);
    /// The newest version of an npm package.
    fn latest(&self, package: &str) -> Result<String, String>;
}

struct ThisPc;

impl World for ThisPc {
    fn home(&self) -> PathBuf {
        std::env::home_dir().unwrap_or_default()
    }

    fn agent(&self, id: &ProviderId, custom: Option<&str>) -> Option<PathBuf> {
        agent_program(id, custom)
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        on_path(name)
    }

    fn run(&self, program: &Path, args: &[&str], limit: Duration, hear: &mut dyn FnMut(&str)) -> (Option<bool>, String) {
        let Answer { code, output, timed_out } = ask_with(program, args, limit, &[("NO_COLOR", "1"), ("npm_config_update_notifier", "false"), ("npm_config_fund", "false")], hear);
        ((!timed_out).then_some(code == Some(0)), output)
    }

    fn latest(&self, package: &str) -> Result<String, String> {
        let (status, answer) = web::fetch(&Ask::get(&format!("https://registry.npmjs.org/{package}/latest")))?;
        match answer["version"].as_str() {
            Some(version) if status == 200 && exact(version) => Ok(version.into()),
            _ => Err(format!("The npm registry answered {status}.")),
        }
    }
}

/// Something about the programs changed.
#[derive(Clone, Debug)]
pub enum Told {
    Changed(Vec<CliUpdate>),
    /// A newer version was found. Said once for each version.
    Available(CliUpdate),
    Finished(CliUpdate),
}

#[derive(Default)]
struct Inside {
    items: Vec<CliUpdate>,
    steps: HashMap<ProviderId, Step>,
    announced: HashMap<ProviderId, String>,
    waiting: HashMap<ProviderId, Cancel>,
    checking: bool,
}

pub struct Updater {
    gate: Gate,
    world: Box<dyn World>,
    inside: Mutex<Inside>,
    tell: Box<dyn Fn(Told) + Send + Sync>,
}

impl Updater {
    /// `gate` is the one the agents run behind, so that updates and runs take turns.
    pub fn new(gate: Gate, tell: impl Fn(Told) + Send + Sync + 'static) -> Arc<Self> {
        Self::with(ThisPc, gate, tell)
    }

    pub fn with(world: impl World + 'static, gate: Gate, tell: impl Fn(Told) + Send + Sync + 'static) -> Arc<Self> {
        let items = PROGRAMS.map(|id| CliUpdate { name: name_of(&id, None), id, ..Default::default() }).into();
        Arc::new(Updater { gate, world: Box::new(world), inside: Mutex::new(Inside { items, ..Default::default() }), tell: Box::new(tell) })
    }

    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self) -> Vec<CliUpdate> {
        self.inside().items.clone()
    }

    fn change(&self, id: &ProviderId, change: impl FnOnce(&mut CliUpdate)) {
        if let Some(item) = self.inside().items.iter_mut().find(|item| item.id == *id) {
            change(item);
        }
    }

    fn publish(&self) {
        (self.tell)(Told::Changed(self.list()));
    }

    /// Looks up which versions are installed and which are the newest. Does nothing while a check is running.
    pub fn check(&self, settings: &AppSettings) {
        let ids: Vec<ProviderId> = {
            let mut inside = self.inside();
            if std::mem::replace(&mut inside.checking, true) {
                return;
            }
            let free = inside.items.iter_mut().filter(|item| !item.busy());
            free.map(|item| {
                item.state = State::Checking;
                item.id.clone()
            })
            .collect()
        };
        self.publish();
        std::thread::scope(|scope| {
            for id in &ids {
                scope.spawn(move || {
                    let (item, step) = self.inspect(id, settings);
                    self.put(item, step);
                });
            }
        });
        self.inside().checking = false;
        self.publish();
        for item in self.list().into_iter().filter(|item| ids.contains(&item.id) && item.ready()) {
            let version = item.latest.clone().unwrap_or_default();
            if self.inside().announced.insert(item.id.clone(), version.clone()) != Some(version) {
                (self.tell)(Told::Available(item));
            }
        }
    }

    fn put(&self, item: CliUpdate, step: Option<Step>) {
        let mut inside = self.inside();
        match step {
            Some(step) => inside.steps.insert(item.id.clone(), step),
            None => inside.steps.remove(&item.id),
        };
        if let Some(old) = inside.items.iter_mut().find(|old| old.id == item.id) {
            *old = item;
        }
    }

    fn inspect(&self, id: &ProviderId, settings: &AppSettings) -> (CliUpdate, Option<Step>) {
        let world = &self.world;
        let hint = catalog::meta(id).map_or("", |meta| meta.cli_install_hint);
        let custom = settings.providers.get(id).and_then(|config| config.cli_path.as_deref());
        let program = world.agent(id, custom).filter(|program| program.is_file());
        let mut item = CliUpdate { id: id.clone(), name: name_of(id, program.as_deref()), checked_at: Some(now_ms()), ..Default::default() };
        let Some(program) = program else {
            // Installing from the app is offered only where npm is the usual way to get the program.
            let Some(npm) = world.program("npm").filter(|_| *id != ProviderId::Gemini) else {
                item.manual = Some(format!("Install it with: {hint}"));
                return (item, None);
            };
            // Without the version, installing the newest one still works.
            item.latest = world.latest(package(id)).ok();
            let step = Step::new(npm, &["install", "-g", &format!("{}@{}", package(id), item.latest.as_deref().unwrap_or("latest"))]);
            item.origin = Some(Origin::Npm);
            item.command = Some(step.shown());
            return (item, Some(step));
        };
        let install = install_of(id, &program, &world.home());
        item.found = true;
        item.path = Some(program.display().to_string());
        item.origin = install.origin;
        item.installed = install.installed.or_else(|| version_in(&world.run(&program, &["--version"], Duration::from_secs(10), &mut |_| {}).1));
        match install.package {
            Some(package) => match world.latest(package) {
                Ok(version) => item.latest = Some(version),
                Err(_) => item.note = Some("The npm registry could not be reached, so the newest version is unknown.".into()),
            },
            None => item.note = Some(format!("{} doesn’t publish its newest version where the app can check. Update asks it to update itself.", item.name)),
        }
        let target = format!("{}@{}", install.package.unwrap_or_default(), item.latest.as_deref().unwrap_or("latest"));
        let with = |name: &str, shown: &str, args: &[&str]| world.program(name).map(|program| Step::new(program, args)).ok_or(format!("Update it with {shown}, which the app could not find."));
        let step = match install.origin {
            Some(Origin::Npm) => with("npm", "npm", &["install", "-g", &target, "--prefix", &install.prefix.unwrap_or_default().display().to_string()]),
            Some(Origin::Bun) => with("bun", "bun", &["add", "-g", &target]),
            Some(Origin::Homebrew) => {
                let (name, cask) = install.brew.unwrap_or_default();
                let args = ["upgrade", "--cask", &name];
                with("brew", "Homebrew", &args.into_iter().filter(|arg| cask || *arg != "--cask").collect::<Vec<_>>())
            }
            Some(Origin::Own) => Ok(Step::new(program, &["update"])),
            None => Err(format!("Update it the way you installed it: {hint}")),
        };
        match step {
            Ok(step) => {
                item.command = Some(step.shown());
                (item, Some(step))
            }
            Err(manual) => {
                item.manual = Some(manual);
                (item, None)
            }
        }
    }

    /// Updates or installs a program with the command that was shown. Only ever called for the user's click.
    pub fn update(&self, id: &ProviderId, settings: &AppSettings) -> Result<(), String> {
        let (cli, step) = {
            let inside = self.inside();
            let cli = inside.items.iter().find(|item| item.id == *id).cloned().ok_or("Unknown agent CLI.")?;
            if inside.checking {
                return Err("Wait for the check to finish.".into());
            }
            let step = inside.steps.get(id).cloned().ok_or_else(|| cli.manual.clone().unwrap_or_else(|| "Check for updates first.".into()))?;
            (cli, step)
        };
        // Runs that start from now on wait for the update.
        let hold = self.gate.hold(id).filter(|_| !cli.busy()).ok_or_else(|| format!("{} is already being updated.", cli.name))?;
        if cli.found && self.gate.running(id) > 0 {
            let cancel = Cancel::new();
            self.inside().waiting.insert(id.clone(), cancel.clone());
            self.change(id, |item| {
                item.state = State::Waiting;
                item.result = None;
                item.log.clear();
                item.waiting_for = Some(format!("{} is working. The update starts when it finishes, and new work waits for the update.", short_label(id)));
            });
            self.publish();
            let idle = self.gate.wait_until_idle(id, &cancel);
            self.inside().waiting.remove(id);
            if idle.is_err() {
                self.change(id, |item| {
                    item.state = State::Idle;
                    item.waiting_for = None;
                    item.result = Some("The update was cancelled before it started.".into());
                });
                drop(hold);
                self.publish();
                return Ok(());
            }
        }
        self.change(id, |item| {
            item.state = State::Updating;
            item.waiting_for = None;
            item.result = None;
            item.log = format!("$ {}\n", cli.command.as_deref().unwrap_or_default());
        });
        self.publish();
        let mut shown = Instant::now();
        let args: Vec<&str> = step.args.iter().map(String::as_str).collect();
        let (worked, output) = self.world.run(&step.program, &args, UPDATE_LIMIT, &mut |text| {
            self.change(id, |item| {
                item.log.push_str(text);
                let extra = item.log.len().saturating_sub(LOG);
                item.log.drain(..item.log.ceil_char_boundary(extra));
            });
            if shown.elapsed() >= Duration::from_millis(250) {
                shown = Instant::now();
                self.publish();
            }
        });
        let (mut after, step) = self.inspect(id, settings);
        let newer = matches!((&after.installed, &cli.installed), (Some(new), Some(old)) if compare(new, old) == Ordering::Greater);
        let name = after.name;
        after.result = Some(match worked {
            None => format!("The update took longer than 10 minutes and was stopped. Check {name} before you try again."),
            Some(false) => failure(&output, name, cli.path.as_deref().filter(|_| after.origin == Some(Origin::Npm))),
            Some(true) if !cli.found && after.found => format!("Installed {name}{}.", after.installed.as_ref().map(|v| format!(" {v}")).unwrap_or_default()),
            Some(true) if !cli.found => format!("The install finished, but the app still can’t find {name}. Restart the app so it sees the new PATH."),
            Some(true) if newer => format!("Updated from {} to {}.", cli.installed.as_deref().unwrap_or_default(), after.installed.as_deref().unwrap_or_default()),
            Some(true) if after.latest.is_none() => format!("{name} looked for a newer version and found none. You have {}.", after.installed.as_deref().unwrap_or("the newest one")),
            Some(true) => format!("The update finished, but {name} still reports {}. It may already be the newest version for its release channel.", after.installed.as_deref().unwrap_or("the same version")),
        });
        after.state = if worked == Some(true) { State::Updated } else { State::Failed };
        after.log = self.list().into_iter().find(|item| item.id == *id).map(|item| item.log).unwrap_or_default();
        self.put(after.clone(), step);
        drop(hold);
        self.publish();
        (self.tell)(Told::Finished(after));
        Ok(())
    }

    /// Cancels an update that still waits for agents. One that is running is never cut off.
    pub fn cancel(&self, id: &ProviderId) {
        if let Some(waiting) = self.inside().waiting.get(id) {
            waiting.cancel();
        }
    }
}

fn failure(output: &str, name: &str, program: Option<&str>) -> String {
    patterns! {
        IN_USE = r"(?i)EBUSY|EPERM|resource busy|being used by another process";
        DENIED = r"(?i)EACCES|permission denied";
    }
    if IN_USE.is_match(output) {
        return format!("Another program is using {name}. Close other windows that run it, then try again.");
    }
    if DENIED.is_match(output) {
        let place = program.map_or_else(|| format!("where {name} is installed"), |program| format!("beside {program}"));
        return format!("The update needs permission to write {place}. Run the command yourself in a terminal that has that permission.");
    }
    "The update failed. Its output is below.".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc;

    #[test]
    fn orders_versions() {
        for (a, b) in [("1.2.0", "1.10.0"), ("1.0.0-beta.2", "1.0.0-beta.10"), ("1.0.0-rc.1", "1.0.0"), ("2.1", "2.1.1"), ("1.0.0-beta", "1.0.0-beta.1")] {
            assert_eq!((compare(a, b), compare(b, a)), (Ordering::Less, Ordering::Greater), "{a} {b}");
        }
        assert_eq!(compare("v1.0.0", "1.0"), Ordering::Equal);
        assert_eq!(version_in("codex-cli 0.177.1\n").as_deref(), Some("0.177.1"));
        assert!(exact("1.2.3-beta.1") && !exact("1.2") && !exact("1.2.3 && calc") && !exact("latest"));
    }

    fn write(path: PathBuf, text: &str) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn finds_how_a_program_was_installed() {
        let (home, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (home, prefix) = (home.path(), other.path());
        let about = |version: &str| format!("{{\"version\":\"{version}\"}}");
        let (bin, modules) = if cfg!(windows) { ("codex.cmd", "node_modules") } else { ("bin/codex", "lib/node_modules") };
        let npm = write(prefix.join(bin), "");
        write(prefix.join(modules).join("@openai/codex/package.json"), &about("0.177.1"));
        assert_eq!(install_of(&ProviderId::ChatGpt, &npm, home), Install { origin: Some(Origin::Npm), package: Some("@openai/codex"), prefix: Some(prefix.into()), installed: Some("0.177.1".into()), brew: None });
        let bun = write(home.join(".bun/bin/gemini.exe"), "");
        write(home.join(".bun/install/global/node_modules/@google/gemini-cli/package.json"), &about("0.73.0"));
        let install = install_of(&ProviderId::Gemini, &bun, home);
        assert_eq!((install.origin, install.installed.as_deref()), (Some(Origin::Bun), Some("0.73.0")));
        assert_eq!(homebrew(Path::new("/opt/homebrew/Cellar/gemini-cli/0.73.0/bin/gemini")), Some(("gemini-cli".into(), false)));
        assert_eq!(homebrew(Path::new("/opt/homebrew/Caskroom/codex/0.179.0/codex")), Some(("codex".into(), true)));
        let own = install_of(&ProviderId::Claude, &write(home.join(".local/bin/claude.exe"), ""), home);
        assert_eq!((own.origin, own.package), (Some(Origin::Own), Some("@anthropic-ai/claude-code")));
        assert_eq!(install_of(&ProviderId::Gemini, &write(home.join("agy/bin/agy.exe"), ""), home), Install { origin: Some(Origin::Own), ..Default::default() });
        assert_eq!(install_of(&ProviderId::Gemini, &write(home.join("tools/gemini.exe"), ""), home).origin, None);
    }

    /// A made-up PC with Codex from npm and nothing else.
    struct Pc {
        folder: tempfile::TempDir,
        works: bool,
        says: &'static str,
    }

    impl Pc {
        fn new(works: bool, says: &'static str) -> Self {
            let pc = Pc { folder: tempfile::tempdir().unwrap(), works, says };
            let (bin, modules) = Self::places();
            write(pc.folder.path().join(bin), "");
            write(pc.folder.path().join(modules).join("@openai/codex/package.json"), "{\"version\":\"0.177.1\"}");
            pc
        }

        fn places() -> (&'static str, &'static str) {
            if cfg!(windows) { ("codex.cmd", "node_modules") } else { ("bin/codex", "lib/node_modules") }
        }
    }

    impl World for Pc {
        fn home(&self) -> PathBuf {
            self.folder.path().join("home")
        }
        fn agent(&self, id: &ProviderId, _: Option<&str>) -> Option<PathBuf> {
            (*id == ProviderId::ChatGpt).then(|| self.folder.path().join(Self::places().0))
        }
        fn program(&self, name: &str) -> Option<PathBuf> {
            (name == "npm").then(|| "/tools/npm.cmd".into())
        }
        fn run(&self, _: &Path, args: &[&str], _: Duration, hear: &mut dyn FnMut(&str)) -> (Option<bool>, String) {
            hear(self.says);
            if self.works && args[0] == "install" {
                write(self.folder.path().join(Self::places().1).join("@openai/codex/package.json"), "{\"version\":\"0.179.0\"}");
            }
            (Some(self.works), self.says.into())
        }
        fn latest(&self, _: &str) -> Result<String, String> {
            Ok("0.179.0".into())
        }
    }

    fn codex(updater: &Updater) -> CliUpdate {
        updater.list().remove(1)
    }

    #[test]
    fn updates_a_program_after_its_agent_is_done() {
        let (gate, settings) = (Gate::default(), catalog::default_settings());
        let (told, events) = mpsc::channel();
        let updater = Updater::with(Pc::new(true, "added 1 package\n"), gate.clone(), move |what| drop(told.send(what)));
        assert_eq!(updater.update(&ProviderId::ChatGpt, &settings).unwrap_err(), "Check for updates first.");
        updater.check(&settings);
        updater.check(&settings);
        let cli = codex(&updater);
        assert!(cli.ready() && cli.command.as_deref().unwrap().starts_with("npm install -g @openai/codex@0.179.0 --prefix "), "{cli:?}");
        assert_eq!(events.try_iter().filter(|e| matches!(e, Told::Available(c) if c.id == ProviderId::ChatGpt)).count(), 1);
        // Claude Code isn't there, so npm can install it. Antigravity has its own installer.
        let list = updater.list();
        assert_eq!((list[0].found, list[0].command.as_deref(), list[2].command.as_deref()), (false, Some("npm install -g @anthropic-ai/claude-code@0.179.0"), None));
        assert!(list[2].manual.as_deref().unwrap().starts_with("Install it with: "));

        let run = gate.enter(&ProviderId::ChatGpt, &Cancel::new(), || ()).unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| updater.update(&ProviderId::ChatGpt, &settings));
            while codex(&updater).state != State::Waiting {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(updater.update(&ProviderId::ChatGpt, &settings).unwrap_err().contains("already being updated"));
            updater.cancel(&ProviderId::ChatGpt);
            waiting.join().unwrap().unwrap();
        });
        assert_eq!(codex(&updater).result.as_deref(), Some("The update was cancelled before it started."));
        assert_eq!(codex(&updater).installed.as_deref(), Some("0.177.1"));
        drop(run);
        updater.update(&ProviderId::ChatGpt, &settings).unwrap();
        let done = codex(&updater);
        assert_eq!((done.state, done.result.as_deref(), done.ready()), (State::Updated, Some("Updated from 0.177.1 to 0.179.0."), false));
        assert!(done.log.starts_with("$ npm install -g @openai/codex@0.179.0") && done.log.ends_with("added 1 package\n") && !gate.updating(&ProviderId::ChatGpt));
        assert!(matches!(events.try_iter().last(), Some(Told::Finished(_))));
    }

    #[test]
    fn a_program_that_looks_itself_is_offered_once() {
        let cli = CliUpdate { found: true, installed: Some("1.6.4".into()), command: Some("agy update".into()), ..Default::default() };
        assert!(cli.offers());
        assert!(!CliUpdate { state: State::Updated, ..cli.clone() }.offers(), "it just looked");
        assert!(CliUpdate { state: State::Failed, ..cli.clone() }.offers());
        assert!(!CliUpdate { state: State::Checking, ..cli.clone() }.offers() && !CliUpdate { state: State::Waiting, ..cli.clone() }.offers());
        assert!(!CliUpdate { latest: Some("1.6.4".into()), ..cli.clone() }.offers());
        assert!(CliUpdate { latest: Some("1.6.5".into()), state: State::Updated, ..cli }.offers());
    }

    #[test]
    fn explains_a_failed_update() {
        let settings = catalog::default_settings();
        for (says, expected) in [("npm error code EBUSY", "Another program is using Codex CLI"), ("npm error EACCES", "needs permission to write beside "), ("oops", "The update failed.")] {
            let updater = Updater::with(Pc::new(false, says), Gate::default(), |_| {});
            updater.check(&settings);
            updater.update(&ProviderId::ChatGpt, &settings).unwrap();
            let cli = codex(&updater);
            assert!(cli.state == State::Failed && cli.result.as_deref().unwrap().contains(expected), "{cli:?}");
        }
    }
}
