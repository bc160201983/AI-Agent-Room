//! Workstream setup, tasks and figures. Mirrors `shared/workstream.ts`.

use crate::catalog::{effective_effort, effort_label, pattern, short_label};
use crate::changes::current_path;
use crate::json::total;
use crate::model::*;
use std::collections::BTreeSet;

pub struct TemplateInfo {
    pub id: WorkstreamTemplate,
    pub title: &'static str,
    pub desc: &'static str,
    /// Suggested text for the goal.
    pub goal: &'static str,
    /// How the orchestrator should plan this kind of work.
    pub approach: &'static str,
}

pub static TEMPLATES: [TemplateInfo; 5] = [
    TemplateInfo {
        id: WorkstreamTemplate::General,
        title: "General work",
        desc: "Build a feature, fix something or tidy up. Good for most work.",
        goal: "",
        approach: "Plan only as many tasks as the goal needs. A small change may need one task and a check.",
    },
    TemplateInfo {
        id: WorkstreamTemplate::Quality,
        title: "Quality and risk check",
        desc: "Looks through the project for bugs and risks, then fixes them.",
        goal: "Find the most important bugs, security risks and missing tests in this project. Fix the ones you can confirm.",
        approach: "First find problems and confirm each one in the code. Then fix them one at a time, most serious first, and add a test where the project has tests. List anything you could not confirm instead of changing it.",
    },
    TemplateInfo {
        id: WorkstreamTemplate::Project,
        title: "Big project",
        desc: "Plans a large piece of work in stages and carries it through to the end.",
        goal: "",
        approach: "Split the work into stages that each leave the project working. Do the foundations first. Check the build and tests after each stage, before starting the next one.",
    },
    TemplateInfo {
        id: WorkstreamTemplate::Research,
        title: "Research",
        desc: "Answers a question about the project and keeps a record of what it learned.",
        goal: "",
        approach: "Turn the question into things that can be checked. Give each one its own task and write down the evidence. Do not change the project’s code unless the goal asks for it. Finish with the answer, how sure you are, and what is still unknown.",
    },
    TemplateInfo {
        id: WorkstreamTemplate::Custom,
        title: "Custom",
        desc: "Start from an empty goal and decide everything yourself.",
        goal: "",
        approach: "Follow the goal as written.",
    },
];

pub fn template_info(id: &WorkstreamTemplate) -> &'static TemplateInfo {
    TEMPLATES.iter().find(|t| t.id == *id).unwrap_or(&TEMPLATES[0])
}

pub fn task_name(task: &WorkstreamTask) -> String {
    format!("TASK-{}", *task.number)
}

pub const MAX_PARALLEL: u32 = 4;

/// Stands for a choice of its own instead of a number of agents: the orchestrator decides how many work at once.
pub const DECIDES: u32 = 0;

/// The agents allowed to take tasks, one per agent, with the first as the main one.
pub fn stream_agents(stream: &Workstream) -> Vec<&AgentChoice> {
    let mut list: Vec<&AgentChoice> = match &stream.agents {
        Some(agents) if !agents.is_empty() => agents.iter().collect(),
        _ => vec![&stream.agent],
    };
    let mut seen = BTreeSet::new();
    list.retain(|choice| seen.insert(&choice.provider_id));
    list
}

/// What a saved number of agents means. A 1 that the user didn't choose is from when that was the default.
pub fn at_once(number: f64, fixed: bool) -> u32 {
    let number = number.floor().clamp(1.0, f64::from(MAX_PARALLEL)) as u32;
    if number == 1 && !fixed { DECIDES } else { number }
}

/// How many agents the user lets work at once, or `DECIDES`.
pub fn stream_at_once(stream: &Workstream) -> u32 {
    at_once(stream.parallel.map_or(1.0, |n| *n), stream.fixed == Some(true))
}

/// The most agents that work at once. More than one needs a separate copy for each, so only Git repositories get it.
pub fn stream_parallel(stream: &Workstream, git: bool) -> u32 {
    match stream_at_once(stream) {
        _ if !git => 1,
        DECIDES => MAX_PARALLEL,
        number => number,
    }
}

/// Each task works in its own copy and goes in only after its check when several agents work at once or a check is set.
pub fn separate_copies(stream: &Workstream, git: bool) -> bool {
    git && (stream_parallel(stream, git) > 1 || stream.check.as_deref().is_some_and(|c| !c.trim().is_empty()))
}

pub fn suggested_branch(name: &str) -> String {
    pattern!(NOT_SLUG, r"[^a-z0-9]+");
    let slug = NOT_SLUG.replace_all(&name.to_lowercase(), "-").trim_matches('-').chars().take(40).collect::<String>();
    format!("workstream/{}", if slug.is_empty() { "work" } else { &slug })
}

