//! Which commands an agent may run without asking. It started as a copy of `shared/autonomy.ts`, and is stricter on
//! purpose: it sees through more ways to write the same command.

use crate::catalog::pattern;
use crate::model::{Autonomy, CommandRules};
use regex::Regex;

pub struct AutonomyInfo {
    pub id: Autonomy,
    pub title: &'static str,
    pub desc: &'static str,
}

pub static AUTONOMY_LEVELS: [AutonomyInfo; 4] = [
    AutonomyInfo { id: Autonomy::Low, title: "Low autonomy", desc: "Edits files. Asks before every command and before deleting a file." },
    AutonomyInfo { id: Autonomy::Medium, title: "Medium autonomy", desc: "Also deletes files and runs your tests and builds. Asks before any other command." },
    AutonomyInfo {
        id: Autonomy::High,
        title: "High autonomy",
        desc: "Also runs most other commands. Asks before ones that look like they delete, publish or reach outside the project.",
    },
    AutonomyInfo {
        id: Autonomy::Full,
        title: "Full access",
        desc: "Runs every command without asking, even ones that delete, publish or reach outside the project. Use it only for a project you can restore.",
    },
];

// Common project tasks. Anything not matched exactly is treated as unknown, so it isn't routine.
pattern!(
    ROUTINE,
    r"(?x)^(
        (npm|pnpm|yarn|bun)\ (run\ )?(test|test:unit|build|lint|typecheck|type-check|check|coverage|format:check)(\ .*)?
        |cargo\ (test|build|check|clippy)(\ .*)?
        |cargo\ fmt\ --check
        |go\ (test|build|vet)(\ .*)?
        |dotnet\ (test|build)(\ .*)?
        |(pytest|python3?\ -m\ (pytest|unittest))(\ .*)?
        |(mvn|gradle)\ (test|compile|build|check)
        |make\ (test|build|check|lint)
        |git\ status(\ (-s|-sb|--short))?
        |git\ (diff|log|show)(\ (--stat|--oneline|--name-only|--name-status|--cached|--staged|-[0-9]+|-n\ [0-9]+|HEAD(~[0-9]+)?))*
        |(node|npm|pnpm|yarn|python3?|git|cargo|go|dotnet|java|tsc)\ --version
    )$"
);

/// Programs that delete, overwrite, publish, install for the whole computer, or hide what they really do.
#[rustfmt::skip]
const RISKY_PROGRAMS: &[&str] = &[
    "foreach-object", "foreach", "rm", "rmdir", "rd", "del", "erase", "unlink", "shred", "trash", "truncate", "remove-item", "ri", "clear-content", "rimraf",
    "mv", "move", "move-item", "ren", "rename", "cp", "copy", "copy-item", "xcopy", "robocopy", "tee", "dd", "ln", "mklink", "set-content", "out-file",
    "format", "format-volume", "initialize-disk", "resize-partition", "diskpart", "mkfs", "fdisk", "mount", "umount", "shutdown", "reboot", "logoff", "reg", "regedit", "sc", "net", "netsh", "schtasks", "wmic", "bcdedit",
    "taskkill", "kill", "pkill", "killall", "stop-process", "chmod", "chown", "icacls", "takeown", "attrib", "sudo", "su", "doas", "runas", "setx", "crontab", "at", "systemctl", "service", "launchctl",
    "curl", "wget", "invoke-webrequest", "invoke-restmethod", "iwr", "irm", "ssh", "scp", "sftp", "rsync", "ftp", "nc", "ncat", "telnet", "certutil", "bitsadmin",
    "winget", "choco", "scoop", "brew", "apt", "apt-get", "yum", "dnf", "pacman", "snap", "msiexec",
    "docker", "podman", "kubectl", "helm", "terraform", "aws", "gcloud", "az", "gh", "glab", "heroku", "vercel", "netlify", "fly", "flyctl", "firebase", "wrangler", "supabase", "railway", "twine",
    "svn", "hg", "psql", "mysql", "mongo", "mongosh", "redis-cli", "sqlite3", "dropdb", "createdb",
    "bash", "sh", "zsh", "cmd", "powershell", "pwsh", "wsl", "eval", "exec", "source", "iex", "invoke-expression", "start", "start-process", "xargs", "env", "nohup", "osascript", "cscript", "wscript", "mshta", "rundll32", "regsvr32", "forfiles", "for", "if", "while", "call", "time", "timeout", "command", "nice", "busybox", "watch",
];
// PowerShell names say what they do. These change files, settings, programs or other computers, and so do their short names.
pattern!(RISKY_VERB, r"^(remove|move|rename|clear|set|stop|restart|invoke|start|add|copy|export|install|uninstall|update|register|unregister|enable|disable|enter|send|publish|save|mount|dismount|reset|new|tee)-[a-z]+$");
const HARMLESS_CMDLETS: &[&str] = &["new-item", "new-guid", "new-timespan", "set-location", "start-sleep"];
#[rustfmt::skip]
const RISKY_ALIASES: &[&str] = &[
    "mi", "mp", "rni", "rnp", "rp", "sp", "si", "clc", "cli", "clp", "ac", "cpi", "cpp", "epcsv", "spps", "saps", "sajb", "sasv", "spsv", "icm", "ii", "nsn", "etsn",
];
const SEARCH_PROGRAMS: &[&str] = &["rg", "grep", "findstr", "select-string", "sls", "ag", "ack"];
/// Git can rewrite or discard work in many ways, so only commands that read or stage are fine.
const SAFE_GIT: &[&str] = &["status", "diff", "log", "show", "add", "blame", "grep", "ls-files", "rev-parse", "describe", "shortlog"];

