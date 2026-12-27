//! Runs GitHub's own program. The user signs in there, so this app never sees a password or a key.

use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::Cancel;
use agent_room_agents::process::{self, Heard, Input, Limits, Start};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

const USUAL: Duration = Duration::from_secs(45);
/// Sending the files of a release can take this long.
const UPLOAD: Duration = Duration::from_secs(3 * 60 * 60);
const SIGN_IN: &str = "GitHub’s program isn’t signed in on this PC. Run gh auth login in a terminal, then try again. If gh works there already, quit this app completely and open it again.";

/// Something to ask of GitHub's program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    pub args: Vec<String>,
    pub input: Vec<u8>,
    /// It sends files, which takes long.
    pub upload: bool,
}

pub trait Gh: Send + Sync {
    /// Whether the program is on this PC.
    fn there(&self) -> bool;
    fn run(&self, call: &Call, cancel: &Cancel) -> Outcome<String>;
    /// Settings with which Git signs in as the program does. Git asks it directly, so this app never sees a key.
    fn for_git(&self) -> Vec<String> {
        vec![]
    }
}

/// The program on this PC, when there is one.
pub enum Program {
    /// The installed one. It is looked for each time, because it can be installed while the app runs.
    Installed,
    /// This one or none, for a test.
    Only(Option<PathBuf>),
}

impl Program {
    fn path(&self) -> Option<PathBuf> {
        match self {
            Program::Installed => agent_room_agents::find::on_path("gh"),
            Program::Only(path) => path.clone().filter(|path| path.is_file()),
        }
    }
}

impl Gh for Program {
    fn there(&self) -> bool {
        self.path().is_some()
    }

    fn for_git(&self) -> Vec<String> {
        let path = self.path().map(|path| path.display().to_string().replace('\\', "/")).filter(|path| !path.contains('\''));
        // The empty one takes away the ways to sign in that Git knows already.
        path.map(|path| vec!["credential.helper=".into(), format!("credential.helper=!'{path}' auth git-credential")]).unwrap_or_default()
    }

    fn run(&self, call: &Call, cancel: &Cancel) -> Outcome<String> {
        let Some(program) = &self.path() else { return fail("The app can’t find GitHub’s program, gh, on this PC. Get it from cli.github.com, then try again.") };
        let limit = if call.upload { UPLOAD } else { USUAL };
        let env = [("GH_PROMPT_DISABLED", "1"), ("GH_NO_UPDATE_NOTIFIER", "1"), ("GH_SPINNER_DISABLED", "1"), ("NO_COLOR", "1"), ("GH_PAGER", ""), process::ONLY_INSTALLED];
        // Directly and never through a shell, so that nothing in a title or a path is read as a command.
        let start = Start { program, args: &call.args, cwd: None, input: call.input.clone(), more_input: false, env: &env, errors: None };
        let mut output = Vec::new();
        let ended = process::run(start, &Limits { total: limit, silent: limit, linger: limit }, cancel, |piece| {
            output.extend_from_slice(piece);
            Heard { answered: false, then: Input::Keep }
        })?;
        if cancel.is_set() {
            return Err(Trouble::Stopped);
        }
        if ended.timed_out {
            return fail("GitHub took too long. Look at the page before you try again, because it may have worked.");
        }
        let output = String::from_utf8_lossy(&output).into_owned();
        if ended.code == Some(0) { Ok(output) } else { fail(problem(&output, &ended.errors)) }
    }
}

