//! Agents, models, effort levels, prices and default settings. Mirrors `shared/pricing.ts`.

use crate::json::Num;
use crate::model::*;

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($text).expect("valid pattern"));
    };
}
pub(crate) use pattern;

pub const PROVIDERS: &[ProviderId] = ProviderId::ALL;

pub struct ProviderMeta {
    pub label: &'static str,
    pub short_label: &'static str,
    pub cli_command: Option<&'static str>,
    pub cli_install_hint: &'static str,
    pub default_base_url: Option<&'static str>,
    pub models: &'static [&'static str],
}

impl ProviderMeta {
    pub fn supports_cli(&self) -> bool {
        self.cli_command.is_some()
    }
}

static CLAUDE: ProviderMeta = ProviderMeta {
    label: "Claude (Anthropic)",
    short_label: "Claude",
    cli_command: Some("claude"),
    cli_install_hint: "npm install -g @anthropic-ai/claude-code",
    default_base_url: None,
    models: &[
        "default", "fable", "opus", "sonnet", "haiku", "claude-fable-5-2", "claude-opus-5-6", "claude-sonnet-5-6", "claude-opus-5-5",
        "claude-sonnet-5-5", "claude-haiku-5-5",
    ],
};
static CHATGPT: ProviderMeta = ProviderMeta {
    label: "ChatGPT (OpenAI)",
    short_label: "ChatGPT",
    cli_command: Some("codex"),
    cli_install_hint: "npm install -g @openai/codex",
    default_base_url: Some("https://api.openai.com/v1"),
    models: &["gpt-6.3-astra", "default", "gpt-6", "gpt-5.3-codex", "gpt-5", "gpt-4.1", "o4-mini", "gpt-4o"],
};
static GEMINI: ProviderMeta = ProviderMeta {
    label: "Gemini (Google)",
    short_label: "Gemini",
    cli_command: Some("agy"),
    cli_install_hint: "irm https://antigravity.google/cli/install.ps1 | iex (then run: agy login)",
    default_base_url: None,
    models: &[
        "gemini-4-neon-high", "gemini-4-neon-xhigh", "gemini-4-neon-medium", "gemini-4-neon-low", "gemini-4-carbon-high", "gemini-4-hydrogen-high",
        "gemini-4-hydrogen-xhigh", "default", "gemini-3.8-flash", "gemini-3.5-flash-lite",
    ],
};
static OLLAMA: ProviderMeta = ProviderMeta {
    label: "Ollama (Local)",
    short_label: "Ollama",
    cli_command: None,
    cli_install_hint: "Install Ollama from https://ollama.com",
    default_base_url: Some("http://127.0.0.1:11434"),
    models: &["llama3.2", "qwen2.5-coder", "deepseek-r1"],
};
static OPENROUTER: ProviderMeta = ProviderMeta {
    label: "OpenRouter",
    short_label: "OpenRouter",
    cli_command: None,
    cli_install_hint: "Use your OpenRouter API key (openrouter.ai)",
    default_base_url: Some("https://openrouter.ai/api/v1"),
    models: &["anthropic/claude-sonnet-5.5", "openai/gpt-6.2-sol", "google/gemini-4-neon", "deepseek/deepseek-v4-pro"],
};

/// What the app knows about an agent. None for one that a newer version added.
pub fn meta(id: &ProviderId) -> Option<&'static ProviderMeta> {
    match id {
        ProviderId::Claude => Some(&CLAUDE),
        ProviderId::ChatGpt => Some(&CHATGPT),
        ProviderId::Gemini => Some(&GEMINI),
        ProviderId::Ollama => Some(&OLLAMA),
        ProviderId::OpenRouter => Some(&OPENROUTER),
        ProviderId::Other(_) => None,
    }
}

pub fn short_label(id: &ProviderId) -> &str {
    meta(id).map_or(id.as_str(), |m| m.short_label)
}

pub fn effort_label(effort: &ReasoningEffort) -> (&str, &str) {
    match effort {
        ReasoningEffort::Default => ("Default (Auto)", "Auto"),
        ReasoningEffort::Low => ("Low (Fast)", "Low"),
        ReasoningEffort::Medium => ("Medium", "Med"),
        ReasoningEffort::High => ("High", "High"),
        ReasoningEffort::XHigh => ("Extra High (xhigh)", "XHigh"),
        ReasoningEffort::Max => ("Max", "Max"),
        ReasoningEffort::Other(name) => (name, name),
    }
}