pattern!(RISKY_SCRIPT, r"(^|[:_-])(publish|unpublish|push|upload|config|deploy|release|ship|migrate|migration|seed|reset|drop|clean|purge|flush|wipe|rollback|destroy|delete|remove|login|logout|adduser|owner|token|deprecate|link|version)($|[:_-])");
pattern!(SCRIPT_ENDING, r"(?i)\.(exe|cmd|bat|ps1|sh)$");
pattern!(NOT_NAME, r"[^0-9A-Za-z_-]+");
pattern!(PARENT_FOLDER, r"(^|[\\/])\.\.([\\/]|$)");
// Besides C: there are PowerShell's own drives, such as HKCU: for the registry and Env: for secrets.
pattern!(DRIVE, r"(?i)^([a-z]|hk[a-z]+|env|cert|wsman|alias|function|variable|temp|file):");
pattern!(SEARCHED, r"(?i)^\\[a-z.(]");
// Tests that empty the folder they are given, or start another program.
pattern!(RISKY_TEST_OPTION, r"^(--basetemp|--?(tool)?exec)(=|$)");
pattern!(ROUTINE_TEXT, r"^[0-9A-Za-z_@.,:=/\\ +~-]+$");
pattern!(DISGUISED, r"[`$%^\n\r]|[^\x20-\x7e]");
pattern!(HARMLESS_REDIRECT, r"(?i)[0-9]?>&[0-9]|[0-9]?>[\s\x{feff}]*(/dev/null|nul)(?-u:\b)");
pattern!(COMMAND_BREAK, r"&&|\|\||[;&|()]");
pattern!(SETS_VARIABLE, r"^[0-9A-Za-z_]+=");
pattern!(RUNNER_OPTION, r"^(-c|--call|--shell-mode)");
pattern!(RUNNER_DELETES, r"(?i)(^|[-/@])(del|rm|rimraf|trash|delete|remove)([-@]|$)");
pattern!(HARMLESS_SCRIPT, r"^(npm|pnpm|yarn|bun) run (start|format)$");
pattern!(LANGUAGE, r"^(python|ruby|perl|php|node)[0-9.]*$|^py$");
pattern!(GIT_OPTION, r"^(-c|-C|-O|--open-files-in-pager|--exec-path|--git-dir|--work-tree|--output|--ext-diff)");
pattern!(INSTALLER, r"^(pip[0-9.]*|pipx|gem|cargo|go)$");
pattern!(PIP, r"^pip");
pattern!(INSTALL, r"^(un)?install$");
pattern!(FIND_ACTION, r"^(-delete|-exec|-execdir|-ok|-okdir|-fprint.*|-fls|-x|-X)$");
// Short options can stand together, and the program can follow without a space: fd x -Xrm.
pattern!(FD_ACTION, r"^(-[0-9A-Za-z]*[xX].*|--exec.*)$");
// Searching tools that hand each file to a program of your choice.
pattern!(SEARCH_STARTS, r"^--(pre|hostname-bin|pager)(=|$)");
pattern!(FOR_EVERYONE, r"^(-g|--global(=.*)?|--system|--location(=global)?)$");
pattern!(NPM_GLOBAL, r"^-[A-Za-z]*g[A-Za-z]*$");
pattern!(RUNS_TYPESCRIPT, r"^(tsx|ts-node|vite-node|jiti)$");
pattern!(PATH_LIKE, r"[\\/.]");

