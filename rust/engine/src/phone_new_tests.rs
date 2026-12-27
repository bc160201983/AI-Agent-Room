use super::*;
use agent_room_core::catalog::default_settings;
use std::fs;

fn settings() -> AppSettings {
    let mut settings = default_settings();
    for (id, cfg) in &mut settings.providers {
        cfg.enabled = matches!(id, ProviderId::Claude | ProviderId::Gemini);
        cfg.mode = ConnectionMode::Cli;
    }
    let gemini = settings.providers.get_mut(&ProviderId::Gemini).unwrap();
    (gemini.model, gemini.reasoning_effort) = ("gemini-4-neon-high".into(), ReasoningEffort::Medium);
    gemini.cli_path = Some("C:/agy/agy.exe".into());
    settings.picker_models = Some([(ProviderId::Gemini, ["gemini-4-neon-high", "gemini-4-neon-low", "gemini-4-carbon-high", "default"].map(str::to_owned).to_vec())].into());
    settings
}

fn room(id: &str, folder: &Path, at: f64) -> Arc<Room> {
    Arc::new(Room { id: id.into(), workspace_path: Some(folder.to_string_lossy().into_owned()), updated_at: at.into(), ..Default::default() })
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn names(value: &Value) -> Vec<&str> {
    value["folders"].as_array().unwrap().iter().map(|row| row["name"].as_str().unwrap()).collect()
}

/// A repository with a commit on the branch main.
fn repository(folder: &Path) {
    let run = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(folder).args(args).output().unwrap().status.success(), "{args:?}");
    run(&["init", "-b", "main"]);
    run(&["-c", "user.name=A", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", "One"]);
}

#[test]
fn offers_connected_agents_each_model_once_and_the_projects_that_are_there() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("old"), dir.path().join("new"));
    [&old, &new].iter().for_each(|folder| fs::create_dir(folder).unwrap());
    let rooms = [room("a", &old, 1.0), room("b", &new, 9.0), room("c", &old, 3.0), room("d", &dir.path().join("gone"), 20.0), Arc::new(Room::default())];
    let mut settings = settings();
    settings.default_lead = ProviderId::ChatGpt;
    let found = choices(&settings, &rooms);
    assert_eq!(found["projects"], json!([text(&new), text(&old)]));
    // The usual lead isn't connected, so the first agent that is stands in, as in the window.
    assert_eq!((&found["lead"], &found["judge"], &found["most"]), (&json!("claude"), &json!("gemini"), &json!(4)));
    assert_eq!(found["pipeline"].as_array().unwrap().len(), 3);
    assert_eq!(found["levels"].as_array().unwrap().iter().map(|level| &level["id"]).collect::<Vec<_>>(), ["low", "medium", "high", "full"]);
    let agents = found["agents"].as_array().unwrap();
    assert_eq!(agents.iter().map(|agent| &agent["agent"]).collect::<Vec<_>>(), ["claude", "gemini"]);
    let models = agents[1]["models"].as_array().unwrap();
    assert_eq!(models.iter().map(|m| (m["id"].as_str().unwrap(), m["name"].as_str().unwrap())).collect::<Vec<_>>(), [("gemini-4-neon-high", "gemini-4-neon"), ("gemini-4-carbon-high", "gemini-4-carbon"), ("default", "default")]);
    assert_eq!((&agents[1]["effort"], &models[0]["own"], &models[0]["efforts"]), (&json!("medium"), &json!("high"), &json!(["low", "medium", "high", "xhigh"])));
    assert!(models[2].get("own").is_none() && models[2]["efforts"][0] == "default");
    // Claude's names never end in an effort.
    assert!(agents[0]["models"].as_array().unwrap().iter().all(|m| m["id"] == m["name"] && m.get("own").is_none()));
}

#[test]
fn lists_folders_and_never_files_or_hidden_ones() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["Web shop", "api", ".git", "$old", ".ssh"] {
        fs::create_dir(dir.path().join(name)).unwrap();
    }
    fs::write(dir.path().join("passwords.txt"), "x").unwrap();
    let found = folders(&text(dir.path())).unwrap();
    assert_eq!((names(&found), &found["path"], &found["parent"]), (vec!["api", "Web shop"], &json!(text(dir.path())), &json!(text(dir.path().parent().unwrap()))));
    assert!(!found.to_string().contains("passwords") && found.get("more").is_none());
    assert_eq!(found["folders"][0]["path"], json!(text(&dir.path().join("api"))));
    for n in 0..MOST {
        fs::create_dir(dir.path().join(format!("many {n}"))).unwrap();
    }
    let found = folders(&text(dir.path())).unwrap();
    assert_eq!((names(&found).len(), &found["more"]), (MOST, &json!(2)));
    // The start has the user's own folder and every drive.
    let start = folders("").unwrap();
    assert!(names(&start).contains(&"Home") && names(&start).contains(&if cfg!(windows) { "C:\\" } else { "/" }) && start.get("parent").is_none());
    for bad in ["shop", "..", &text(&dir.path().join("api").join("..")), &text(&dir.path().join("gone")), &text(&dir.path().join("passwords.txt")), "//server/share", r"\\server\share", r"\\?\UNC\server\share"] {
        assert!(folders(bad).is_err(), "{bad}");
    }
}

#[test]
fn says_what_git_can_do_in_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(about(&text(dir.path()), &[]).unwrap(), json!({ "path": text(dir.path()), "repo": false, "commits": false, "github": false }));
    repository(dir.path());
    assert_eq!(about(&text(dir.path()), &[]).unwrap(), json!({ "path": text(dir.path()), "repo": true, "commits": true, "branch": "main", "github": false }));
}