const EFFORT_STEPS: [ReasoningEffort; 5] =
    [ReasoningEffort::Low, ReasoningEffort::Medium, ReasoningEffort::High, ReasoningEffort::XHigh, ReasoningEffort::Max];

pattern!(EFFORT_ENDING, r"-(low|medium|high|xhigh|max)$");
pattern!(AGY_TO_XHIGH, r"gemini-4-(neon|hydrogen)-");
pattern!(AGY_NO_XHIGH, r"gemini-4-carbon-|claude-");
pattern!(GEMINI_MAJOR, r"(?i)gemini-([0-9]+)");
pattern!(WITHOUT_EFFORT, r"(?i)^(default|(openai/)?(gpt-[34]|chatgpt-4).*)?$");
pattern!(GEMINI_XHIGH, r"(?i)gemini-(4-(neon|hydrogen)|helium)");

/// Auto and the effort levels an agent's model can really use, as the adapters send them.
/// `agy` says whether Gemini's CLI is Antigravity.
pub fn effort_levels(id: &ProviderId, mode: &ConnectionMode, model: &str, agy: bool) -> Vec<ReasoningEffort> {
    use ReasoningEffort::*;
    let model = model.trim().to_lowercase();
    let up_to = |top: ReasoningEffort| EFFORT_STEPS.into_iter().filter(|step| *step <= top).collect::<Vec<_>>();
    let without = |level: ReasoningEffort| EFFORT_STEPS.into_iter().filter(|step| *step != level).collect::<Vec<_>>();
    let all = || EFFORT_STEPS.to_vec();
    let cli = *mode == ConnectionMode::Cli;
    let levels = match id {
        // The Ollama adapter sends no effort setting.
        ProviderId::Ollama => vec![],
        // Claude 4.6 has max but not xhigh. Claude Code takes every level itself.
        ProviderId::Claude if *mode == ConnectionMode::Api && claude_version(&claude_api_model(&model)) == Some(406) => without(XHigh),
        ProviderId::Claude => all(),
        ProviderId::ChatGpt if !cli && without_effort(id, &model) => vec![],
        // The API adapter sends max as xhigh. Codex takes every level.
        ProviderId::ChatGpt | ProviderId::OpenRouter if !cli => up_to(XHigh),
        ProviderId::ChatGpt | ProviderId::OpenRouter => all(),
        // The app gives Gemini CLI no effort option.
        _ if cli && !agy => vec![],
        // Antigravity model names that end in an effort level are rewritten for the levels they lack.
        _ if cli => match EFFORT_ENDING.is_match(&model) {
            true if AGY_TO_XHIGH.is_match(&model) => up_to(XHigh),
            true if AGY_NO_XHIGH.is_match(&model) => without(XHigh),
            _ => all(),
        },
        // Current Gemini models take a thinking level, with an extra high one on some. Older ones take a token budget.
        _ => {
            let name = gemini_api_model(&model);
            let major = GEMINI_MAJOR.captures(&name).and_then(|c| c[1].parse::<f64>().ok()).unwrap_or(3.0);
            if major < 3.0 || GEMINI_XHIGH.is_match(&name) { up_to(XHigh) } else { up_to(High) }
        }
    };
    std::iter::once(Default).chain(levels).collect()
}

/// OpenAI's older models don't reason, and their API refuses a request that sets how much they should. Without a chosen
/// model the app asks for gpt-4.1.
pub fn without_effort(id: &ProviderId, model: &str) -> bool {
    *id == ProviderId::ChatGpt && WITHOUT_EFFORT.is_match(model.trim())
}

/// The level an agent runs at for its saved choice: that level, or the next lower one it can use.
pub fn effective_effort(id: &ProviderId, mode: &ConnectionMode, model: &str, saved: &ReasoningEffort, agy: bool) -> ReasoningEffort {
    let levels = effort_levels(id, mode, model, agy);
    if levels.contains(saved) {
        return saved.clone();
    }
    let step = EFFORT_STEPS.iter().position(|s| s == saved).unwrap_or(0);
    EFFORT_STEPS[..step].iter().rev().find(|level| levels.contains(level)).cloned().unwrap_or_default()
}