/// Ways to pass code on the command line, such as node -e or python -c. The code can follow without a space.
fn inline_code(language: &str) -> Option<&'static Regex> {
    pattern!(NODE, r"^(-[a-z]*[epr]|--(eval|print|require|import|loader)(=|$))");
    pattern!(BUN, r"^(-e|-p|--eval|--print)");
    pattern!(DENO, r"^eval$");
    pattern!(PYTHON, r"(?i)^-[a-z]*c");
    pattern!(RUBY, r"^-[a-z]*e");
    pattern!(PERL, r"(?i)^-[a-z0-9]*[ei]");
    pattern!(PHP, r"^-[a-z]*r");
    pattern!(SED, r"(?i)^(-[a-z]*i|--in-place)");
    Some(match language {
        "node" => &NODE,
        "bun" => &BUN,
        "deno" => &DENO,
        "python" => &PYTHON,
        "ruby" => &RUBY,
        "perl" => &PERL,
        "php" => &PHP,
        "sed" => &SED,
        _ => return None,
    })
}

fn program_of(token: &str) -> String {
    SCRIPT_ENDING.replace(token.rsplit(['\\', '/']).next().unwrap_or_default(), "").to_lowercase()
}

fn language_of(program: &str) -> String {
    match LANGUAGE.captures(program) {
        Some(found) => found.get(1).map_or("python", |name| name.as_str()).to_owned(),
        None if RUNS_TYPESCRIPT.is_match(program) => "node".into(),
        None => program.to_owned(),
    }
}

fn has_code(language: &str, options: &[String]) -> bool {
    inline_code(language).is_some_and(|code| options.iter().any(|t| t == "-" || code.is_match(t)))
}

/// Windows also accepts forms like del/f and del,file, so look at every part of the name.
fn names_risky_program(token: &str) -> bool {
    NOT_NAME.split(&token.to_lowercase()).any(|name| RISKY_PROGRAMS.contains(&name))
}

/// What a package runner starts: npx tool, pnpm dlx tool, bun x tool.
fn launched<'a>(program: &str, rest: &'a [String]) -> &'a [String] {
    if ["npx", "bunx", "uvx", "pipx", "corepack"].contains(&program) {
        return rest;
    }
    if !["npm", "pnpm", "yarn", "bun", "uv", "poetry", "pipenv"].contains(&program) {
        return &[];
    }
    match rest.iter().position(|t| ["exec", "x", "dlx", "run"].contains(&t.as_str())) {
        Some(at) => &rest[at + 1..],
        None => &[],
    }
}

/// Paths that leave the project folder, or could once a variable is filled in. A path can follow an option in the same
/// word: --out=C:\x, -Path:C:\x or -CC:/x. PowerShell also takes several with commas between them.
fn reaches_outside(token: &str) -> bool {
    let leaves = |path: &str| PARENT_FOLDER.is_match(path) || DRIVE.is_match(path) || path.starts_with(['~', '\\']) || (path.starts_with('/') && path != "/dev/null");
    token.contains("::")
        || token.split([',', '=']).any(|part| {
            let named = part.strip_prefix('-').and_then(|option| option.split_once(':')).map_or("", |(_, path)| path);
            // The path after a one-letter option.
            let joined = part.strip_prefix('-').and_then(|option| option.get(1..)).filter(|_| !part.starts_with("--")).unwrap_or_default();
            [part, named, joined].into_iter().any(leaves)
        })
}

fn is_routine(command: &str) -> bool {
    ROUTINE_TEXT.is_match(command) && !command.split(' ').any(|t| reaches_outside(t) || RISKY_TEST_OPTION.is_match(t)) && ROUTINE.is_match(command)
}

/// A best effort. It can't know what a project's own scripts do, so say so wherever this choice is offered.
fn looks_risky(command: &str) -> bool {
    // Substitution, variables, escapes, quoting tricks and hidden characters can disguise a command.
    if DISGUISED.is_match(command) {
        return true;
    }
    let plain = HARMLESS_REDIRECT.replace_all(command, " ");
    if plain.contains(['<', '>']) {
        return true;
    }
    COMMAND_BREAK.split(&plain).map(str::trim).filter(|part| !part.is_empty()).any(risky_part)
}

