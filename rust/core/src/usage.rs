//! What a request to an agent used, in the same terms for every provider, and what that costs.
//!
//! Providers count differently. Some leave cached tokens out of the input, some leave hidden reasoning out of the
//! output. Here `input` is always everything the model read and `output` everything it wrote. The other counts are parts
//! of those two and are never added to them.

use crate::catalog::ModelRate;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};
use std::borrow::Cow;

/// A number of tokens, and where it comes from. A missing one is not a zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Count {
    #[default]
    Missing,
    /// Worked out by this app from the size of the text.
    About(u64),
    /// Reported by the provider.
    Exact(u64),
}

impl Count {
    pub fn known(self) -> Option<u64> {
        match self {
            Count::Missing => None,
            Count::About(n) | Count::Exact(n) => Some(n),
        }
    }

    pub fn is_missing(&self) -> bool {
        *self == Count::Missing
    }

    pub fn or(self, other: Count) -> Count {
        if self.is_missing() { other } else { self }
    }

    fn with(self, other: Count, join: impl Fn(u64, u64) -> u64) -> Count {
        match (self, other) {
            (Count::Missing, _) | (_, Count::Missing) => Count::Missing,
            (Count::Exact(a), Count::Exact(b)) => Count::Exact(join(a, b)),
            (a, b) => Count::About(join(a.known().unwrap_or(0), b.known().unwrap_or(0))),
        }
    }

    pub fn plus(self, other: Count) -> Count {
        self.with(other, u64::saturating_add)
    }

    pub fn less(self, other: Count) -> Count {
        self.with(other, u64::saturating_sub)
    }
}

/// A reported count is a number, an estimated one is `{"about": n}`.
impl Serialize for Count {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        match self {
            Count::Missing => out.serialize_none(),
            Count::About(n) => json!({ "about": n }).serialize(out),
            Count::Exact(n) => out.serialize_u64(*n),
        }
    }
}

impl<'de> Deserialize<'de> for Count {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(from)?;
        Ok(count(&value).or(count(&value["about"]).known().map_or(Count::Missing, Count::About)))
    }
}

fn count(value: &Value) -> Count {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0).map_or(Count::Missing, |n| Count::Exact(n as u64))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Usage {
    /// Everything the model read, also what came from a cache.
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub input: Count,
    /// The part of `input` that came from the provider's cache.
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub cached: Count,
    /// The part of `input` that was written to the cache.
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub written: Count,
    /// The part of `written` that stays for an hour, which costs more than the usual five minutes.
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub written_hour: Count,
    /// Everything the model wrote, with its hidden reasoning.
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub output: Count,
    /// The part of `output` that was hidden reasoning.
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub reasoning: Count,
}

impl Usage {
    pub fn is_missing(&self) -> bool {
        *self == Usage::default()
    }

    /// Fills in what the provider didn't say from the size of the text.
    pub fn or_about(self, input: u64, output: u64) -> Usage {
        Usage { input: self.input.or(Count::About(input)), output: self.output.or(Count::About(output)), ..self }
    }

    /// What the model read anew: not from the cache.
    pub fn uncached(&self) -> Count {
        self.input.less(self.cached)
    }

    /// What usually weighs on a plan: new input and everything written. Without a report on the cache, all input counts.
    pub fn fresh(&self) -> Count {
        self.uncached().or(self.input).plus(self.output)
    }

    /// What these tokens cost. None when it isn't known how many there were. `whole` says that this was one request to
    /// the model. A command-line agent makes several in one turn, so the size of its turn says nothing about a price
    /// that rises with long requests.
    pub fn cost(&self, rate: &ModelRate, whole: bool) -> Option<f64> {
        let (input, output) = (self.input.known()? as f64, self.output.known()? as f64);
        let rate = rate.at(if whole { input } else { 0.0 });
        let part = |count: Count, most: f64| (count.known().unwrap_or(0) as f64).min(most);
        let cached = part(self.cached, input);
        let written = part(self.written, input - cached);
        let hour = part(self.written_hour, written);
        let usd = (input - cached - written) * rate.input + cached * rate.cached + (written - hour) * rate.input * rate.write + hour * rate.input * rate.write_hour + output * rate.output;
        Some(round6(usd / 1e6))
    }