/// The effort that a model's name ends in, as in "gemini-4-neon-high".
pub fn effort_ending(model: &str) -> Option<ReasoningEffort> {
    let ending = EFFORT_ENDING.captures(model)?.get(1)?.as_str();
    EFFORT_STEPS.into_iter().find(|step| step.as_str() == ending)
}

/// The models offered in the pickers: the ones the user ticked, or the ones the app knows.
pub fn picker_models(settings: &AppSettings, id: &ProviderId) -> Vec<String> {
    let chosen = settings.picker_models.as_ref().and_then(|all| all.get(id)).cloned();
    chosen.unwrap_or_else(|| meta(id).map(|m| m.models.iter().map(|m| (*m).to_owned()).collect()).unwrap_or_default())
}

/// The models offered for an agent, without repeats: the one it uses, those in the pickers and the one chosen already.
pub fn offered_models(settings: &AppSettings, agent: &ProviderConfig, chosen: Option<&str>) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    for model in std::iter::once(agent.model.clone()).chain(picker_models(settings, &agent.id)).chain(chosen.map(str::to_owned)) {
        if !model.is_empty() && !list.contains(&model) {
            list.push(model);
        }
    }
    list
}

/// Whether Gemini's CLI is Antigravity (agy). The app prefers agy when it can't tell.
pub fn uses_agy(cli_path: Option<&str>) -> bool {
    let Some(path) = cli_path.filter(|p| !p.is_empty()) else { return true };
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase();
    name == "agy" || name.starts_with("agy.")
}

pub struct RoleInfo {
    pub id: AgentRole,
    pub label: &'static str,
    pub description: &'static str,
}

pub static AGENT_ROLES: [RoleInfo; 6] = [
    RoleInfo { id: AgentRole::Architect, label: "Architect", description: "System design, lock-free concurrency, trade-offs" },
    RoleInfo { id: AgentRole::Builder, label: "Builder", description: "Writes clean production code & targeted diffs" },
    RoleInfo { id: AgentRole::Debugger, label: "Debugger", description: "Root-cause analysis, stack traces, GPU/thread bugs" },
    RoleInfo { id: AgentRole::Researcher, label: "Researcher", description: "Large codebase/spec analysis & symbol tracing" },
    RoleInfo { id: AgentRole::Reviewer, label: "Reviewer", description: "Diff audits, race conditions, regressions" },
    RoleInfo { id: AgentRole::General, label: "General", description: "Balanced all-purpose engineering" },
];

/// The Claude CLI accepts short names. The API needs a full model ID.
pub fn claude_api_model(model: &str) -> String {
    match model.trim().to_lowercase().as_str() {
        "" | "default" | "sonnet" => "claude-sonnet-5-5".into(),
        "opus" => "claude-opus-5-5".into(),
        "haiku" => "claude-haiku-5-5".into(),
        "fable" => "claude-fable-5-2".into(),
        _ => model.trim().to_owned(),
    }
}

/// Google sends requests for retired models to these ones. Using the real name keeps the format and price right.
pub fn gemini_api_model(model: &str) -> String {
    match model.trim().to_lowercase().as_str() {
        "" | "default" | "gemini-2.5-pro" => "gemini-3.8-flash".into(),
        "gemini-2.5-flash" => "gemini-3.5-flash-lite".into(),
        _ => model.trim().to_owned(),
    }
}

/// 5.5 becomes 505 and 4.1 becomes 401. None for a name without a version, which counts as current.
pub fn claude_version(model: &str) -> Option<u32> {
    let bytes = model.as_bytes();
    let digits = |from: usize| bytes[from.min(bytes.len())..].iter().take_while(|b| b.is_ascii_digit()).count();
    let number = |from: usize, len: usize| model[from..from + len].parse::<u32>().unwrap_or(0);
    let starts = std::iter::once(0).chain(bytes.iter().enumerate().filter(|(_, b)| matches!(b, b'-' | b'/')).map(|(i, _)| i + 1));
    for at in starts {
        let major = digits(at);
        if !(1..=2).contains(&major) {
            continue;
        }
        let end = at + major;
        let minor = if matches!(bytes.get(end), Some(b'-' | b'.')) { digits(end + 1) } else { 0 };
        let minor = if (1..=2).contains(&minor) { number(end + 1, minor) } else { 0 };
        // 0 is not a version.
        return Some(number(at, major) * 100 + minor);
    }
    None
}