fn risky_part(part: &str) -> bool {
    let bare = part.replace(['"', '\''], "");
    // Only quotes are left when nothing remains. Nothing can be known about that.
    let mut tokens: Vec<String> = bare.split_whitespace().map(str::to_owned).collect();
    if bare.starts_with(char::is_whitespace) || tokens.is_empty() {
        tokens.insert(0, String::new());
    }
    let program = program_of(&tokens[0]);
    let rest = &tokens[1..];
    // What a search looks for can start with a backslash, as in \bword.
    let wanted = rest.iter().find(|t| !t.starts_with('-')).filter(|t| SEARCH_PROGRAMS.contains(&program.as_str()) && SEARCHED.is_match(t));
    if SETS_VARIABLE.is_match(&tokens[0]) || names_risky_program(&tokens[0]) || tokens.iter().any(|t| reaches_outside(t) && wanted != Some(t)) {
        return true;
    }
    if RISKY_VERB.is_match(&program) && !HARMLESS_CMDLETS.contains(&program.as_str()) || RISKY_ALIASES.contains(&program.as_str()) {
        return true;
    }
    // A PowerShell block or expression, whose first word isn't a program.
    if tokens[0].starts_with('[') || tokens.iter().any(|t| t.starts_with('{')) {
        return true;
    }
    let risky_launch = |t: &String| names_risky_program(t) || RUNNER_OPTION.is_match(t) || RUNNER_DELETES.is_match(t);
    let inner = launched(&program, rest);
    if inner.iter().any(risky_launch) && !HARMLESS_SCRIPT.is_match(part) {
        return true;
    }
    let language = language_of(&program);
    if has_code(&language, rest) {
        return true;
    }
    if let Some(at) = inner.iter().position(|t| !t.starts_with('-'))
        && has_code(&language_of(&program_of(&inner[at])), &inner[at + 1..])
    {
        return true;
    }
    if program == "git" {
        let action = rest.iter().find(|t| !t.starts_with('-')).map_or("", String::as_str);
        return !SAFE_GIT.contains(&action) || rest.iter().any(|t| GIT_OPTION.is_match(t));
    }
    // These install for the whole user account, not just the project.
    let installer = INSTALLER.is_match(&program) || (language == "python" && rest.iter().any(|t| PIP.is_match(t)));
    if installer && rest.iter().any(|t| INSTALL.is_match(t)) {
        return true;
    }
    if program == "fd" || program == "fdfind" {
        return rest.iter().any(|t| FD_ACTION.is_match(t));
    }
    if program == "find" {
        return rest.iter().any(|t| FIND_ACTION.is_match(t));
    }
    if SEARCH_PROGRAMS.contains(&program.as_str()) && rest.iter().any(|t| SEARCH_STARTS.is_match(t)) {
        return true;
    }
    if program == "uv" && rest.iter().any(|t| t == "tool") {
        return true;
    }
    if ["npm", "pnpm", "yarn", "bun"].contains(&program.as_str()) && rest.iter().any(|t| t == "global" || NPM_GLOBAL.is_match(t)) {
        return true;
    }
    rest.iter().any(|t| FOR_EVERYONE.is_match(t) || RISKY_TEST_OPTION.is_match(t) || (RISKY_SCRIPT.is_match(t) && !PATH_LIKE.is_match(t)))
}

/// Whether a command starts with one the user decided about. Anything after it that could start another program, or
/// write somewhere, doesn't count as the same command.
fn starts_with_rule(command: &str, rule: &str) -> bool {
    let (command, rule) = (command.trim().to_lowercase(), rule.trim().to_lowercase());
    let Some(rest) = command.strip_prefix(&rule).filter(|_| !rule.is_empty()) else { return false };
    // PowerShell runs what stands in brackets first.
    rest.is_empty() || (rest.starts_with(char::is_whitespace) && !rest.contains(['&', '|', ';', '<', '>', '`', '\n', '\r', '^', '%', '(', ')', '{', '}']))
}

