//! Pictures of what was made. An agent asks for one, and the app takes it itself, so it shows what is really there. The
//! agent that reviews the work sees it too, and so does the user.

use crate::attachments::{SMALL, from_bytes, keep_opened, save_images, set_folder, set_images};
use crate::capture::{self, Wanted};
use crate::files;
use crate::lead::{Asked, Place};
use crate::run::{Evidence, Run, WorkLog};
use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::{Fields, Image, Tool, sees_pictures};

use agent_room_core::autonomy::decided;
use agent_room_core::catalog::short_label;
use agent_room_core::context::{js_end, js_start};
use agent_room_core::model::*;
use serde_json::json;

pub(crate) const TAKE_PICTURE: &str = "take_picture";
/// For one message of an agent. More only cost time.
const MOST: usize = 12;
/// The reviewer gets this many, the newest.
const FOR_REVIEW: usize = 4;

/// `task` lets the orchestrator say which task a picture belongs to.
pub(crate) fn picture_tool(task: bool) -> Tool {
    let mut fields = json!({
        "shows": { "type": "string", "description": "What the picture must show when the work is right, for example: the video plays, with its first scene and moving controls. The reviewer and the user read this beside the picture." },
        "command": { "type": "string", "description": format!("Starts the finished program, such as a built .exe. Build it first with run_command. With page, it starts the server for that page. The shell is {}.", crate::terminal::shell_name()) },
        "page": { "type": "string", "description": "Instead of a window: a page on this computer, such as http://localhost:3000/cart, or an HTML file of the project" },
        "file": { "type": "string", "description": "Instead of both: a PNG, JPEG or WebP picture in the project that the program saved itself. It is shown, but it is no evidence" },
        "seconds": { "type": "number", "description": "How long to wait once the window or page is there, at most 120. Usually 3" },
        "pictures": { "type": "number", "description": "2 or 3 pictures of a window, two seconds apart. The app then says whether something moved. Use it for videos, animations and games" },
        "width": { "type": "number", "description": "Width of a page in pixels, for example 390 for a phone. Usually 1280" },
        "height": { "type": "number", "description": "Height of a page in pixels. Usually 800" },
        "on_screen": { "type": "boolean", "description": "true only when the program doesn’t start or stays empty without it, such as some full-screen games. The window then opens on the user’s own screen" },
    });
    if task {
        fields["task"] = json!({ "type": "number", "description": "The number of the task it belongs to. A picture that shows something is kept as evidence for it" });
    }
    Tool {
        name: TAKE_PICTURE.into(),
        description: "Start the program, or open a page, and get a picture of it to look at. The app takes it itself, only of that program’s window, and then ends the program. It counts as evidence, and the reviewer and the user see it. Use it for everything people see: windows, pages, videos, games. Don’t write a script of your own for that.".into(),
        parameters: json!({ "type": "object", "properties": fields, "required": ["shows"] }),
    }
}

/// What the agent hears about its picture.
#[derive(Default)]
pub(crate) struct Taken {
    pub report: String,
    pub image: Option<Image>,
    pub declined: bool,
    /// A program ran, so files may have changed.
    pub ran: bool,
    /// Kept as evidence.
    pub proof: Option<Picture>,
}

impl Taken {
    fn none(report: impl Into<String>) -> Self {
        Taken { report: report.into(), ..Default::default() }
    }
}

/// Whether the app took this step's picture itself and saw something on it.
pub(crate) fn shows(step: &WorkStep) -> Option<&Picture> {
    step.picture.as_ref().filter(|p| !p.set.is_empty() && step.kind == WorkKind::Command && step.state == StepState::Done)
}

/// The steps after the last change. What was seen before it says nothing about the work.
pub(crate) fn after_changes(steps: &[WorkStep]) -> &[WorkStep] {
    &steps[steps.iter().rposition(|s| s.kind == WorkKind::Edit && s.state == StepState::Done).map_or(0, |at| at + 1)..]
}