pattern!(OUTPUT_4096, r"gpt-4o-2024-05-13|gpt-4-turbo|gpt-3\.5");
pattern!(OUTPUT_GEMINI_OLD, r"gemini-(1|2\.0)");

/// The most output a model can return in one reply.
pub fn model_output_limit(id: &ProviderId, model: &str) -> u32 {
    let name = model.to_lowercase();
    if *id == ProviderId::Claude || name.contains("claude-") {
        return match claude_version(&name) {
            None | Some(406..) => 128_000,
            Some(405) => 64_000,
            Some(400..) => 32_000,
            Some(_) => 8192,
        };
    }
    if OUTPUT_4096.is_match(&name) {
        4096
    } else if name.contains("gpt-4o") {
        16_384
    } else if name.contains("gpt-4.1") {
        32_768
    } else if OUTPUT_GEMINI_OLD.is_match(&name) {
        8192
    } else if *id == ProviderId::Gemini || name.contains("gemini-") {
        65_536
    } else {
        128_000
    }
}

/// The current model in the same family, for one that this app used to suggest and that can no longer be called.
pub fn replacement_for(model: &str) -> Option<&'static str> {
    Some(match model {
        "claude-opus-4-20250514" => "claude-opus-5-5",
        "claude-sonnet-4-20250514" | "claude-3-7-sonnet-latest" => "claude-sonnet-5-5",
        "claude-3-5-haiku-latest" => "claude-haiku-5-5",
        "anthropic/claude-sonnet-4" => "anthropic/claude-sonnet-5.5",
        _ => return None,
    })
}

/// USD per 1M tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelRate {
    pub input: f64,
    pub output: f64,
    /// A higher rate for the whole request once its input passes this many tokens: over, input, output.
    pub long: Option<(f64, f64, f64)>,
    /// For input that comes from the provider's cache.
    pub cached: f64,
    /// How many times the usual input rate it costs to write to the cache, and to keep it there for an hour.
    pub write: f64,
    pub write_hour: f64,
}

impl ModelRate {
    /// Without a price for the cache, input from it costs the same as any other.
    pub const fn new(input: f64, output: f64) -> Self {
        ModelRate { input, output, long: None, cached: input, write: 1.0, write_hour: 1.0 }
    }

    pub const fn cached(self, cached: f64) -> Self {
        ModelRate { cached, ..self }
    }

    /// The rate for a request with this much input. The cache gets dearer along with the input.
    pub fn at(self, input: f64) -> Self {
        match self.long {
            Some((over, long_input, long_output)) if input > over => ModelRate { input: long_input, output: long_output, cached: self.cached * long_input / self.input, long: None, ..self },
            _ => self,
        }
    }
}

const fn rate(input: f64, output: f64) -> ModelRate {
    ModelRate::new(input, output)
}

const fn long_rate(input: f64, output: f64, long_input: f64, long_output: f64, over: f64) -> ModelRate {
    ModelRate { long: Some((over, long_input, long_output)), ..ModelRate::new(input, output) }
}

const OVER: f64 = 272_000.0;

/// From each provider's price list in December 2026, with the price of input from the cache. The first match wins, so
/// specific versions come before their family.
static CLAUDE_RATES: [(&str, ModelRate); 22] = [
    ("claude-fable-5-2", rate(8.0, 40.0).cached(0.2)),
    ("claude-mythos-5-2", rate(8.0, 40.0).cached(0.2)),
    ("claude-fable-5-1", rate(10.0, 50.0).cached(0.25)),
    ("claude-mythos-5-1", rate(10.0, 50.0).cached(0.25)),
    ("claude-fable", rate(10.0, 50.0).cached(1.0)),
    ("claude-mythos", rate(10.0, 50.0).cached(1.0)),
    ("claude-opus-5-6", rate(4.0, 20.0).cached(0.2)),
    ("claude-opus-5-5", rate(4.0, 20.0).cached(0.2)),
    ("claude-opus-5", rate(5.0, 25.0).cached(0.5)),
    ("claude-opus-4-8", rate(5.0, 25.0).cached(0.5)),
    ("claude-opus-4-7", rate(5.0, 25.0).cached(0.5)),
    ("claude-opus-4-6", rate(5.0, 25.0).cached(0.5)),
    ("claude-opus-4-5", rate(5.0, 25.0).cached(0.5)),
    ("claude-sonnet-5-6", rate(2.0, 10.0).cached(0.1)),
    ("claude-sonnet-5-5", rate(2.0, 10.0).cached(0.1)),
    ("claude-sonnet-5", rate(2.0, 10.0).cached(0.2)),
    ("claude-haiku-5-5", long_rate(0.1, 0.5, 0.5, 2.5, 100_000.0).cached(0.01)),
    ("claude-haiku-4-5", rate(1.0, 5.0).cached(0.1)),
    ("claude-opus-4", rate(15.0, 75.0).cached(1.5)),
    ("claude-sonnet-4", rate(3.0, 15.0).cached(0.3)),
    ("claude-3-7-sonnet", rate(3.0, 15.0).cached(0.3)),
    ("claude-3-5-haiku", rate(0.8, 4.0).cached(0.08)),
];

