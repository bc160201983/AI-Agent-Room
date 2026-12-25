//! What is on GitHub, in the form that the window and the phone show it in.

use super::gh::{Gh, ask, get};
use crate::trouble::{Outcome, fail, pattern};
use agent_room_core::context::js_start;
use agent_room_core::json::Num;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A longer text is cut, and the page links to all of it.
const BODY: usize = 60_000;
const PATCH: usize = 40_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    /// Six digits, without a # before them.
    #[serde(default)]
    pub color: String,
}

/// An issue in a list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueLine {
    pub number: u64,
    pub title: String,
    pub by: String,
    pub at: Num,
    pub open: bool,
    /// Why it was closed: completed, not_planned or duplicate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub labels: Vec<Label>,
    pub comments: u64,
    /// When something was last said in it, and by whom.
    pub last: Num,
    pub last_by: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub by: String,
    pub at: Num,
    pub body: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Issue {
    #[serde(flatten)]
    pub line: IssueLine,
    pub url: String,
    pub body: String,
    pub said: Vec<Comment>,
    /// Older comments that were left out.
    pub earlier: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Standing {
    #[default]
    None,
    Running,
    Passed,
    Failed,
}

/// A pull request in a list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PullLine {
    pub number: u64,
    pub title: String,
    pub by: String,
    pub at: Num,
    pub open: bool,
    pub merged: bool,
    pub draft: bool,
    pub branch: String,
    pub base: String,
    pub checks: Standing,
    pub comments: u64,
    pub last: Num,
    pub last_by: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub name: String,
    pub state: Standing,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    pub by: String,
    pub at: Num,
    /// approved, changes_requested, commented or dismissed.
    pub state: String,
    pub body: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changed {
    pub path: String,
    pub added: u64,
    pub removed: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Named {
    pub number: u64,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fit {
    /// GitHub is still working it out.
    #[default]
    Unknown,
    Clean,
    Conflicts,
    /// A rule of the project is in the way, such as a missing review.
    Blocked,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pull {
    #[serde(flatten)]
    pub line: PullLine,
    pub url: String,
    pub body: String,
    /// The commit that was looked at. Only this one is merged.
    pub head: String,
    pub fit: Fit,
    pub added: u64,
    pub removed: u64,
    pub count: u64,
    pub files: Vec<Changed>,
    pub parts: Vec<Check>,
    pub reviews: Vec<Review>,
    pub fixes: Vec<Named>,
    pub said: Vec<Comment>,
    pub earlier: u64,
}

/// A changed file with its lines.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Patch {
    pub path: String,
    /// added, removed, modified or renamed.
    pub status: String,
    pub added: u64,
    pub removed: u64,
    pub patch: String,
    pub cut: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub downloads: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub at: Num,
    pub draft: bool,
    pub pre: bool,
    pub latest: bool,
    pub downloads: u64,
    pub files: Vec<Asset>,
    pub url: String,
    pub body: String,
}

/// Everything the lists of a project show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Overview {
    /// The account on this PC.
    pub me: String,
    pub about: String,
    pub url: String,
    pub private: bool,
    pub may_write: bool,
    pub branch: String,
    pub branches: Vec<String>,
    pub stars: u64,
    pub forks: u64,
    /// The ways to merge that the project allows, the usual one first.
    pub ways: Vec<String>,
    pub labels: Vec<Label>,
    pub issues: Vec<IssueLine>,
    pub issue_count: u64,
    pub pulls: Vec<PullLine>,
    pub pull_count: u64,
    pub releases: Vec<Release>,
    /// When this was read.
    pub at: Num,
}

/// A project of the user, to choose from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub repo: String,
    pub about: String,
    pub private: bool,
}

/// What to look for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Which {
    #[default]
    Open,
    Closed,
    All,
}

// --- Reading an answer

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn time(value: &Value) -> Num {
    Num(value.as_str().and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok()).map_or(0.0, |at| at.timestamp_millis() as f64))
}