impl Run {
    pub(crate) fn take_picture(&self, place: &Place, agent: &ProviderId, args: &Fields, asked: &mut Asked, log: &WorkLog) -> Outcome<Taken> {
        let given = |name: &str| args.get(name).and_then(|v| v.as_str()).map(str::trim).filter(|text| !text.is_empty());
        let number = |name: &str, usual: f64, least: f64, most: f64| args.get(name).and_then(|v| v.as_f64()).filter(|n| n.is_finite()).unwrap_or(usual).clamp(least, most);
        let (command, page, file, shown) = (given("command"), given("page"), given("file"), given("shows").unwrap_or("What was made"));
        let kind = if file.is_some() && command.is_none() && page.is_none() { WorkKind::Read } else { WorkKind::Command };
        let mut step = log.start(agent, kind, &format!("Picture · {shown}"));
        step.pictures(shown);
        let Some(folder) = place.writable() else {
            step.end("Needs a writable folder", StepState::Skipped);
            return Ok(Taken::none("No picture. Attach a writable workspace first."));
        };
        if command.is_none() && page.is_none() && file.is_none() {
            step.failed("Nothing to show");
            return Ok(Taken::none("No picture. Say what to show: command starts a program, page is a page on this computer, file is a picture in the project."));
        }
        let local = page.filter(|page| capture::is_local(page));
        if command.is_some() && page.is_some() && local.is_none() {
            step.failed("A command and a file");
            return Ok(Taken::none("No picture. A command only goes with the page of the server it starts, such as http://localhost:3000. If the page is a file, run the command with run_command first, then ask again with the page alone."));
        }
        if asked.pictures >= MOST {
            step.end("Enough pictures", StepState::Skipped);
            return Ok(Taken::none(format!("No picture. You have taken {MOST} already. Say in your report what they show and what is left.")));
        }
        let wanted = Wanted {
            seconds: number("seconds", 3.0, 0.0, 120.0),
            count: number("pictures", 1.0, 1.0, 3.0) as usize,
            size: (number("width", 1280.0, 200.0, 3840.0) as u32, number("height", 800.0, 200.0, 8000.0) as u32),
            on_screen: args.get("on_screen").and_then(|v| v.as_bool()) == Some(true),
        };
        let html = match page.filter(|_| local.is_none()).map(|page| html_file(folder, page)).transpose() {
            Ok(html) => html,
            Err(error) => {
                step.failed("Not a page on this computer");
                return Ok(Taken::none(format!("No picture. {error}")));
            }
        };
        // What starts or opens needs the same permission as any other command.
        if kind_runs(command, page) {
            let what = command.map_or_else(|| format!("Open {} in a browser and take a picture", page.unwrap_or_default()), str::to_owned);
            let latest = self.room()?;
            let autonomy = latest.workstream.as_ref().map(|stream| &stream.autonomy);
            let automatic = if command.is_some() { self.runs_by_itself(&latest, &what) } else {
                decided(latest.command_rules.as_ref(), &what).unwrap_or(match autonomy {
                    Some(Autonomy::High | Autonomy::Full) => true,
                    // A file can show other files of this computer. A server's page can't.
                    Some(Autonomy::Medium) => local.is_some(),
                    _ => false,
                })
            };
            if !automatic && !self.allowed(&step, agent, &what, folder, asked)? {
                step.end_with("Declined", StepState::Skipped, Evidence { command: command.map(|c| js_start(c, 2000).to_owned()), ..Default::default() });
                return Ok(Taken { declined: true, ..Taken::none("No picture. The user declined this. Do not retry it or work around it. Continue without it.") });
            }
        }
        asked.pictures += 1;
        step.progress("Taking a picture");
        self.status(format!("{} takes a picture", short_label(agent)));
        let seen = match (command, page, file) {
            (command, Some(page), _) if local.is_some() => capture::of_server(page, command, folder, &wanted, &self.cancel),
            (Some(command), None, _) => capture::of_program(command, folder, &wanted, &self.cancel),
            (_, None, Some(file)) => return self.show_file(step, agent, folder, file, shown),
            _ => match &html {
                Some(html) => capture::of_file(html, &wanted, &self.cancel),
                None => fail("The page was not found."),
            },
        };
        self.check()?;
        let ran = command.is_some();
        let (output, shot) = match seen {
            Ok(seen) => (seen.output, seen.shot),
            Err(Trouble::Stopped) => return Err(Trouble::Stopped),
            Err(error) => (String::new(), Err(error.to_string())),
        };
        let wrote = if output.is_empty() { String::new() } else { format!("\nWhat the program wrote:\n{}", js_end(&output, 2500)) };
        let mut evidence = Evidence { command: command.map(|c| js_start(c, 2000).to_owned()), output: ran.then(|| js_end(&output, 1500).to_owned()), ..Default::default() };
        let shot = match shot {
            Ok(shot) => shot,
            Err(why) => {
                step.end_with(&why, StepState::Failed, evidence);
                return Ok(Taken { ran, ..Taken::none(format!("No picture. {why}{wrote}")) });
            }
        };
        let picture = self.keep_picture("picture.png", shot.png.clone(), shown)?;
        evidence.picture = Some(picture.clone());
        step.end_with(&shot.words, if shot.empty { StepState::Failed } else { StepState::Done }, evidence);
        let mut report = format!("Picture taken: {}.", shot.words);
        if shot.empty {
            report += " It shows one colour and nothing else, so it is no evidence. Either the program draws nothing, or it needs more seconds. If it can’t draw on a hidden desktop, try on_screen.";
        } else if shot.still {
            report += " Nothing in the window changed between the pictures. If something should play or move there, it doesn’t.";
        }
        let image = sees_pictures(agent).then(|| keep_opened(&self.engine.store, &self.room_id, &shot.png, "image/png")).transpose()?;
        report += &look(agent, image.is_some(), shown);
        Ok(Taken { report: report + &wrote, image, ran, proof: (!shot.empty).then_some(picture), ..Default::default() })
    }