/// Other models need an exact name. A new model often costs more than the one whose name it extends.
fn exact_rate(name: &str) -> Option<ModelRate> {
    Some(match name {
        "gpt-6.3-astra" | "gpt-6.2-astra" => long_rate(8.0, 40.0, 16.0, 60.0, OVER).cached(0.4),
        "gpt-6-astra" => long_rate(10.0, 50.0, 20.0, 75.0, OVER).cached(1.0),
        "gpt-6.2-sol" | "gpt-6.1-sol" => long_rate(2.0, 10.0, 4.0, 15.0, OVER).cached(0.1),
        "gpt-6-sol" => long_rate(2.0, 10.0, 4.0, 15.0, OVER).cached(0.2),
        "gpt-6.1-terra" => long_rate(1.0, 5.0, 2.0, 7.5, OVER).cached(0.05),
        "gpt-6-luna" => long_rate(0.1, 0.5, 0.2, 0.75, OVER).cached(0.01),
        "gpt-5.6-sol" | "gpt-5.5" => long_rate(5.0, 30.0, 10.0, 45.0, OVER).cached(0.5),
        "gpt-5.6-terra" => long_rate(2.0, 12.0, 4.0, 18.0, OVER).cached(0.2),
        "gpt-5.6-luna" => long_rate(0.2, 1.2, 0.4, 1.8, OVER).cached(0.02),
        "gpt-5.5-pro" | "gpt-5.4-pro" => long_rate(30.0, 180.0, 60.0, 270.0, OVER),
        "gpt-5.4" => long_rate(2.5, 15.0, 5.0, 22.5, OVER).cached(0.25),
        "gpt-5.4-mini" => rate(0.75, 4.5).cached(0.075),
        "gpt-5.4-nano" => rate(0.2, 1.25).cached(0.02),
        "gpt-5.3-codex" | "gpt-5.2" => rate(1.75, 14.0).cached(0.175),
        "gpt-5.2-pro" => rate(21.0, 168.0),
        "gpt-5.1" => rate(1.25, 10.0).cached(0.125),
        "gpt-4.1" => rate(2.0, 8.0).cached(0.5),
        "gpt-4.1-mini" => rate(0.4, 1.6).cached(0.1),
        "gpt-4o" => rate(2.5, 10.0).cached(1.25),
        "gpt-4o-mini" => rate(0.15, 0.6).cached(0.075),
        "gemini-4-carbon" => rate(4.0, 20.0).cached(0.2),
        "gemini-4-neon" => rate(3.0, 15.0).cached(0.15),
        // gemini-3.8-flash is half this price until 1 January 2027. Google answers for 2.5 Pro with it.
        "gemini-4-hydrogen" | "gemini-helium" => rate(1.5, 7.5).cached(0.075),
        "gemini-3.8-flash" | "gemini-3.6-flash" | "gemini-2.5-pro" => rate(1.5, 7.5).cached(0.15),
        "gemini-3.5-flash-lite" | "gemini-2.5-flash" => rate(0.3, 2.5).cached(0.03),
        "gemini-3.1-flash-lite" => rate(0.25, 1.5).cached(0.025),
        "gemini-3.1-pro" => long_rate(2.0, 12.0, 4.0, 18.0, 200_000.0).cached(0.2),
        "gemini-3-flash" => rate(0.5, 3.0).cached(0.05),
        "gemini-2.5-flash-lite" => rate(0.1, 0.4).cached(0.01),
        _ => return None,
    })
}