fn ask(input: Value, goal: &str, rooms: &[Arc<Room>]) -> Result<New, String> {
    read(input.as_object().unwrap(), goal, &settings(), rooms)
}

fn with(mut base: Value, more: Value) -> Value {
    base.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    base
}

#[test]
fn reads_a_workstream_and_checks_it_like_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain");
    let shop = dir.path().join("shop");
    [&plain, &shop].iter().for_each(|folder| fs::create_dir(folder).unwrap());
    repository(&shop);
    let claude = json!({ "agent": "claude", "model": "claude-opus-5-6", "effort": "high" });
    let gemini = json!({ "agent": "gemini", "model": "gemini-4-neon-high", "effort": "low" });
    let base = json!({ "workstream": true, "folder": text(&shop), "orchestrator": claude, "agents": [claude, gemini], "parallel": 3, "check": " npm test ", "autonomy": "medium", "branch": { "mode": "local", "name": " fix-cart " } });
    let Ok(New::Stream(setup)) = ask(base.clone(), "Fix the cart", &[]) else { panic!("{:?}", ask(base, "Fix the cart", &[])) };
    let choice = |id: ProviderId, model: &str, reasoning_effort| AgentChoice { provider_id: id, model: model.into(), reasoning_effort, ..Default::default() };
    assert_eq!(*setup, WorkstreamSetup {
        workspace_path: Some(text(&shop)),
        goal: "Fix the cart".into(),
        orchestrator: choice(ProviderId::Claude, "claude-opus-5-6", ReasoningEffort::High),
        agents: vec![choice(ProviderId::Claude, "claude-opus-5-6", ReasoningEffort::High), choice(ProviderId::Gemini, "gemini-4-neon-high", ReasoningEffort::Low)],
        parallel: 3,
        check: "npm test".into(),
        autonomy: Autonomy::Medium,
        branch: Some(WorkstreamBranch { mode: BranchMode::Local, name: Some("fix-cart".into()), ..Default::default() }),
        rules: Some(StreamRules { review: true, ..usual_rules() }),
        ..Default::default()
    });
    // Alone, an agent has nobody to review its work, and commands ask unless the phone says otherwise.
    let Ok(New::Stream(alone)) = ask(with(base.clone(), json!({ "agents": [claude], "autonomy": "wild", "branch": null, "parallel": null, "readOnly": true })), "Look", &[]) else { panic!() };
    assert!(!alone.rules.unwrap().review && alone.autonomy == Autonomy::Low && alone.parallel == DECIDES && alone.read_only && alone.branch.unwrap().mode == BranchMode::Current);
    // Older phones send a 1 that nobody chose.
    for (more, at_once) in [(json!({ "parallel": 1 }), DECIDES), (json!({ "parallel": 1, "fixed": true }), 1), (json!({ "parallel": 2 }), 2)] {
        let Ok(New::Stream(setup)) = ask(with(base.clone(), more), "Look", &[]) else { panic!() };
        assert_eq!(setup.parallel, at_once);
    }
    // Without Git no number is possible yet, so it is left to the orchestrator.
    let Ok(New::Stream(slow)) = ask(with(base.clone(), json!({ "folder": text(&plain), "branch": null })), "Look", &[]) else { panic!() };
    assert_eq!(slow.parallel, DECIDES);

    for (more, goal, words) in [
        (json!({}), "", "goal"),
        (json!({ "folder": "" }), "Go", "Choose the folder"),
        (json!({ "folder": text(&dir.path().join("gone")) }), "Go", "no longer on the PC"),
        (json!({ "folder": if cfg!(windows) { "//server/share" } else { "share" } }), "Go", "Choose a folder on this PC"),
        (json!({ "orchestrator": { "agent": "chatgpt", "model": "gpt-6.3-astra" } }), "Go", "ChatGPT isn’t connected"),
        (json!({ "orchestrator": { "agent": "claude", "model": "--dangerous" } }), "Go", "no longer offers"),
        (json!({ "orchestrator": null }), "Go", "Choose an agent"),
        (json!({ "agents": [] }), "Go", "at least one agent"),
        (json!({ "parallel": 9 }), "Go", "from 1 to 4"),
        (json!({ "check": "x".repeat(501) }), "Go", "shorter check"),
        (json!({ "branch": { "mode": "local", "name": "a b" } }), "Go", "Branch names"),
        (json!({ "branch": { "mode": "local" } }), "Go", "Name the branch"),
        (json!({ "branch": { "mode": "github", "name": "x" } }), "Go", "no origin"),
        (json!({ "folder": text(&plain) }), "Go", "needs a Git repository"),
    ] {
        let said = ask(with(base.clone(), more), goal, &[]).unwrap_err();
        assert!(said.contains(words), "{said}");
    }
}

#[test]
fn reads_a_room_with_or_without_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let made = ask(json!({ "folder": text(dir.path()), "readOnly": true, "mode": "council", "lead": "gemini", "runCommands": true }), "", &[room("a", dir.path(), 1.0)]).unwrap();
    assert_eq!(made, New::Room { folder: Some(text(dir.path())), read_only: true, mode: CollaborationMode::Council, lead: ProviderId::Gemini, run_commands: true });
    let made = ask(json!({ "lead": "claude", "mode": "new one" }), "Hello", &[]).unwrap();
    assert_eq!(made, New::Room { folder: None, read_only: false, mode: CollaborationMode::Lead, lead: ProviderId::Claude, run_commands: false });
    assert!(ask(json!({ "lead": "chatgpt" }), "", &[]).unwrap_err().contains("ChatGPT isn’t connected"));
    assert!(ask(json!({ "lead": "somebody" }), "", &[]).is_err() && ask(json!({}), "", &[]).is_err());
}