/// The words of a command without the quotes, escapes, endings and extra spaces that change nothing about what it runs.
fn plain_words(command: &str) -> Vec<String> {
    pattern!(QUOTING, r#"["'`^\\\x{2018}-\x{201f}]"#);
    pattern!(PROGRAM_ENDING, r"\.(exe|cmd|bat)$");
    let text = QUOTING.replace_all(&command.to_lowercase(), "").into_owned();
    text.split_whitespace().map(|word| PROGRAM_ENDING.replace(word, "").into_owned()).collect()
}

/// Whether a command that the user wants to see stands anywhere in this one. Options may come between its words, as in
/// git -C . push.
fn has_rule(command: &str, rule: &str) -> bool {
    let (words, rule) = (plain_words(command), plain_words(rule));
    if rule.is_empty() {
        return false;
    }
    let follows = |from: usize| {
        let (mut at, mut option) = (from, false);
        for wanted in &rule[1..] {
            loop {
                at += 1;
                let Some(word) = words.get(at) else { return false };
                if word.starts_with(wanted.as_str()) {
                    break;
                }
                // An option, or its value.
                if !word.starts_with('-') && !option {
                    return false;
                }
                option = word.starts_with('-');
            }
        }
        true
    };
    words.join(" ").contains(&rule.join(" ")) || (0..words.len()).any(|at| words[at].ends_with(rule[0].as_str()) && follows(at))
}

/// The user's own decisions come first: a command they want to see is always asked about, and one they allowed runs.
pub fn decided(rules: Option<&CommandRules>, command: &str) -> Option<bool> {
    let rules = rules?;
    // Asking is the safe side, so there the command may stand anywhere in the line.
    if rules.ask.iter().any(|rule| has_rule(command, rule)) {
        return Some(false);
    }
    rules.run.iter().any(|rule| starts_with_rule(command, rule)).then_some(true)
}

pub fn runs_without_asking(level: Option<&Autonomy>, command: &str) -> bool {
    let text = command.trim();
    match level {
        _ if text.is_empty() => false,
        // The user chose to approve everything.
        Some(Autonomy::Full) => true,
        Some(Autonomy::Medium) => is_routine(text),
        Some(Autonomy::High) => is_routine(text) || !looks_risky(text),
        // A level from a newer version asks, like the lowest one.
        Some(Autonomy::Low | Autonomy::Other(_)) | None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(level: Autonomy, command: &str) -> bool {
        runs_without_asking(Some(&level), command)
    }

    #[test]
    fn sees_a_path_outside_the_project_wherever_it_stands() {
        for command in [
            r"Get-Content -Path:C:\Users\a\.ssh\id_rsa", r"Get-Content a.txt,C:\Users\a\key", r"New-Item -Path:C:\Users\a\x.cmd -Value 1", "tar -xf a.tar -CC:/Users/a", "make -C../x",
            r"dotnet build -p:OutputPath=C:\Users\a\out", r"dotnet build -o:C:\out", "gcc -I/usr/include a.c", "cat --file=../x", "cat a,../b",
        ] {
            assert!(!at(Autonomy::High, command), "{command}");
        }
        assert!(!at(Autonomy::Medium, r"dotnet build -p:OutputPath=C:\Users\a\out") && !at(Autonomy::Medium, r"dotnet build -o:..\out"));
        for command in ["dotnet build -p:Configuration=Release -o:out", "New-Item src/x", "node a.js --out=a,b", r#"rg "\bword" src"#, "tar -xf a.tar -Cout", "head -n10 a.txt"] {
            assert!(at(Autonomy::High, command), "{command}");
        }
        assert!(at(Autonomy::Medium, "dotnet build -p:Configuration=Release"));
    }

    #[test]
    fn sees_other_ways_to_delete_start_or_install() {
        for command in [
            "Get-ChildItem -Recurse -File | ForEach-Object Delete", "Get-Process | foreach Kill", "Format-Volume -DriveLetter D", "git grep -Orm TODO", "git grep --open-files-in-pager=rm x", "rg --pre=rm x", "rg --pre rm x",
            "fd x -Xrm", "fd x -Hx rm", "fd x --exec rm", "npm i -gf x", "npm install --global=true x", "uv tool install x", "pipx install x",
        ] {
            assert!(!at(Autonomy::High, command), "{command}");
        }
        for command in ["fd -e rs", "git grep TODO", "rg --pretty x", "npm run test -- --grep x", "Get-ChildItem | Format-Table", "find src -name a.rs", "npm install left-pad"] {
            assert!(at(Autonomy::High, command), "{command}");
        }
    }
}