    /// What the cache saved, after what it cost to fill it. None when the provider doesn't report on its cache.
    pub fn saved(&self, rate: &ModelRate, whole: bool) -> Option<f64> {
        self.cached.known()?;
        let without = Usage { input: self.input, output: self.output, ..Default::default() };
        Some(round6(without.cost(rate, whole)? - self.cost(rate, whole)?))
    }
}

pub fn round6(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// Who wrote a usage report, which decides how it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    ClaudeApi,
    ClaudeCli,
    OpenAi,
    Codex,
    Gemini,
    GeminiCli,
    Antigravity,
    Ollama,
}

/// Where a report keeps what its conversation had used before.
const EARLIER: &str = "earlier";

/// What a provider reported, word for word, and how to read it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub source: Source,
    pub raw: Value,
}

/// What a conversation of Antigravity had used before the run with these steps.
fn before_steps(raw: &Value, steps: &Usage) -> Option<Value> {
    let (cached, output) = (steps.cached.known().unwrap_or(0), steps.output.known().unwrap_or(0));
    let new = steps.input.known()?.saturating_sub(cached);
    let used = [("input_tokens", new), ("cache_read_tokens", cached), ("output_tokens", output), ("thinking_tokens", steps.reasoning.known().unwrap_or(0)), ("total_tokens", new + output)];
    Some(used.into_iter().filter_map(|(name, used)| Some((name.to_owned(), json!(raw[name].as_u64()?.saturating_sub(used))))).collect())
}

impl Report {
    pub fn new(source: Source, raw: Value) -> Option<Report> {
        raw.as_object().is_some_and(|fields| !fields.is_empty()).then_some(Report { source, raw })
    }

    /// The report of a run that carried on in a conversation of its program. That then tells what the whole conversation
    /// used, so what it had used before is kept beside it and taken off when it is read. `earlier` is the `total` of the
    /// run before, or null when that isn't known. `steps` is what the requests of this run used, when the program told
    /// each of them.
    pub fn continued(source: Source, mut raw: Value, earlier: &Value, steps: &Usage) -> Option<Report> {
        let more = |now: &Value, before: &Value, names: &[&str]| names.iter().all(|name| now[*name].as_u64().unwrap_or(0) >= before[*name].as_u64().unwrap_or(0));
        let whole = match source {
            // Before version 2.1.277 it told only about the run, and then the total is no more than the run's own use.
            Source::ClaudeCli => {
                let sum = |of: &Value, name: &str| of["modelUsage"].as_object().into_iter().flatten().filter_map(|(_, m)| m[name].as_u64()).sum::<u64>();
                let names = [("outputTokens", "output_tokens"), ("cacheReadInputTokens", "cache_read_input_tokens"), ("cacheCreationInputTokens", "cache_creation_input_tokens"), ("inputTokens", "input_tokens")];
                names.iter().all(|(all, own)| sum(&raw, all) >= sum(earlier, all) + raw["usage"][*own].as_u64().unwrap_or(0))
            }
            // A compaction can start its count again.
            Source::Codex => more(&raw, earlier, &["input_tokens", "cached_input_tokens", "output_tokens", "reasoning_output_tokens"]),
            Source::Antigravity => {
                let own = Report { source, raw: raw.clone() }.usage();
                steps.input.known().is_some_and(|steps| own.input.known() > Some(steps)) && more(&raw, earlier, &["input_tokens", "cache_read_tokens", "output_tokens"])
            }
            _ => false,
        };
        let earlier = match (source, earlier) {
            // An earlier run was cut short. Its steps were counted then, and are in this total too.
            (Source::Antigravity, Value::Null) => before_steps(&raw, steps)?,
            _ => earlier.clone(),
        };
        if whole && let Some(fields) = raw.as_object_mut() {
            fields.insert(EARLIER.into(), earlier);
        }
        Report::new(source, raw)
    }

    /// What `continued` needs from this report when the conversation goes on.
    pub fn total(&self) -> Value {
        let keep = |name: &str| self.source != Source::ClaudeCli || matches!(name, "modelUsage" | "total_cost_usd");
        self.raw.as_object().into_iter().flatten().filter(|(name, _)| *name != EARLIER && keep(name)).map(|(name, value)| (name.clone(), value.clone())).collect()
    }