/// Git's own rules for branch names, so a bad name is caught before anything is made.
pub fn branch_problem(name: &str) -> Option<&'static str> {
    pattern!(BAD_BRANCH, r"[\s~^:?*\[\\\x00-\x1f\x7f]|\.\.|@\{|//|^[-/.]|[/.]$|\.lock$|^@$");
    let value = name.trim();
    if value.is_empty() {
        return Some("Name the branch.");
    }
    if value.encode_utf16().count() > 100 {
        return Some("Use a shorter branch name.");
    }
    (BAD_BRANCH.is_match(value) || value.split('/').any(|part| part.starts_with('.')))
        .then_some("Branch names can’t have spaces or ~ ^ : ? * [ \\, start with - or ., or end with / or .lock.")
}

/// Checks a new workstream's choices, in the window and again before it is saved. `parallel` is only a number the user
/// chose.
pub fn setup_problem(agents: Option<&[AgentChoice]>, parallel: Option<f64>, branch: Option<&WorkstreamBranch>, check: Option<&str>) -> Option<String> {
    if agents.is_some_and(<[_]>::is_empty) {
        return Some("Allow at least one agent to take tasks.".into());
    }
    if parallel.is_some_and(|n| n.fract() != 0.0 || !(1.0..=f64::from(MAX_PARALLEL)).contains(&n)) {
        return Some(format!("Choose from 1 to {MAX_PARALLEL} agents at once."));
    }
    if check.is_some_and(|c| c.encode_utf16().count() > 500) {
        return Some("Use a shorter check command.".into());
    }
    let branch = branch.filter(|b| b.mode != BranchMode::Current)?;
    branch_problem(branch.name.as_deref().unwrap_or_default()).map(str::to_owned)
}

pub fn model_name(choice: &AgentChoice) -> String {
    let model = choice.model.trim();
    let agent = short_label(&choice.provider_id);
    if model.is_empty() || model == "default" { agent.to_owned() } else { format!("{agent} · {model}") }
}

/// The effort an agent choice runs at. With the settings, that is the level its model can use.
pub fn effort_name(choice: &AgentChoice, settings: Option<&AppSettings>, agy: bool) -> String {
    let level = match settings.and_then(|s| s.providers.get(&choice.provider_id)) {
        Some(cfg) => effective_effort(&choice.provider_id, &cfg.mode, &choice.model, &choice.reasoning_effort, agy),
        None => choice.reasoning_effort.clone(),
    };
    if level == ReasoningEffort::Default || !level.known() { String::new() } else { effort_label(&level).1.to_owned() }
}

/// The app's settings with one agent switched to the model this workstream uses.
pub fn with_choice(settings: &AppSettings, choice: &AgentChoice) -> AppSettings {
    let mut next = settings.clone();
    if let Some(cfg) = next.providers.get_mut(&choice.provider_id) {
        cfg.model = choice.model.clone();
        cfg.reasoning_effort = choice.reasoning_effort.clone();
    }
    next
}

/// A task only counts as in progress while the workstream is actually running.
pub fn task_state(task: &WorkstreamTask, running: bool) -> TaskStatus {
    if task.status == TaskStatus::Doing && !running { TaskStatus::Todo } else { task.status.clone() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoleStats {
    pub title: &'static str,
    pub choice: AgentChoice,
    pub work_ms: f64,
    pub cost_usd: f64,
}

/// Figures for the Insights view, worked out from the saved messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkstreamStats {
    pub total: usize,
    pub todo: usize,
    pub doing: usize,
    pub blocked: usize,
    pub done: usize,
    pub by_role: [RoleStats; 2],
    pub files: usize,
    /// The tasks that cost the most, at most 10.
    pub by_task: Vec<WorkstreamTask>,
}

impl WorkstreamStats {
    pub fn cost_usd(&self) -> f64 {
        total(self.by_role.iter().map(|r| r.cost_usd))
    }

    pub fn work_ms(&self) -> f64 {
        total(self.by_role.iter().map(|r| r.work_ms))
    }
}

pub fn workstream_stats(room: &Room, running: bool) -> Option<WorkstreamStats> {
    // The figures also show while the orchestrator is switched off.
    let stream = room.board()?;
    let count = |status: TaskStatus| stream.tasks.iter().filter(|t| task_state(t, running) == status).count();
    let role = |title, choice: &AgentChoice, part: StreamPart| {
        let written = || room.messages.iter().filter(|m| m.workstream.as_ref().is_some_and(|w| w.by == part));
        RoleStats {
            title,
            choice: choice.clone(),
            work_ms: total(written().filter_map(|m| m.duration_ms).map(|n| *n)),
            cost_usd: total(written().filter_map(|m| m.cost_usd).map(|n| *n)),
        }
    };
    let mut by_task: Vec<_> = stream.tasks.iter().filter(|t| *t.cost_usd > 0.0).cloned().collect();
    by_task.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    by_task.truncate(10);
    Some(WorkstreamStats {
        total: stream.tasks.len(),
        todo: count(TaskStatus::Todo),
        doing: count(TaskStatus::Doing),
        blocked: count(TaskStatus::Blocked),
        done: count(TaskStatus::Done),
        by_role: [role("Orchestrator", &stream.orchestrator, StreamPart::Orchestrator), role("Agent", &stream.agent, StreamPart::Agent)],
        files: room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Applied).map(current_path).collect::<BTreeSet<_>>().len(),
        by_task,
    })
}