    /// A picture that the program saved itself. The app can't tell where it comes from.
    fn show_file(&self, step: crate::run::Step, agent: &ProviderId, folder: &str, file: &str, shown: &str) -> Outcome<Taken> {
        let (bytes, mime) = match files::picture(folder, file) {
            Ok(Some(found)) => found,
            other => {
                step.failed("Not a picture");
                return Ok(Taken::none(format!("No picture. {}", other.err().map_or_else(|| format!("{file} is not there, or it is no PNG, JPEG or WebP picture."), |error| error.to_string()))));
            }
        };
        let picture = self.keep_picture(file, bytes.clone(), shown)?;
        step.end_with(file, StepState::Done, Evidence { picture: Some(picture), ..Default::default() });
        let image = sees_pictures(agent).then(|| keep_opened(&self.engine.store, &self.room_id, &bytes, mime)).transpose()?;
        Ok(Taken { report: format!("The reviewer and the user see {file}. It is no evidence, because the app didn’t take it itself.{}", look(agent, image.is_some(), shown)), image, ..Default::default() })
    }

    fn keep_picture(&self, name: &str, bytes: Vec<u8>, shown: &str) -> Outcome<Picture> {
        // A picture that can't be made smaller is its own small copy.
        let small = capture::small(&bytes).unwrap_or_else(|| bytes.clone());
        let Some(set) = save_images(&self.engine.store, &[from_bytes(name.into(), bytes)?])? else { return fail("The picture could not be kept.") };
        if let Some(folder) = set_folder(&self.engine.store, &set) {
            std::fs::write(folder.join(SMALL), small)?;
        }
        Ok(Picture { set, shows: js_start(shown, 300).into(), ..Default::default() })
    }

    /// The newest pictures of finished work, with the words that go with them.
    pub(crate) fn pictures_to_review(&self, steps: &[WorkStep], reviewer: &ProviderId) -> (Vec<Image>, String) {
        let taken: Vec<(&WorkStep, &Picture)> = after_changes(steps).iter().filter(|s| s.state == StepState::Done).filter_map(|s| Some((s, s.picture.as_ref().filter(|p| !p.set.is_empty())?))).collect();
        let taken = &taken[taken.len().saturating_sub(FOR_REVIEW)..];
        let mut images = Vec::new();
        let mut words = Vec::new();
        for (step, picture) in taken {
            // One that is gone is no reason to stop a review.
            let copy = sees_pictures(reviewer).then(|| set_images(&self.engine.store, &picture.set).ok()?.into_iter().next()).flatten()
                .and_then(|image| keep_opened(&self.engine.store, &self.room_id, &std::fs::read(&image.path).ok()?, &image.mime).ok());
            let by = if step.kind == WorkKind::Command { "Taken by the app" } else { "Saved by the program or the agent, so it may be older than the changes" };
            words.push(format!("- {}Should show: {}. {by}: {}.", if copy.is_some() { format!("Image {}. ", images.len() + 1) } else { String::new() }, picture.shows.trim_end_matches('.'), step.detail.as_deref().unwrap_or_default()));
            images.extend(copy);
        }
        if words.is_empty() {
            return (vec![], String::new());
        }
        let how = if images.is_empty() { "You can’t see them here." } else { "They are attached. Look at each one, and judge what it really shows. If it doesn’t show what it should, the work is not right." };
        (images, format!("Pictures of the finished work. {how}\n{}", words.join("\n")))
    }
}

fn kind_runs(command: Option<&str>, page: Option<&str>) -> bool {
    command.is_some() || page.is_some()
}

fn look(agent: &ProviderId, attached: bool, shown: &str) -> String {
    if attached {
        format!(" It is attached to this result. Look at it before you go on. It should show: {}. Say in your report what you really see, also what is missing or wrong.", shown.trim_end_matches('.'))
    } else {
        format!(" {} can’t be shown pictures here, so say in your report that you did not see it. The user can.", short_label(agent))
    }
}

/// A page that is a file of the project.
fn html_file(folder: &str, page: &str) -> Outcome<std::path::PathBuf> {
    let name = page.to_lowercase();
    if page.contains("://") || ![".html", ".htm", ".svg"].iter().any(|end| name.ends_with(end)) {
        return fail("Only pages on this computer can be pictured, such as http://localhost:3000 or an HTML file of the project.");
    }
    let path = files::project_path(folder, page)?;
    if path.is_file() { Ok(path) } else { fail(format!("{page} was not found in the project.")) }
}