    /// The report without what the conversation had used before.
    fn own(&self) -> Cow<'_, Value> {
        fn less(now: &mut Value, before: &Value) {
            match now {
                Value::Object(fields) => fields.iter_mut().for_each(|(name, value)| less(value, &before[name])),
                Value::Number(_) if before.is_number() => {
                    *now = match (now.as_u64(), before.as_u64()) {
                        (Some(a), Some(b)) => json!(a.saturating_sub(b)),
                        _ => json!(((now.as_f64().unwrap_or(0.0) - before.as_f64().unwrap_or(0.0)) * 1e9).round().max(0.0) / 1e9),
                    }
                }
                _ => {}
            }
        }
        let earlier = &self.raw[EARLIER];
        if !earlier.is_object() {
            return Cow::Borrowed(&self.raw);
        }
        let mut own = self.raw.clone();
        less(&mut own, earlier);
        // A helper that had no part in this run.
        if let Some(models) = own["modelUsage"].as_object_mut() {
            models.retain(|_, used| ["inputTokens", "outputTokens", "cacheReadInputTokens", "cacheCreationInputTokens"].iter().any(|name| used[*name].as_u64().unwrap_or(0) > 0));
        }
        Cow::Owned(own)
    }

    /// The report in this app's terms.
    pub fn usage(&self) -> Usage {
        let raw = &*self.own();
        let get = |name: &str| count(&raw[name]);
        let usage = match self.source {
            Source::ClaudeApi => claude(raw),
            Source::ClaudeCli => {
                // The names of the models are the only place that also counts what helpers of the agent used.
                let models = raw["modelUsage"].as_object().into_iter().flatten().map(|(_, m)| {
                    let (fresh, cached, written) = (count(&m["inputTokens"]), count(&m["cacheReadInputTokens"]), count(&m["cacheCreationInputTokens"]));
                    Usage {
                        input: fresh.plus(cached).plus(written),
                        cached,
                        written,
                        written_hour: count(&m["cacheCreationEphemeral1hInputTokens"]),
                        output: count(&m["outputTokens"]),
                        reasoning: count(&m["thinkingTokens"]),
                    }
                });
                let whole = models.reduce(|a, b| a.plus(&b)).filter(|sum| !sum.input.is_missing() && !sum.is_empty());
                let main = claude(&raw["usage"]);
                // Older versions leave some of it out there.
                whole.map_or(main, |sum| {
                    let same = sum.input == main.input && sum.output == main.output;
                    let fill = |count: Count, from: Count| if same { count.or(from) } else { count };
                    Usage { written_hour: fill(sum.written_hour, main.written_hour), reasoning: fill(sum.reasoning, main.reasoning), ..sum }
                })
            }
            Source::OpenAi => Usage {
                input: get("prompt_tokens"),
                cached: count(&raw["prompt_tokens_details"]["cached_tokens"]),
                written: count(&raw["prompt_tokens_details"]["cache_write_tokens"]),
                output: get("completion_tokens"),
                reasoning: count(&raw["completion_tokens_details"]["reasoning_tokens"]),
                ..Default::default()
            },
            Source::Codex => Usage {
                input: get("input_tokens"),
                cached: get("cached_input_tokens"),
                written: get("cache_write_input_tokens"),
                output: get("output_tokens"),
                reasoning: get("reasoning_output_tokens"),
                ..Default::default()
            },
            Source::Gemini => {
                let input = get("promptTokenCount").plus(get("toolUsePromptTokenCount").or(Count::Exact(0)));
                // Google leaves out what is zero, so a count that isn't there most likely was none.
                let none = if input.is_missing() { Count::Missing } else { Count::About(0) };
                let visible = get("candidatesTokenCount");
                let hidden = get("thoughtsTokenCount").or(match get("totalTokenCount") {
                    Count::Missing => none,
                    total => total.less(input).less(visible.or(Count::Exact(0))),
                });
                let output = if visible.is_missing() && get("thoughtsTokenCount").is_missing() && get("totalTokenCount").is_missing() { Count::Missing } else { visible.or(Count::Exact(0)).plus(hidden) };
                Usage { input, cached: get("cachedContentTokenCount").or(none), output, reasoning: hidden, ..Default::default() }
            }
            Source::GeminiCli => {
                // Its output leaves out the thinking, which is in the total. "input" leaves out what was cached.
                let (input, output) = (get("input_tokens").or(get("input").plus(get("cached").or(Count::Exact(0)))), get("output_tokens").or(get("output")));
                let hidden = get("total_tokens").less(input).less(output);
                Usage { input, cached: get("cached"), output: output.plus(hidden).or(output), reasoning: hidden, ..Default::default() }
            }
            // Its input leaves out what came from the cache, and its output has the thinking in it.
            Source::Antigravity => Usage {
                input: get("input_tokens").plus(get("cache_read_tokens")).or(get("input_tokens")),
                cached: get("cache_read_tokens"),
                output: get("output_tokens"),
                reasoning: get("thinking_tokens"),
                ..Default::default()
            },
            Source::Ollama => {
                let (read, cached) = (get("prompt_eval_count"), get("prompt_eval_cached_count"));
                Usage { input: if cached.known() > read.known() { read.plus(cached) } else { read }, cached, output: get("eval_count"), ..Default::default() }
            }
        };
        // A program that crashed can report nothing but zeros. No request reads nothing.
        if usage.is_empty() { Usage::default() } else { usage }
    }

    /// The model that did most of the work, when the report names it.
    pub fn model(&self) -> Option<&str> {
        let own = self.own();
        let models = own["modelUsage"].as_object().filter(|_| self.source == Source::ClaudeCli)?;
        let (most, _) = models.iter().max_by_key(|(_, used)| used["outputTokens"].as_u64())?;
        self.raw["modelUsage"].as_object()?.get_key_value(most).map(|(name, _)| name.as_str())
    }

    /// What the provider itself says this cost, or would have cost.
    pub fn stated_usd(&self) -> Option<f64> {
        let stated = match self.source {
            Source::ClaudeCli => self.own()["total_cost_usd"].as_f64(),
            // With your own provider key, OpenRouter reports that provider's charge separately.
            Source::OpenAi => self.raw["cost"].as_f64().map(|cost| cost + self.raw["cost_details"]["upstream_inference_cost"].as_f64().filter(|_| self.raw["is_byok"] != false).unwrap_or(0.0)),
            _ => None,
        };
        stated.filter(|usd| usd.is_finite() && (*usd > 0.0 || self.source == Source::OpenAi))
    }

    /// Compares what this app counted with totals the provider worked out itself.
    pub fn check(&self, counted: &Usage, rate: Option<&ModelRate>) -> Check {
        let raw = &*self.own();
        if self.usage().is_missing() {
            return Check::NoReport;
        }
        let is = |count: Count| count.known().unwrap_or(0);
        let (input, output) = (is(counted.input), is(counted.output));
        if counted.input != self.usage().input || counted.output != self.usage().output || counted.cached != self.usage().cached {
            return Check::Differs(format!("{input} in and {output} out were saved, but the report says {} in and {} out", is(self.usage().input), is(self.usage().output)));
        }
        if is(counted.cached) + is(counted.written) > input || is(counted.reasoning) > output || is(counted.written_hour) > is(counted.written) {
            return Check::Differs(format!("a part is larger than the whole: {counted:?}"));
        }
        let same = |ours: u64, theirs: Count| match theirs.known() {
            None => Check::NoTotal,
            Some(theirs) if theirs == ours => Check::Matches,
            Some(theirs) => Check::Differs(format!("{ours} tokens were counted, the provider’s total is {theirs}")),
        };
        match self.source {
            Source::OpenAi | Source::Gemini => same(input + output, count(&raw[if self.source == Source::OpenAi { "total_tokens" } else { "totalTokenCount" }])),
            Source::Antigravity => same(input + output - is(counted.cached), count(&raw["total_tokens"])),
            // Its parts are told for each model, and once more for all of them.
            Source::GeminiCli => match raw["models"].as_object().map(|models| models.values().map(|m| is(count(&m["total_tokens"]))).sum::<u64>()) {
                Some(theirs) => same(input + output, Count::Exact(theirs)),
                None => same(input + output, count(&raw["total_tokens"])),
            },
            Source::ClaudeCli => {
                // Its price for the same tokens is an independent count of every kind of token at once.
                let (Some(theirs), Some(rate)) = (self.stated_usd(), rate) else { return Check::NoTotal };
                let one_model = raw["modelUsage"].as_object().is_some_and(|models| models.len() == 1);
                let ours = counted.cost(rate, false).unwrap_or(0.0);
                match (ours - theirs).abs() <= (theirs * 0.001).max(0.000_002) {
                    true => Check::Matches,
                    false if !one_model => Check::NoTotal,
                    false => Check::Differs(format!("${ours} at list prices, Claude Code says ${theirs}")),
                }
            }
            Source::ClaudeApi => match (counted.written, count(&raw["cache_creation"]["ephemeral_5m_input_tokens"]).plus(count(&raw["cache_creation"]["ephemeral_1h_input_tokens"]))) {
                (Count::Missing, _) | (_, Count::Missing) => Check::NoTotal,
                (ours, theirs) => same(is(ours), theirs),
            },
            Source::Codex | Source::Ollama => Check::NoTotal,
        }
    }
}