// A dated snapshot, a "latest" alias or an effort level costs the same as the model it names.
pattern!(VARIANT, r"(-(latest|preview|low|medium|high|xhigh|[0-9]{4}-[0-9]{2}-[0-9]{2}|[0-9]{2}-[0-9]{2}|[0-9]{8}))+$");
pattern!(ROUTE, r":[0-9A-Za-z_-]+$");
pattern!(PRO_MODEL, r"^(gpt|o[0-9]).*-pro(?-u:\b)");

/// For models without a listed price. High on purpose, so a budget cap stops a run early instead of late.
fn unlisted(id: &ProviderId) -> ModelRate {
    match id {
        ProviderId::Gemini => rate(4.0, 20.0),
        ProviderId::Ollama => rate(0.0, 0.0),
        _ => rate(10.0, 50.0),
    }
}

/// A model's price, and whether it is listed.
pub fn model_rate(id: &ProviderId, model: &str) -> (ModelRate, bool) {
    let (rate, listed) = list_price(id, model);
    let name = model.to_lowercase();
    // Anthropic charges for writing to the cache, and OpenAI does since GPT-5.6. Google starts in January 2027, but
    // doesn't report how much was written.
    let (write, write_hour) = if *id == ProviderId::Claude || name.contains("claude-") {
        (1.25, 2.0)
    } else if name.contains("gpt-6") || name.contains("gpt-5.6") {
        (1.25, 2.5)
    } else {
        (1.0, 1.0)
    };
    (ModelRate { write, write_hour, ..rate }, listed)
}

fn list_price(id: &ProviderId, model: &str) -> (ModelRate, bool) {
    let alias = if *id == ProviderId::Gemini { gemini_api_model(model) } else { model.to_owned() };
    let alias = alias.trim().to_lowercase();
    if *id == ProviderId::Claude || alias.contains("claude-") {
        // OpenRouter writes Claude versions with a dot, as in anthropic/claude-opus-5.5.
        let name = if *id == ProviderId::Claude { claude_api_model(&alias) } else { alias.replace('.', "-") };
        return match CLAUDE_RATES.iter().find(|(part, _)| name.contains(part)) {
            Some((_, found)) => (*found, true),
            None => (unlisted(&ProviderId::Claude), false),
        };
    }
    let name = match alias.as_str() {
        "" | "default" => "gpt-4.1".to_owned(),
        _ => ROUTE.replace(alias.rsplit('/').next().unwrap_or_default(), "").into_owned(),
    };
    match exact_rate(&name).or_else(|| exact_rate(&VARIANT.replace(&name, ""))) {
        Some(found) => (found, true),
        None if PRO_MODEL.is_match(&name) => (rate(30.0, 180.0), false),
        None => (unlisted(id), false),
    }
}

/// Says what budget caps assume for an API model, for the settings page.
pub fn price_note(id: &ProviderId, model: &str) -> String {
    if *id == ProviderId::OpenRouter {
        return "Budget caps use OpenRouter’s current price and the charge it reports.".into();
    }
    let (ModelRate { input, output, .. }, listed) = model_rate(id, model);
    let price = format!("${input} in, ${output} out per 1M tokens");
    if listed { format!("About {price}.") } else { format!("No listed price. Budget caps assume {price}, so they may stop a run early.") }
}

pub fn estimate_cost_usd(id: &ProviderId, model: &str, mode: &ConnectionMode, input: f64, output: f64, known: Option<ModelRate>) -> f64 {
    if *mode == ConnectionMode::Cli || *id == ProviderId::Ollama {
        return 0.0;
    }
    let price = known.unwrap_or_else(|| model_rate(id, model).0).at(input);
    let cost = (input * price.input + output * price.output) / 1_000_000.0;
    (cost * 1e6).round() / 1e6
}