/// GitHub names nobody when the account is gone.
fn author(value: &Value) -> String {
    value["author"]["login"].as_str().or_else(|| value["user"]["login"].as_str()).unwrap_or("ghost").to_owned()
}

fn nodes(value: &Value) -> impl Iterator<Item = &Value> {
    value["nodes"].as_array().into_iter().flatten().filter(|node| !node.is_null())
}

/// Takes HTML out of a text that is otherwise Markdown. A picture becomes a link, so nothing loads by itself from a
/// place that a stranger chose.
pub fn plain(body: &str) -> String {
    pattern!(NOTE, r"(?s)<!--.*?-->");
    pattern!(PICTURE, r#"(?is)<img\b[^>]*?\bsrc\s*=\s*["']?(https?://[^"'\s>]+)[^>]*>"#);
    pattern!(SHOWN, r"!\[([^\]\n]*)\]\((https?://[^)\s]+)[^)\n]*\)");
    pattern!(BREAK, r"(?i)<br\s*/?>|</(?:p|div|summary|tr|h[1-6])>|<details\b[^<>]*>");
    pattern!(TAG, r#"(?i)</?(?:a|b|i|p|div|span|details|summary|sub|sup|kbd|center|picture|source|table|thead|tbody|tr|td|th|h[1-6]|strong|em|u|s|font|img|video|hr)\b[^<>]*>"#);
    pattern!(BLANK, r"\n{3,}");
    let body = body.replace("\r\n", "\n");
    let body = NOTE.replace_all(&body, "");
    let body = PICTURE.replace_all(&body, "[Picture]($1)");
    let body = SHOWN.replace_all(&body, |found: &regex::Captures| {
        let name = found[1].trim();
        if name.is_empty() || name.eq_ignore_ascii_case("image") { format!("[Picture]({})", &found[2]) } else { format!("[Picture: {name}]({})", &found[2]) }
    });
    let body = BREAK.replace_all(&body, "\n");
    let body = TAG.replace_all(&body, "");
    let body = BLANK.replace_all(body.trim(), "\n\n").into_owned();
    if body.len() <= BODY { body } else { format!("{}\n\n…", js_start(&body, BODY)) }
}

fn last(node: &Value, by: &str, at: Num) -> (Num, String) {
    match nodes(&node["comments"]).last() {
        Some(said) => (time(&said["createdAt"]), author(said)),
        None => (at, by.to_owned()),
    }
}

fn labels(value: &Value) -> Vec<Label> {
    nodes(value).map(|label| Label { name: text(&label["name"]), color: text(&label["color"]) }).collect()
}

fn issue_line(node: &Value) -> IssueLine {
    let (by, at) = (author(node), time(&node["createdAt"]));
    let (last, last_by) = last(node, &by, at);
    IssueLine {
        number: count(&node["number"]),
        title: text(&node["title"]),
        open: node["state"] == "OPEN",
        reason: node["stateReason"].as_str().filter(|_| node["state"] != "OPEN").map(str::to_lowercase),
        labels: labels(&node["labels"]),
        comments: count(&node["comments"]["totalCount"]),
        by,
        at,
        last,
        last_by,
    }
}

fn standing(state: &Value) -> Standing {
    match state.as_str().unwrap_or_default() {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => Standing::Passed,
        "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "STALE" => Standing::Failed,
        "" => Standing::None,
        _ => Standing::Running,
    }
}

fn pull_line(node: &Value) -> PullLine {
    let (by, at) = (author(node), time(&node["createdAt"]));
    let (last, last_by) = last(node, &by, at);
    let rollup = nodes(&node["commits"]).last().map_or(Standing::None, |commit| standing(&commit["commit"]["statusCheckRollup"]["state"]));
    PullLine {
        number: count(&node["number"]),
        title: text(&node["title"]),
        open: node["state"] == "OPEN",
        merged: node["state"] == "MERGED",
        draft: node["isDraft"] == true,
        branch: text(&node["headRefName"]),
        base: text(&node["baseRefName"]),
        checks: rollup,
        comments: count(&node["comments"]["totalCount"]),
        by,
        at,
        last,
        last_by,
    }
}

fn said(value: &Value) -> (Vec<Comment>, u64) {
    let shown: Vec<Comment> = nodes(value).map(|node| Comment { by: author(node), at: time(&node["createdAt"]), body: plain(node["body"].as_str().unwrap_or_default()) }).collect();
    let earlier = count(&value["totalCount"]).saturating_sub(shown.len() as u64);
    (shown, earlier)
}

fn release(node: &Value) -> Release {
    let files: Vec<Asset> = nodes(&node["releaseAssets"]).map(|file| Asset { name: text(&file["name"]), size: count(&file["size"]), downloads: count(&file["downloadCount"]) }).collect();
    let at = if node["publishedAt"].is_null() { &node["createdAt"] } else { &node["publishedAt"] };
    Release {
        tag: text(&node["tagName"]),
        name: text(&node["name"]),
        at: time(at),
        draft: node["isDraft"] == true,
        pre: node["isPrerelease"] == true,
        latest: node["isLatest"] == true,
        downloads: files.iter().map(|file| file.downloads).sum(),
        url: text(&node["url"]),
        body: plain(node["description"].as_str().unwrap_or_default()),
        files,
    }
}

// --- Asking

const ISSUE: &str = "fragment I on Issue{number title createdAt state stateReason author{login} labels(first:100){nodes{name color}} comments(last:1){totalCount nodes{createdAt author{login}}}}";
const PULL: &str = "fragment P on PullRequest{number title createdAt state isDraft headRefName baseRefName author{login} comments(last:1){totalCount nodes{createdAt author{login}}} commits(last:1){nodes{commit{statusCheckRollup{state}}}}}";

fn parts(repo: &str) -> (&str, &str) {
    repo.split_once('/').unwrap_or((repo, ""))
}

fn about(repo: &str, more: Value) -> Value {
    let (owner, name) = parts(repo);
    let mut all = json!({ "owner": owner, "name": name });
    if let (Value::Object(all), Value::Object(more)) = (&mut all, more) {
        all.extend(more);
    }
    all
}

/// The projects this account can write to, the ones changed last first.
pub fn mine(gh: &dyn Gh) -> Outcome<Vec<Choice>> {
    let query = "query Mine{viewer{repositories(first:100,ownerAffiliations:[OWNER,COLLABORATOR,ORGANIZATION_MEMBER],orderBy:{field:PUSHED_AT,direction:DESC}){nodes{nameWithOwner description isPrivate isArchived}}}}";
    let data = ask(gh, query, json!({}))?;
    Ok(nodes(&data["viewer"]["repositories"]).filter(|node| node["isArchived"] != true).map(|node| Choice { repo: text(&node["nameWithOwner"]), about: text(&node["description"]), private: node["isPrivate"] == true }).collect())
}

/// The account that is signed in on this PC.
pub fn me(gh: &dyn Gh) -> Outcome<String> {
    Ok(text(&ask(gh, "query Viewer{viewer{login}}", json!({}))?["viewer"]["login"]))
}

/// Everything the lists show, in one request. The name comes back the way GitHub writes it.
pub fn overview(gh: &dyn Gh, repo: &str, now: f64) -> Outcome<(String, Overview)> {
    let query = format!("query Project($owner:String!,$name:String!){{viewer{{login}} repository(owner:$owner,name:$name){{nameWithOwner url description isPrivate viewerPermission stargazerCount forkCount defaultBranchRef{{name}} mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed refs(refPrefix:\"refs/heads/\",first:50,orderBy:{{field:TAG_COMMIT_DATE,direction:DESC}}){{nodes{{name}}}} labels(first:100,orderBy:{{field:NAME,direction:ASC}}){{nodes{{name color}}}} issues(states:OPEN,first:100,orderBy:{{field:CREATED_AT,direction:DESC}}){{totalCount nodes{{...I}}}} pullRequests(states:OPEN,first:50,orderBy:{{field:CREATED_AT,direction:DESC}}){{totalCount nodes{{...P}}}} releases(first:30,orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{tagName name isDraft isPrerelease isLatest createdAt publishedAt url description releaseAssets(first:30){{nodes{{name size downloadCount}}}}}}}}}}}}{ISSUE}{PULL}");
    let data = ask(gh, &query, about(repo, json!({})))?;
    let project = &data["repository"];
    if project.is_null() {
        return fail("GitHub can’t find this project, or the account signed in on this PC may not see it.");
    }
    let ways = [("mergeCommitAllowed", "merge"), ("squashMergeAllowed", "squash"), ("rebaseMergeAllowed", "rebase")];
    let read = Overview {
        me: text(&data["viewer"]["login"]),
        about: text(&project["description"]),
        url: text(&project["url"]),
        private: project["isPrivate"] == true,
        may_write: matches!(project["viewerPermission"].as_str(), Some("ADMIN" | "MAINTAIN" | "WRITE")),
        branch: text(&project["defaultBranchRef"]["name"]),
        branches: nodes(&project["refs"]).map(|node| text(&node["name"])).collect(),
        stars: count(&project["stargazerCount"]),
        forks: count(&project["forkCount"]),
        ways: ways.into_iter().filter(|(name, _)| project[*name] == true).map(|(_, way)| way.to_owned()).collect(),
        labels: labels(&project["labels"]),
        issues: nodes(&project["issues"]).map(issue_line).collect(),
        issue_count: count(&project["issues"]["totalCount"]),
        pulls: nodes(&project["pullRequests"]).map(pull_line).collect(),
        pull_count: count(&project["pullRequests"]["totalCount"]),
        releases: nodes(&project["releases"]).map(release).collect(),
        at: now.into(),
    };
    Ok((text(&project["nameWithOwner"]), read))
}

pub fn issue(gh: &dyn Gh, repo: &str, number: u64) -> Outcome<Issue> {
    let query = format!("query Issue($owner:String!,$name:String!,$number:Int!){{repository(owner:$owner,name:$name){{issue(number:$number){{...I url body all:comments(last:60){{totalCount nodes{{author{{login}} createdAt body}}}}}}}}}}{ISSUE}");
    let data = ask(gh, &query, about(repo, json!({ "number": number })))?;
    let node = &data["repository"]["issue"];
    if node.is_null() {
        return fail("GitHub can’t find this issue.");
    }
    let (said, earlier) = said(&node["all"]);
    Ok(Issue { line: issue_line(node), url: text(&node["url"]), body: plain(node["body"].as_str().unwrap_or_default()), said, earlier })
}

pub fn pull(gh: &dyn Gh, repo: &str, number: u64) -> Outcome<Pull> {
    let query = format!("query Pull($owner:String!,$name:String!,$number:Int!){{repository(owner:$owner,name:$name){{pullRequest(number:$number){{...P url body headRefOid mergeable mergeStateStatus additions deletions changedFiles files(first:100){{nodes{{path additions deletions}}}} closingIssuesReferences(first:10){{nodes{{number title}}}} reviews(last:20){{nodes{{author{{login}} state submittedAt body}}}} last:commits(last:1){{nodes{{commit{{statusCheckRollup{{contexts(first:60){{nodes{{__typename ...on CheckRun{{name status conclusion}} ...on StatusContext{{context state}}}}}}}}}}}}}} all:comments(last:60){{totalCount nodes{{author{{login}} createdAt body}}}}}}}}}}{PULL}");
    let data = ask(gh, &query, about(repo, json!({ "number": number })))?;
    let node = &data["repository"]["pullRequest"];
    if node.is_null() {
        return fail("GitHub can’t find this pull request.");
    }
    let (said, earlier) = said(&node["all"]);
    let contexts = nodes(&node["last"]).last().map(|commit| &commit["commit"]["statusCheckRollup"]["contexts"]);
    let parts = contexts.into_iter().flat_map(nodes).map(|part| if part["__typename"] == "CheckRun" {
        let state = if part["conclusion"].is_null() { &part["status"] } else { &part["conclusion"] };
        Check { name: text(&part["name"]), state: standing(state) }
    } else {
        Check { name: text(&part["context"]), state: standing(&part["state"]) }
    }).collect();
    Ok(Pull {
        line: pull_line(node),
        url: text(&node["url"]),
        body: plain(node["body"].as_str().unwrap_or_default()),
        head: text(&node["headRefOid"]),
        fit: match (node["mergeable"].as_str(), node["mergeStateStatus"].as_str()) {
            (Some("CONFLICTING"), _) => Fit::Conflicts,
            (Some("MERGEABLE"), Some("BLOCKED")) => Fit::Blocked,
            (Some("MERGEABLE"), _) => Fit::Clean,
            _ => Fit::Unknown,
        },
        added: count(&node["additions"]),
        removed: count(&node["deletions"]),
        count: count(&node["changedFiles"]),
        files: nodes(&node["files"]).map(|file| Changed { path: text(&file["path"]), added: count(&file["additions"]), removed: count(&file["deletions"]) }).collect(),
        parts,
        reviews: nodes(&node["reviews"]).map(|review| Review { by: author(review), at: time(&review["submittedAt"]), state: text(&review["state"]).to_lowercase(), body: plain(review["body"].as_str().unwrap_or_default()) }).filter(|review| review.state != "pending" && (review.state != "commented" || !review.body.is_empty())).collect(),
        fixes: nodes(&node["closingIssuesReferences"]).map(|issue| Named { number: count(&issue["number"]), title: text(&issue["title"]) }).collect(),
        said,
        earlier,
    })
}

/// The changed files of a pull request with their lines, up to a hundred of them.
pub fn changes(gh: &dyn Gh, repo: &str, number: u64) -> Outcome<Vec<Patch>> {
    let data = get(gh, &format!("repos/{repo}/pulls/{number}/files?per_page=100"))?;
    Ok(data.as_array().into_iter().flatten().map(|file| {
        let patch = file["patch"].as_str().unwrap_or_default();
        Patch { path: text(&file["filename"]), status: text(&file["status"]), added: count(&file["additions"]), removed: count(&file["deletions"]), cut: patch.len() > PATCH, patch: js_start(patch, PATCH).to_owned() }
    }).collect())
}

fn search(repo: &str, kind: &str, words: &str, which: Which) -> String {
    let state = match which {
        Which::Open => " state:open",
        Which::Closed => " state:closed",
        Which::All => "",
    };
    // What the user typed can't widen the search to other projects.
    let words: String = words.chars().map(|c| if c.is_control() || matches!(c, ':' | '"' | '(' | ')') { ' ' } else { c }).collect();
    format!("repo:{repo} is:{kind}{state} sort:created-desc {}", js_start(words.trim(), 120)).trim_end().to_owned()
}

pub fn find_issues(gh: &dyn Gh, repo: &str, words: &str, which: Which) -> Outcome<Vec<IssueLine>> {
    let query = format!("query Find($words:String!){{search(type:ISSUE,first:50,query:$words){{nodes{{...I}}}}}}{ISSUE}");
    let data = ask(gh, &query, json!({ "words": search(repo, "issue", words, which) }))?;
    Ok(nodes(&data["search"]).filter(|node| node["number"].is_u64()).map(issue_line).collect())
}

pub fn find_pulls(gh: &dyn Gh, repo: &str, words: &str, which: Which) -> Outcome<Vec<PullLine>> {
    let query = format!("query Find($words:String!){{search(type:ISSUE,first:50,query:$words){{nodes{{...P}}}}}}{PULL}");
    let data = ask(gh, &query, json!({ "words": search(repo, "pr", words, which) }))?;
    Ok(nodes(&data["search"]).filter(|node| node["number"].is_u64()).map(pull_line).collect())
}

/// A name of a branch or a tag as a part of an address.
fn in_path(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

// --- What agents read

/// An open issue the way an agent gets it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Told {
    pub number: u64,
    pub title: String,
    pub by: String,
    pub labels: Vec<String>,
    pub text: String,
    pub comments: Vec<String>,
}

/// The open issues with their texts, the latest first.
pub fn open_issues(gh: &dyn Gh, repo: &str) -> Outcome<Vec<Told>> {
    let query = "query Texts($owner:String!,$name:String!){repository(owner:$owner,name:$name){issues(states:OPEN,first:100,orderBy:{field:CREATED_AT,direction:DESC}){nodes{number title author{login} body labels(first:12){nodes{name}} comments(last:3){nodes{author{login} body}}}}}}";
    let data = ask(gh, query, about(repo, json!({})))?;
    Ok(nodes(&data["repository"]["issues"]).map(|node| Told {
        number: count(&node["number"]),
        title: text(&node["title"]),
        by: author(node),
        labels: nodes(&node["labels"]).map(|label| text(&label["name"])).collect(),
        text: js_start(&plain(node["body"].as_str().unwrap_or_default()), 1800).to_owned(),
        comments: nodes(&node["comments"]).map(|said| format!("{}: {}", author(said), js_start(&plain(said["body"].as_str().unwrap_or_default()), 500))).collect(),
    }).collect())
}

/// What went into a project since a release: its merged pull requests and the first lines of its commits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Since {
    pub pulls: Vec<String>,
    pub commits: Vec<String>,
}

pub fn since(gh: &dyn Gh, repo: &str, from: &str, last: Option<&Release>) -> Outcome<Since> {
    let after = last.and_then(|last| chrono::DateTime::from_timestamp_millis(*last.at as i64)).map(|at| format!(" merged:>{}", at.format("%Y-%m-%dT%H:%M:%SZ"))).unwrap_or_default();
    let query = "query Merged($words:String!){search(type:ISSUE,first:60,query:$words){nodes{...on PullRequest{number title body closingIssuesReferences(first:5){nodes{number title}}}}}}";
    let data = ask(gh, query, json!({ "words": format!("repo:{repo} is:pr is:merged base:{from}{after}") }))?;
    let pulls = nodes(&data["search"]).filter(|node| node["number"].is_u64()).map(|node| {
        let fixes: Vec<String> = nodes(&node["closingIssuesReferences"]).map(|issue| format!("#{} {}", issue["number"], text(&issue["title"]))).collect();
        let fixes = if fixes.is_empty() { String::new() } else { format!(" Fixes {}.", fixes.join(", ")) };
        format!("#{} {}.{fixes} {}", node["number"], text(&node["title"]), js_start(&plain(node["body"].as_str().unwrap_or_default()), 900))
    }).collect();
    let path = match last {
        Some(last) => format!("repos/{repo}/compare/{}...{}?per_page=100", in_path(&last.tag), in_path(from)),
        None => format!("repos/{repo}/commits?sha={}&per_page=50", in_path(from)),
    };
    let data = get(gh, &path)?;
    let list = if data.is_array() { &data } else { &data["commits"] };
    let commits = list.as_array().into_iter().flatten().map(|commit| js_start(commit["commit"]["message"].as_str().unwrap_or_default().trim(), 600).to_owned()).filter(|message| !message.is_empty() && !message.starts_with("Merge ")).collect();
    Ok(Since { pulls, commits })
}