impl Usage {
    fn plus(&self, other: &Usage) -> Usage {
        // Only one of two models may write to a cache for an hour.
        let part = |a: Count, b: Count| if a.is_missing() { b } else if b.is_missing() { a } else { a.plus(b) };
        Usage {
            input: self.input.plus(other.input),
            cached: self.cached.plus(other.cached),
            written: self.written.plus(other.written),
            written_hour: part(self.written_hour, other.written_hour),
            output: self.output.plus(other.output),
            reasoning: part(self.reasoning, other.reasoning),
        }
    }

    /// Adds what another request in the same turn used.
    pub fn add(&mut self, other: &Usage) {
        *self = if self.is_missing() { *other } else { self.plus(other) };
    }

    fn is_empty(&self) -> bool {
        self.input.known().unwrap_or(0) == 0 && self.output.known().unwrap_or(0) == 0
    }
}

/// The counts of the Claude API. Its input leaves out what was read from or written to the cache.
fn claude(raw: &Value) -> Usage {
    let (fresh, cached, written) = (count(&raw["input_tokens"]), count(&raw["cache_read_input_tokens"]), count(&raw["cache_creation_input_tokens"]));
    let none = Count::Exact(0);
    Usage {
        input: fresh.plus(cached.or(none)).plus(written.or(none)),
        cached,
        written,
        written_hour: count(&raw["cache_creation"]["ephemeral_1h_input_tokens"]),
        output: count(&raw["output_tokens"]),
        reasoning: count(&raw["output_tokens_details"]["thinking_tokens"]),
    }
}