fn default_provider(id: &ProviderId) -> ProviderConfig {
    let config = |name: &str, enabled, mode, model: &str, role, priority: i64| ProviderConfig {
        id: id.clone(),
        name: name.into(),
        enabled,
        mode,
        model: model.into(),
        role,
        fallback_priority: priority.into(),
        base_url: meta(id).and_then(|m| m.default_base_url).map(str::to_owned),
        ..Default::default()
    };
    use {AgentRole as Role, ConnectionMode as Mode};
    match id {
        ProviderId::ChatGpt => config("ChatGPT", true, Mode::Cli, "default", Role::Debugger, 2),
        ProviderId::Gemini => config("Gemini", true, Mode::Cli, "default", Role::Researcher, 3),
        ProviderId::Ollama => config("Ollama", false, Mode::Api, "llama3.2", Role::General, 4),
        ProviderId::OpenRouter => ProviderConfig {
            reasoning_effort: ReasoningEffort::High,
            ..config("OpenRouter", false, Mode::Api, "anthropic/claude-sonnet-5.5", Role::Reviewer, 5)
        },
        _ => config("Claude", true, Mode::Cli, "default", Role::Builder, 1),
    }
}

pub fn default_settings() -> AppSettings {
    AppSettings {
        providers: PROVIDERS.iter().map(|id| (id.clone(), default_provider(id))).collect(),
        max_handoffs_per_turn: Num(3.0),
        max_tool_steps: Num(30.0),
        stuck_failure_threshold: Num(2.0),
        max_lead_seconds_before_collaborate: Num(180.0),
        max_lead_steps_before_collaborate: Num(8.0),
        escalation_strategy: EscalationStrategy::WarRoom,
        context_budget_tokens: Num(16000.0),
        auto_compact_context: true,
        auto_review_edits: true,
        auto_apply_edits: false,
        auto_escalate_terminal: true,
        auto_run_test_after_build: false,
        session_budget_usd: Num(10.0),
        task_budget_usd: Num(2.0),
        limits_version: Num(2.0),
        default_lead: ProviderId::Claude,
        default_judge: ProviderId::Gemini,
        cli_update_checks: true,
        app_update_checks: true,
        notifications: NotificationSettings {
            enabled: true,
            desktop: true,
            sound: false,
            kinds: NotificationKind::ALL.iter().map(|kind| (kind.clone(), true)).collect(),
            extra: Extra::new(),
        },
        editor: "auto".into(),
        run_in_background: None,
        picker_models: None,
        usage_limits: None,
        extra: Extra::new(),
    }
}

pub fn empty_costs(session_budget_usd: Num, task_budget_usd: Num) -> CostSummary {
    CostSummary {
        session_budget_usd,
        task_budget_usd,
        by_provider: PROVIDERS.iter().map(|id| (id.clone(), ProviderUsage::default())).collect(),
        ..Default::default()
    }
}

/// The shared memory of a new room.
pub fn empty_memory() -> MemoryState {
    MemoryState { updated_at: crate::rooms::now_ms().into(), ..Default::default() }
}

pub struct Playbook {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub mode: CollaborationMode,
    pub prompt: &'static str,
}

pub static PLAYBOOKS: [Playbook; 4] = [
    Playbook {
        id: "fast-bug-war-room",
        name: "Fast Bug Hunt & Escalate",
        description: "Tight 45s / 2-step lead focus: if unresolved quickly, auto-summons War Room teammates.",
        mode: CollaborationMode::Lead,
        prompt: "Find the exact root cause quickly. Use search_in_files and targeted read_file line slices — do not read huge files blindly. If your first hypothesis fails, record the dead end and consult teammates immediately:\n\n",
    },
    Playbook {
        id: "systems-perf-bottleneck",
        name: "Systems / Thread Bottleneck",
        description: "Diagnose command-thread / GPU / lock contention with strict architectural invariants.",
        mode: CollaborationMode::Council,
        prompt: "Analyze this threading / graphics-core bottleneck. Identify serialization points, memory barriers, ring-buffer / queue contention, and propose a scalable lock-free or multi-queue fix:\n\n",
    },
    Playbook {
        id: "build-mvp",
        name: "Build & Review Pipeline",
        description: "Role pipeline: Researcher/Architect plans, Builder implements diffs, Reviewer audits.",
        mode: CollaborationMode::Pipeline,
        prompt: "Design and implement the following cleanly. Inspect relevant files first with targeted searches, propose minimal diffs, and list verification steps:\n\n",
    },
    Playbook {
        id: "architecture-council",
        name: "Architecture Council",
        description: "Ask Claude, ChatGPT, and Gemini in parallel, compare answers, and synthesize.",
        mode: CollaborationMode::Council,
        prompt: "Compare architectures and trade-offs for this design problem. State clear invariants, failure modes, and a concrete implementation sequence:\n\n",
    },
];