/// What went wrong, in words for the user.
fn problem(output: &str, errors: &str) -> String {
    let said = serde_json::from_str::<Value>(output).unwrap_or_default();
    let first = |errors: &Value| {
        let error = errors.as_array()?.first()?;
        error.as_str().map(str::to_owned).or_else(|| Some(error["message"].as_str()?.to_owned()))
    };
    let detail = first(&said["errors"]);
    let main = said["message"].as_str().map(str::to_owned);
    let all = format!("{} {} {errors}", main.as_deref().unwrap_or_default(), detail.as_deref().unwrap_or_default());
    let has = |words: &[&str]| words.iter().any(|word| all.contains(word));
    if has(&["HTTP 401", "Bad credentials", "gh auth login", "not logged in"]) {
        return SIGN_IN.into();
    }
    if has(&["rate limit", "abuse detection"]) {
        return "GitHub asks to wait a little before the next request. Try again in a few minutes.".into();
    }
    if has(&["no such host", "dial tcp", "error connecting", "connection refused", "network is unreachable", "TLS handshake"]) {
        return "This PC can’t reach GitHub right now.".into();
    }
    if has(&["Resource not accessible", "Must have admin rights", "HTTP 403"]) && detail.is_none() {
        return "The account that is signed in on this PC may not do that in this project.".into();
    }
    match (main, detail) {
        (Some(main), Some(detail)) if main == "Validation Failed" => format!("GitHub said no: {detail}"),
        (Some(main), Some(detail)) if main != detail => format!("GitHub said no: {}: {detail}", main.trim_end_matches('.')),
        (Some(text), _) | (None, Some(text)) if text == "Not Found" => "GitHub can’t find this, or the account signed in on this PC may not see it.".into(),
        (Some(text), _) | (None, Some(text)) => format!("GitHub said no: {text}"),
        (None, None) => {
            let text = errors.trim().lines().next().unwrap_or_default().trim_start_matches("gh: ").trim();
            if text.is_empty() { "GitHub’s program ended with a problem and didn’t say which.".into() } else { format!("GitHub said no: {text}") }
        }
    }
}

fn api(gh: &dyn Gh, args: &[&str], input: Option<&Value>, cancel: &Cancel) -> Outcome<Value> {
    let mut args: Vec<String> = std::iter::once("api").chain(args.iter().copied()).map(str::to_owned).collect();
    if input.is_some() {
        args.extend(["--input".into(), "-".into()]);
    }
    let text = gh.run(&Call { args, input: input.map(|value| value.to_string().into_bytes()).unwrap_or_default(), upload: false }, cancel)?;
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    agent_room_core::json::parse(&text).map_err(|_| Trouble::Message("GitHub sent an answer this app can’t read.".into()))
}

/// Reads from GitHub.
pub fn ask(gh: &dyn Gh, query: &str, variables: Value) -> Outcome<Value> {
    let mut answer = api(gh, &["graphql"], Some(&json!({ "query": query, "variables": variables })), &Cancel::new())?;
    let data = answer["data"].take();
    if data.is_null() { fail(problem(&answer.to_string(), "")) } else { Ok(data) }
}

pub fn get(gh: &dyn Gh, path: &str) -> Outcome<Value> {
    api(gh, &[path], None, &Cancel::new())
}

/// Changes something on GitHub.
pub fn send(gh: &dyn Gh, method: &str, path: &str, body: &Value) -> Outcome<Value> {
    api(gh, &["-X", method, path], Some(body), &Cancel::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_went_wrong_in_plain_words() {
        assert_eq!(problem("", "To get started with GitHub CLI, please run:  gh auth login"), SIGN_IN);
        assert_eq!(problem(r#"{"message":"Bad credentials","status":"401"}"#, "gh: Bad credentials (HTTP 401)"), SIGN_IN);
        assert!(problem("", "error connecting to api.github.com\ncheck your internet connection").contains("can’t reach GitHub"));
        assert!(problem(r#"{"message":"Not Found"}"#, "gh: Not Found (HTTP 404)").contains("can’t find this"));
        assert_eq!(problem(r#"{"message":"Validation Failed","errors":[{"resource":"PullRequest","message":"No commits between main and x"}]}"#, "gh: Validation Failed (HTTP 422)"), "GitHub said no: No commits between main and x");
        assert_eq!(problem(r#"{"data":{"repository":null},"errors":[{"message":"Could not resolve to a Repository with the name 'a/b'."}]}"#, ""), "GitHub said no: Could not resolve to a Repository with the name 'a/b'.");
        assert!(problem(r#"{"message":"Resource not accessible by integration"}"#, "HTTP 403").contains("may not do that"));
        assert_eq!(problem("", "a release with the same tag name already exists: v1"), "GitHub said no: a release with the same tag name already exists: v1");
        assert!(problem("", "").contains("didn’t say which"));
    }
}