/// How this app's count compares with the provider's own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Check {
    /// The provider sent no usage report.
    #[default]
    NoReport,
    /// It sent a report without a total of its own. The counts were taken over and agree with each other.
    NoTotal,
    Matches,
    Differs(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::model_rate;
    use crate::model::ProviderId;

    fn read(source: Source, raw: Value) -> (Usage, Check) {
        let report = Report::new(source, raw).unwrap();
        let usage = report.usage();
        let check = report.check(&usage, None);
        (usage, check)
    }

    const fn exact(input: u64, cached: u64, output: u64, reasoning: u64) -> Usage {
        Usage { input: Count::Exact(input), cached: Count::Exact(cached), output: Count::Exact(output), reasoning: Count::Exact(reasoning), written: Count::Missing, written_hour: Count::Missing }
    }

    /// Recorded from Claude Code 2.1 and Codex on 23 December 2026, with the owner's permission.
    #[test]
    fn counts_what_real_agents_reported() {
        let raw = json!({
            "usage": { "input_tokens": 12, "cache_creation_input_tokens": 204_290, "cache_read_input_tokens": 889_159, "output_tokens": 960, "output_tokens_details": { "thinking_tokens": 26 },
                "cache_creation": { "ephemeral_1h_input_tokens": 204_290, "ephemeral_5m_input_tokens": 0 } },
            "modelUsage": { "claude-opus-5-6": { "inputTokens": 12, "outputTokens": 960, "cacheReadInputTokens": 889_159, "cacheCreationInputTokens": 204_290, "costUSD": 1.831_399_8,
                "contextWindow": 1_000_000, "thinkingTokens": 26, "cacheCreationEphemeral5mInputTokens": 0, "cacheCreationEphemeral1hInputTokens": 204_290 } },
            "total_cost_usd": 1.831_399_8
        });
        let report = Report::new(Source::ClaudeCli, raw).unwrap();
        let usage = report.usage();
        assert_eq!((usage.input, usage.cached, usage.written, usage.written_hour), (Count::Exact(1_093_461), Count::Exact(889_159), Count::Exact(204_290), Count::Exact(204_290)));
        assert_eq!((usage.output, usage.reasoning, usage.uncached()), (Count::Exact(960), Count::Exact(26), Count::Exact(204_302)));
        // The official list prices give the very amount that Claude Code worked out.
        let rate = model_rate(&ProviderId::Claude, "claude-opus-5-6").0;
        assert_eq!((usage.cost(&rate, false), report.stated_usd()), (Some(1.8314), Some(1.831_399_8)));
        assert_eq!(report.check(&usage, Some(&rate)), Check::Matches);
        // Without the cache it had been 1,093,461 × $4 and 960 × $20.
        assert_eq!(usage.saved(&rate, false), Some(round6(4.393_044 - 1.8314)));

        let (codex, check) = read(Source::Codex, json!({ "input_tokens": 115_285, "cached_input_tokens": 100_601, "cache_write_input_tokens": 0, "output_tokens": 327, "reasoning_output_tokens": 0 }));
        assert_eq!(codex, Usage { written: Count::Exact(0), ..exact(115_285, 100_601, 327, 0) });
        assert_eq!((codex.uncached(), codex.fresh(), check), (Count::Exact(14_684), Count::Exact(15_011), Check::NoTotal));
    }

    /// The numbers are the examples in each provider's documentation.
    #[test]
    fn counts_every_provider_in_the_same_terms() {
        let api = json!({ "input_tokens": 50, "cache_read_input_tokens": 100_000, "cache_creation_input_tokens": 248, "output_tokens": 503, "cache_creation": { "ephemeral_5m_input_tokens": 148, "ephemeral_1h_input_tokens": 100 } });
        let (usage, check) = read(Source::ClaudeApi, api);
        assert_eq!((usage.input, usage.written_hour, usage.reasoning, check), (Count::Exact(100_298), Count::Exact(100), Count::Missing, Check::Matches));

        let openai = json!({ "prompt_tokens": 2006, "completion_tokens": 300, "total_tokens": 2306, "prompt_tokens_details": { "cached_tokens": 1920 }, "completion_tokens_details": { "reasoning_tokens": 192 } });
        assert_eq!(read(Source::OpenAi, openai), (exact(2006, 1920, 300, 192), Check::Matches));

        let gemini = json!({ "promptTokenCount": 9000, "cachedContentTokenCount": 8000, "candidatesTokenCount": 40, "thoughtsTokenCount": 60, "toolUsePromptTokenCount": 5, "totalTokenCount": 9105 });
        assert_eq!(read(Source::Gemini, gemini), (exact(9005, 8000, 100, 60), Check::Matches));
        // Nothing from the cache isn't mentioned, so that zero is a guess.
        let (plain, check) = read(Source::Gemini, json!({ "promptTokenCount": 10, "candidatesTokenCount": 4, "totalTokenCount": 14 }));
        assert_eq!((plain.cached, plain.reasoning, plain.output, check), (Count::About(0), Count::Exact(0), Count::Exact(4), Check::Matches));

        let cli = json!({ "total_tokens": 1500, "input_tokens": 1000, "output_tokens": 200, "cached": 700, "input": 300, "models": { "a": { "total_tokens": 1500 } } });
        assert_eq!(read(Source::GeminiCli, cli), (exact(1000, 700, 500, 300), Check::Matches));

        let first = json!({ "input_tokens": 10_418, "output_tokens": 589, "thinking_tokens": 551, "cache_read_tokens": 8113, "total_tokens": 11_007 });
        assert_eq!(read(Source::Antigravity, first), (exact(18_531, 8113, 589, 551), Check::Matches));
        // In the second turn of a conversation nearly everything comes from the cache.
        let second = json!({ "input_tokens": 278, "output_tokens": 4, "thinking_tokens": 0, "cache_read_tokens": 30_214, "total_tokens": 282 });
        assert_eq!(read(Source::Antigravity, second), (exact(30_492, 30_214, 4, 0), Check::Matches));

        let (local, check) = read(Source::Ollama, json!({ "prompt_eval_count": 26, "eval_count": 298 }));
        assert_eq!((local.input, local.cached, local.output, local.reasoning, check), (Count::Exact(26), Count::Missing, Count::Exact(298), Count::Missing, Check::NoTotal));
    }

    #[test]
    fn a_conversation_that_goes_on_is_not_counted_twice() {
        // Claude Code 2.1.358 and Codex 0.180 against made-up servers that counted themselves, on 25 December 2026.
        let claude = |used: [u64; 4], total: [u64; 4], usd: f64| json!({
            "usage": { "input_tokens": used[0], "cache_read_input_tokens": used[1], "cache_creation_input_tokens": used[2], "output_tokens": used[3] },
            "modelUsage": { "claude-opus-5-6": { "inputTokens": total[0], "cacheReadInputTokens": total[1], "cacheCreationInputTokens": total[2], "outputTokens": total[3], "costUSD": usd } },
            "total_cost_usd": usd,
        });
        let runs = [([2, 0, 7384, 4], [2, 0, 7384, 4], 0.05916), ([2, 7384, 115, 4], [4, 7384, 7499, 8], 0.061645), ([2, 7499, 113, 4], [6, 14883, 7612, 12], 0.064137)];
        let mut before = Value::Null;
        let mut sum = 0.0;
        for (own, total, usd) in runs {
            let report = match &before {
                Value::Null => Report::new(Source::ClaudeCli, claude(own, total, usd)),
                before => Report::continued(Source::ClaudeCli, claude(own, total, usd), before, &Usage::default()),
            }.unwrap();
            let used = report.usage();
            assert_eq!([used.input, used.cached, used.written, used.output], [own[0] + own[1] + own[2], own[1], own[2], own[3]].map(Count::Exact));
            assert_eq!(report.model(), Some("claude-opus-5-6"));
            sum += report.stated_usd().unwrap();
            before = report.total();
            assert_eq!(before, json!({ "modelUsage": claude(own, total, usd)["modelUsage"], "total_cost_usd": usd }));
        }
        assert!((sum - 0.064137).abs() < 1e-9);
        // An older version tells only about the run, also when that was a large one.
        let old = Report::continued(Source::ClaudeCli, claude([9, 90_000, 9000, 50], [9, 90_000, 9000, 50], 0.09), &before, &Usage::default()).unwrap();
        assert_eq!((old.usage().input, old.usage().output, old.stated_usd()), (Count::Exact(99_009), Count::Exact(50), Some(0.09)));

        let codex = |input: u64, cached: u64, output: u64| json!({ "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output, "reasoning_output_tokens": 0 });
        let next = |raw: Value, before: &Value| Report::continued(Source::Codex, raw, before, &Usage::default()).unwrap();
        let second = next(codex(24_918, 12_031, 14), &codex(12_031, 0, 7));
        assert_eq!((second.usage().input, second.usage().cached, second.usage().output), (Count::Exact(12_887), Count::Exact(12_031), Count::Exact(7)));
        let third = next(codex(37_860, 24_918, 21), &second.total());
        assert_eq!((third.usage().input, third.usage().cached, third.check(&third.usage(), None)), (Count::Exact(12_942), Count::Exact(12_887), Check::NoTotal));
        // Its count began again after a compaction.
        assert_eq!(next(codex(5000, 0, 9), &third.total()).usage().input, Count::Exact(5000));

        // Two real runs in one conversation of Antigravity, recorded on 25 December 2026.
        let real = |input: u64, cached: u64, output: u64, thinking: u64| json!({ "input_tokens": input, "output_tokens": output, "thinking_tokens": thinking, "cache_read_tokens": cached, "total_tokens": input + output });
        let (first, second, step) = (real(14_516, 0, 172, 170), real(17_166, 12_355, 215, 211), real(2650, 12_355, 43, 41));
        let steps = Report::new(Source::Antigravity, step).unwrap().usage();
        // The same when the first one was cut short, and what it used until then isn't known.
        for before in [&first, &Value::Null] {
            let report = Report::continued(Source::Antigravity, second.clone(), before, &steps).unwrap();
            assert_eq!((report.usage(), report.check(&report.usage(), None)), (steps, Check::Matches));
            assert_eq!(report.total(), second);
        }
        assert_eq!(Report::continued(Source::Antigravity, second, &Value::Null, &Usage::default()), None);

        // It tells what each step used, so it shows whether the end is about more than this run.
        let gemini = |input: u64, output: u64| json!({ "input_tokens": input, "output_tokens": output, "cache_read_tokens": 0, "total_tokens": input + output });
        let steps = Usage { input: Count::Exact(300), output: Count::Exact(5), ..Default::default() };
        for end in [gemini(300, 5), gemini(1300, 25)] {
            let report = Report::continued(Source::Antigravity, end, &gemini(1000, 20), &steps).unwrap();
            assert_eq!((report.usage().input, report.usage().output, report.check(&report.usage(), None)), (Count::Exact(300), Count::Exact(5), Check::Matches));
        }
    }

    #[test]
    fn missing_is_not_zero() {
        // A crash can leave nothing but zeros.
        let crashed = json!({ "usage": { "input_tokens": 0, "output_tokens": 0 }, "modelUsage": {}, "total_cost_usd": 0 });
        let report = Report::new(Source::ClaudeCli, crashed).unwrap();
        assert_eq!((report.usage(), report.stated_usd(), report.check(&Usage::default(), None)), (Usage::default(), None, Check::NoReport));
        assert_eq!(Report::new(Source::OpenAi, json!({})), None);
        assert_eq!(Report::new(Source::OpenAi, Value::Null), None);

        let rate = model_rate(&ProviderId::ChatGpt, "gpt-6.3-astra").0;
        let unknown = Usage::default();
        assert_eq!((unknown.cost(&rate, true), unknown.saved(&rate, true), unknown.uncached(), unknown.fresh()), (None, None, Count::Missing, Count::Missing));
        let guessed = unknown.or_about(1000, 100);
        assert_eq!((guessed.input, guessed.cached, guessed.uncached(), guessed.fresh()), (Count::About(1000), Count::Missing, Count::Missing, Count::About(1100)));
        assert_eq!((guessed.cost(&rate, true), guessed.saved(&rate, true)), (Some(0.012), None));
        // Something estimated makes the sum an estimate.
        assert_eq!((Count::Exact(1).plus(Count::About(2)), Count::Exact(5).plus(Count::Missing)), (Count::About(3), Count::Missing));
    }

    #[test]
    fn a_difference_shows() {
        let report = Report::new(Source::OpenAi, json!({ "prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 150 })).unwrap();
        assert!(matches!(report.check(&report.usage(), None), Check::Differs(why) if why.contains("110") && why.contains("150")));
        let saved = Usage { input: Count::Exact(90), ..report.usage() };
        assert!(matches!(report.check(&saved, None), Check::Differs(why) if why.contains("90 in")));
        let odd = Report::new(Source::Codex, json!({ "input_tokens": 5, "cached_input_tokens": 9, "output_tokens": 1 })).unwrap();
        assert!(matches!(odd.check(&odd.usage(), None), Check::Differs(_)));
    }

    #[test]
    fn long_requests_cost_more_but_long_turns_do_not() {
        let rate = model_rate(&ProviderId::ChatGpt, "gpt-6.3-astra").0;
        let usage = Usage { input: Count::Exact(300_000), cached: Count::Exact(200_000), output: Count::Exact(1000), ..Default::default() };
        assert_eq!(usage.cost(&rate, true), Some(1.6 + 0.16 + 0.06));
        assert_eq!(usage.cost(&rate, false), Some(0.8 + 0.08 + 0.04));
        // Writing to the cache costs a quarter more, and an hour twice as much as reading anew.
        let claude = model_rate(&ProviderId::Claude, "claude-opus-5-5").0;
        let filled = Usage { input: Count::Exact(1_000_000), written: Count::Exact(1_000_000), written_hour: Count::Exact(500_000), cached: Count::Exact(0), output: Count::Exact(0), ..Default::default() };
        assert_eq!((filled.cost(&claude, true), filled.saved(&claude, true)), (Some(2.5 + 4.0), Some(-2.5)));
    }

    #[test]
    fn keeps_where_a_count_came_from() {
        let usage = Usage { input: Count::Exact(5), output: Count::About(7), ..Default::default() };
        let text = serde_json::to_string(&usage).unwrap();
        assert_eq!(text, r#"{"input":5,"output":{"about":7}}"#);
        assert_eq!(serde_json::from_str::<Usage>(&text).unwrap(), usage);
    }
}
