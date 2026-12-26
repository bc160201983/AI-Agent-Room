//! The Rust rules must answer exactly like the TypeScript ones. `parity.json` comes from `npm run parity:rust`.

use agent_room_core::catalog::*;
use agent_room_core::changes::*;
use agent_room_core::context::*;
use agent_room_core::json;
use agent_room_core::model::*;
use agent_room_core::work::*;
use agent_room_core::workstream::*;
use agent_room_core::autonomy::runs_without_asking;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::LazyLock;

static DATA: LazyLock<Value> = LazyLock::new(|| json::parse(include_str!("parity.json")).unwrap());

fn read<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap()
}

fn rows(value: &Value) -> &Vec<Value> {
    let rows = value.as_array().unwrap();
    assert!(!rows.is_empty());
    rows
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn optional(problem: &str) -> Option<&str> {
    Some(problem).filter(|p| !p.is_empty())
}

#[test]
fn agents_models_and_defaults() {
    for (id, theirs) in DATA["meta"].as_object().unwrap() {
        let ours = meta(&id.as_str().into()).unwrap();
        assert_eq!(json!([ours.label, ours.short_label, ours.supports_cli(), ours.cli_command, ours.cli_install_hint, ours.default_base_url, ours.models]),
            json!([theirs["label"], theirs["shortLabel"], theirs["supportsCli"], theirs["cliCommand"], theirs["cliInstallHint"], theirs["defaultBaseUrl"], theirs["models"]]));
    }
    assert_eq!(DATA["meta"].as_object().unwrap().len(), PROVIDERS.len());
    assert_eq!(serde_json::to_value(default_settings()).unwrap(), DATA["settings"]);
    assert_eq!(serde_json::to_value(empty_costs(7.0.into(), 3.0.into())).unwrap(), DATA["costs"]);
    let roles: Vec<_> = AGENT_ROLES.iter().map(|r| json!({ "id": r.id, "label": r.label, "description": r.description })).collect();
    assert_eq!(json!(roles), DATA["roles"]);
    let efforts: Vec<_> = ReasoningEffort::ALL.iter().map(|e| json!({ "id": e, "label": effort_label(e).0, "shortLabel": effort_label(e).1 })).collect();
    assert_eq!(json!(efforts), DATA["effortNames"]);
    let books: Vec<_> = PLAYBOOKS.iter().map(|b| json!({ "id": b.id, "name": b.name, "description": b.description, "mode": b.mode, "promptTemplate": b.prompt })).collect();
    assert_eq!(json!(books), DATA["playbooks"]);
    let templates: Vec<_> = TEMPLATES.iter().map(|t| json!({ "id": t.id, "title": t.title, "desc": t.desc, "goal": t.goal, "approach": t.approach })).collect();
    assert_eq!(json!(templates), DATA["templates"]);
    for (old, new) in DATA["retired"].as_object().unwrap() {
        assert_eq!(replacement_for(old), new.as_str());
    }
    for row in rows(&DATA["agy"]) {
        assert_eq!(uses_agy(row["path"].as_str()), row["agy"], "{row}");
    }
}

#[test]
fn prices_limits_and_efforts() {
    for row in rows(&DATA["catalog"]) {
        let (id, model): (ProviderId, _) = (read(&row["id"]), text(&row["model"]));
        let (rate, listed) = model_rate(&id, model);
        let theirs = &row["rate"];
        let long = theirs.get("long").map(|l| (l["over"].as_f64().unwrap(), l["input"].as_f64().unwrap(), l["output"].as_f64().unwrap()));
        assert_eq!((Some(rate.input), Some(rate.output), rate.long, listed), (theirs["input"].as_f64(), theirs["output"].as_f64(), long, row["listed"] == true), "{id} {model}");
        assert_eq!(model_output_limit(&id, model), row["limit"], "{id} {model}");
        assert_eq!(price_note(&id, model), row["note"], "{id} {model}");
        for ((input, output), cost) in [(1000.0, 500.0), (300_000.0, 2000.0)].into_iter().zip(rows(&row["costs"])) {
            assert_eq!(Some(estimate_cost_usd(&id, model, &ConnectionMode::Api, input, output, None)), cost.as_f64(), "{id} {model}");
        }
        for case in rows(&row["efforts"]) {
            let (mode, agy): (ConnectionMode, _) = (read(&case["mode"]), case["agy"] == true);
            assert_eq!(json!(effort_levels(&id, &mode, model, agy)), case["levels"], "{id} {model} {mode} {agy}");
            let used: Vec<_> = ReasoningEffort::ALL.iter().map(|saved| effective_effort(&id, &mode, model, saved, agy)).collect();
            assert_eq!(json!(used), case["used"], "{id} {model} {mode} {agy}");
        }
    }
}

#[test]
fn commands_that_run_without_asking() {
    let mut wrong = vec![];
    for row in rows(&DATA["commands"]) {
        let ours: Vec<_> = [Autonomy::Low, Autonomy::Medium, Autonomy::High, Autonomy::Full].iter().map(|level| runs_without_asking(Some(level), text(&row["command"]))).collect();
        if json!(ours) != row["runs"] {
            wrong.push(format!("{} ours {ours:?} theirs {}", row["command"], row["runs"]));
        }
        assert!(!runs_without_asking(None, text(&row["command"])) && !runs_without_asking(Some(&"extreme".into()), text(&row["command"])));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn workstreams() {
    for row in rows(&DATA["branches"]) {
        assert_eq!(branch_problem(text(&row["name"])), optional(text(&row["problem"])), "{row}");
    }
    for row in rows(&DATA["suggested"]) {
        assert_eq!(suggested_branch(text(&row["name"])), row["branch"]);
    }
    for row in rows(&DATA["setups"]) {
        let setup = &row["setup"];
        let agents: Option<Vec<AgentChoice>> = read(&setup["agents"]);
        let branch: Option<WorkstreamBranch> = read(&setup["branch"]);
        let problem = setup_problem(agents.as_deref(), setup["parallel"].as_f64(), branch.as_ref(), setup["check"].as_str());
        assert_eq!(problem.as_deref(), optional(text(&row["problem"])), "{setup}");
    }
    let data = &DATA["stream"];
    let room: Room = read(&data["room"]);
    let stream = room.workstream.as_ref().unwrap();
    assert_eq!(json!(stream_agents(stream)), data["agents"]);
    assert_eq!(json!([stream_parallel(stream, true), stream_parallel(stream, false)]), data["parallel"]);
    assert_eq!(json!([separate_copies(stream, true), separate_copies(stream, false)]), data["separate"]);
    let settings = default_settings();
    let names: Vec<_> = stream.agents.iter().flatten()
        .map(|a| json!([model_name(a), effort_name(a, None, true), effort_name(a, Some(&settings), true), effort_name(a, Some(&settings), false)])).collect();
    assert_eq!(json!(names), data["names"]);
    for (running, theirs) in [true, false].into_iter().zip(rows(&data["stats"])) {
        let ours = workstream_stats(&room, running).unwrap();
        let role = |r: &RoleStats| json!({ "title": r.title, "choice": r.choice, "workMs": r.work_ms as i64, "costUsd": agent_room_core::json::Num(r.cost_usd) });
        assert_eq!(json!({ "total": ours.total, "counts": { "todo": ours.todo, "doing": ours.doing, "blocked": ours.blocked, "done": ours.done },
            "byRole": ours.by_role.iter().map(role).collect::<Vec<_>>(), "costUsd": agent_room_core::json::Num(ours.cost_usd()), "workMs": ours.work_ms() as i64,
            "files": ours.files, "byTask": ours.by_task }), *theirs);
    }
}

#[test]
fn file_changes() {
    for row in rows(&DATA["proposals"]) {
        let proposal: DiffProposal = read(&row["proposal"]);
        assert_eq!(format!("{:?}", change_kind(&proposal)).to_lowercase(), text(&row["kind"]));
        assert_eq!(change_label(&proposal), row["label"]);
        let (added, removed) = change_size(&proposal);
        assert_eq!(json!({ "added": added, "removed": removed }), row["size"]);
        assert_eq!(readable_diff(&proposal), row["text"]);
        assert_eq!(json!(files_after(&["a.ts".into(), "c.ts".into(), "a.ts".into()], &proposal)), row["files"]);
        let issues: Vec<_> = [Some("C:\\p"), Some("C:\\q"), None].into_iter().map(|folder| proposal_folder_issue(folder, &proposal)).collect();
        assert_eq!(json!(issues), row["issues"]);
    }
}

#[test]
fn steps_and_plans() {
    let data = &DATA["steps"];
    let steps: Vec<WorkStep> = read(&data["steps"]);
    let names = |list: Vec<&WorkStep>| list.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    let mut shown = vec![];
    for live in [true, false] {
        for count in [1, 4, 10] {
            shown.push(names(visible_steps(&steps, live, count)));
        }
    }
    assert_eq!(json!(shown), data["visible"]);
    let mut many: Vec<WorkStep> = read(&data["many"]);
    merge_step(&mut many, WorkStep { id: "new".into(), started_at: 10.0.into(), state: StepState::Done, ..Default::default() });
    assert_eq!(json!(names(many.iter().collect())), data["added"]);
    let mut replaced = steps.clone();
    merge_step(&mut replaced, WorkStep { target: "z".into(), finished_at: None, kind: WorkKind::Read, ..steps[2].clone() });
    assert_eq!(json!(replaced), data["replaced"]);
    for row in rows(&data["verbs"]) {
        // The older app still says "Running" for a command that failed or was stopped.
        let ended = row["step"]["kind"] == "command" && (row["state"] == "failed" || row["state"] == "stopped");
        assert_eq!(step_verb(&read(&row["step"]), &read(&row["state"])), if ended { "Ran" } else { text(&row["verb"]) }, "{row}");
    }
    let reported = json!([{ "text": " Do  it ", "status": "completed" }, { "id": "x", "text": "Test", "status": "in_progress", "activeText": "Testing" }, { "text": "", "status": "pending" }, { "text": "?", "status": "odd" }]);
    assert_eq!(json!(make_plan(ProviderId::Claude, PlanSource::Claude, read(&reported), false, 160.0.into())), DATA["plan"]);
    for row in rows(&DATA["commandsShown"]) {
        assert_eq!(visible_command(text(&row["command"])), row["shown"]);
    }
    for row in rows(&DATA["durations"]) {
        assert_eq!(duration(row["ms"].as_f64().unwrap()), row["text"]);
    }
}

fn phase(value: &Value) -> Option<Phase> {
    value.as_str().map(|p| if p == "judge" { Phase::Judge } else { Phase::Answer })
}

fn live_run(value: &Value) -> LiveRun {
    LiveRun {
        id: text(&value["id"]).into(),
        start: value["start"].as_f64().unwrap(),
        status: text(&value["status"]).into(),
        status_at: value["statusAt"].as_f64(),
        agent: read(&value["agent"]),
        text: text(&value["text"]).into(),
        message_id: read(&value["messageId"]),
        phase: phase(&value["phase"]),
        phase_started_at: value["phaseStartedAt"].as_f64(),
        streams: read(&value["streams"]),
        texts: read::<Option<BTreeMap<_, _>>>(&value["texts"]).unwrap_or_default(),
        writers: vec![],
    }
}

#[test]
fn what_agents_are_doing_now() {
    for (i, scene) in rows(&DATA["live"]).iter().enumerate() {
        let (room, run): (Room, _) = (read(&scene["room"]), live_run(&scene["run"]));
        let asking: Vec<_> = scene["asking"].as_array().unwrap().iter().map(|a| (read(&a["providerId"]), a["requestedAt"].as_f64().unwrap())).collect();
        let lines: Vec<_> = live_work(&room, Some(&run), &asking).iter().map(|l| json!({ "agent": l.agent, "text": l.text, "since": l.since as i64 })).collect();
        assert_eq!(json!(lines), scene["lines"], "scene {i}");
        assert_eq!(json!(working_replies(Some(&run), &room)), scene["working"], "scene {i}");
        assert!(live_work(&room, None, &asking).is_empty());
    }
    let mut run = LiveRun { id: "run".into(), start: 100.0, status: String::new(), status_at: None, agent: ProviderId::Claude, text: String::new(), message_id: None,
        phase: None, phase_started_at: None, streams: BTreeMap::new(), texts: BTreeMap::new(), writers: vec![] };
    for row in rows(&DATA["progress"]) {
        let event = &row["event"];
        let words = text(&event["text"]).to_owned();
        match text(&event["type"]) {
            "status" => run.status(words, 77.0),
            _ => run.progress(read(&event["providerId"]), words, read(&event["messageId"]), phase(&event["phase"]), event["at"].as_f64()),
        }
        // Who writes what is new in this app.
        run.writers.clear();
        assert_eq!(run, live_run(&row["run"]), "{event}");
    }
}

#[test]
fn how_full_the_context_is() {
    for row in rows(&DATA["contexts"]) {
        let room: Room = read(&row["room"]);
        assert_eq!(memory_for_prompt(&room.memory), text(&row["memory"]));
        let ours = context_health(&room, row["budget"].as_f64().unwrap());
        let status = match ours.status {
            Fullness::Fresh => "fresh",
            Fullness::Warm => "warm",
            Fullness::Crowded => "crowded",
        };
        let theirs = &row["health"];
        assert_eq!((ours.used_tokens, ours.budget_tokens, ours.ratio), (theirs["usedTokens"].as_f64().unwrap(), theirs["budgetTokens"].as_f64().unwrap(), theirs["ratio"].as_f64().unwrap()));
        assert_eq!(json!([status, ours.active, ours.compacted, ours.has_brief]), json!([theirs["status"], theirs["activeMessageCount"], theirs["compactedMessageCount"], theirs["hasBrief"]]));
    }
}
