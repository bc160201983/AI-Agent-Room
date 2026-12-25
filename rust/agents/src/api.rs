//! Talks to the agents that answer through a web API. Mirrors `electron/providers/apiAdapters.ts`.

use crate::cli::new_id;
use crate::http::{self, Call, LOOKUP, Partial, Way};
use crate::pictures::{GONE, opened};
use crate::types::*;
use agent_room_core::catalog::{ModelRate, claude_api_model, claude_version, gemini_api_model, model_output_limit, without_effort};
use agent_room_core::context::js_len;
use agent_room_core::json;
use agent_room_core::model::ProviderId;
use agent_room_core::usage::{Count, Report, Source, Usage};
use base64::Engine;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const ANTHROPIC: &str = "https://api.anthropic.com/v1";
const GOOGLE: &str = "https://generativelanguage.googleapis.com/v1beta";
const OPENAI: &str = "https://api.openai.com/v1";
const OPENROUTER: &str = "https://openrouter.ai/api/v1";
const OLLAMA: &str = "http://127.0.0.1:11434";

const SMALL_OUTPUT_LIMIT: u32 = 4096;
/// Google's documented stand-in for calls that Gemini didn't make, such as those of an agent it takes over from.
const UNSIGNED_CALL: &str = "skip_thought_signature_validator";

/// How long the price list of OpenRouter is used before asking again, also after it could not be read.
const PRICES_LAST: Duration = Duration::from_secs(60 * 60);
const RETRY_PRICES: Duration = Duration::from_secs(60);

struct Prices {
    from: String,
    until: Instant,
    rates: HashMap<String, ModelRate>,
}

#[derive(Default)]
pub struct Api {
    /// Tests send every request to a server on this PC instead.
    stand_in: Option<String>,
    prices: Mutex<Option<Prices>>,
}

/// The images for this turn. They belong to the user's current message, also during a reply with several steps.
fn turn_images(request: &Request, turn: usize) -> Result<Vec<(String, String)>, AgentError> {
    let current = request.messages.iter().rposition(|m| m.role == Role::User && !m.note);
    if current != Some(turn) {
        return Ok(vec![]);
    }
    request.images.iter().map(read_image).collect()
}

fn read_image(image: &Image) -> Result<(String, String), AgentError> {
    let bytes = std::fs::read(&image.path).map_err(|_| AgentError::new("An attached image can't be read any more. Attach it again."))?;
    Ok((image.mime.clone(), base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// A tool result's words, and the picture it shows.
fn tool_result(turn: &Turn, at: usize, opened: &[(usize, &Image)]) -> Result<(String, Option<(String, String)>), AgentError> {
    let image = opened.iter().find(|(place, _)| *place == at).map(|(_, image)| *image);
    let gone = if turn.image.is_some() && image.is_none() { GONE } else { "" };
    Ok((format!("{}{gone}", turn.content), image.map(read_image).transpose()?))
}

/// Roughly what a request costs in tokens, for providers that don't report it.
fn estimated_input(request: &Request) -> u64 {
    estimate_tokens(&(request.system_prompt.clone() + &json!(request.messages).to_string() + &json!(request.tools).to_string()))
}

/// Ollama drops the oldest messages without a word when a request is larger than its context, which is small by default.
/// The size grows in large steps because a new one makes Ollama load the model again.
fn ollama_context(request: &Request) -> u64 {
    let size = js_len(&request.system_prompt) + js_len(&json!(request.messages).to_string()) + js_len(&json!(request.tools).to_string());
    let needed = (size as u64).div_ceil(3) + 4096;
    [8192, 16_384, 32_768, 65_536].into_iter().find(|context| *context >= needed).unwrap_or(131_072)
}

fn text_of(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

fn filled(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn source(provider: &ProviderId) -> Source {
    match provider {
        ProviderId::Claude => Source::ClaudeApi,
        ProviderId::Gemini => Source::Gemini,
        ProviderId::Ollama => Source::Ollama,
        _ => Source::OpenAi,
    }
}

/// What a request used by the provider's report.
fn spent(request: &Request, raw: &Value) -> Spent {
    let report = Report::new(source(&request.provider), raw.clone());
    Spent { usage: report.as_ref().map(Report::usage).unwrap_or_default(), report, ..Default::default() }
}

/// What a request used that never got to its end. Only the final report has the whole output.
fn spent_so_far(request: &Request, partial: Partial) -> Spent {
    let mut spent = spent(request, &partial.usage);
    let output = Count::About((partial.written as u64).div_ceil(4).max(spent.usage.output.known().unwrap_or(0)));
    spent.usage = Usage { output, ..spent.usage }.or_about(estimated_input(request), 0);
    spent
}

/// Fills in the reply's totals, estimated from its size when the provider reported nothing.
fn with_usage(reply: Reply, request: &Request, raw: &Value) -> Reply {
    let mut spent = spent(request, raw);
    if spent.usage.input.is_missing() || spent.usage.output.is_missing() {
        spent.usage = spent.usage.or_about(estimated_input(request), estimate_tokens(&reply.text).max(1));
    }
    let total = |count: Count| count.known().unwrap_or(0);
    Reply { input_tokens: total(spent.usage.input), output_tokens: total(spent.usage.output), spent, ..reply }
}

fn functions(tools: &[Tool]) -> Value {
    tools.iter().map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.parameters } })).collect()
}

/// Some models and accounts allow less output than requested. Tries once more with a smaller limit.
fn with_output_limit(limit: Option<u32>, send: impl Fn(Option<u32>) -> Result<Value, AgentError>) -> Result<Value, AgentError> {
    let error = match send(limit) {
        Err(error) if matches!(error.status, Some(400 | 402 | 422)) && limit.is_some_and(|l| l > SMALL_OUTPUT_LIMIT) => error,
        other => return other,
    };
    if TOO_LARGE.is_match(&error.message) { send(Some(SMALL_OUTPUT_LIMIT)) } else { Err(error) }
}

crate::events::patterns! {
    TOO_LARGE = r"(?i)max_?(completion_|output_)?tokens|maxOutputTokens|maximum context length|maximum .*(output|completion) tokens";
    GEMINI_VERSION = r"(?i)gemini-([0-9]+)";
    GEMINI_EXTRA_HIGH = r"(?i)gemini-(4-(neon|hydrogen)|helium)";
}

/// Asks Claude to keep what it reads for the next step, which sends all of it again. Three marks: after the tools and
/// instructions, where the step before this one ended, and at the end. Claude looks back only 20 blocks from a mark, and
/// one step can add more than that.
fn cache_claude(body: &mut Value, messages: &mut [Value]) {
    let mark = json!({ "type": "ephemeral" });
    if filled(&body["system"]).is_some() {
        body["system"] = json!([{ "type": "text", "text": body["system"], "cache_control": mark }]);
    }
    let before = messages.iter().rposition(|m| m["role"] == "assistant").and_then(|last| messages[..last].last_mut()).filter(|m| m["role"] == "user");
    if let Some(message) = before {
        if message["content"].is_string() {
            message["content"] = json!([{ "type": "text", "text": message["content"] }]);
        }
        // Claude rejects a mark on an empty text.
        if let Some(block) = message["content"].as_array_mut().and_then(|blocks| blocks.last_mut()).filter(|block| block["text"] != "") {
            block["cache_control"] = mark.clone();
        }
    }
    body["cache_control"] = mark;
}

fn is_thinking(block: &Value) -> bool {
    matches!(text_of(&block["type"]), "thinking" | "redacted_thinking")
}

/// Gemini 3 and later take a thinking level. Earlier models take a token budget. Each rejects the other.
fn gemini_thinking(model: &str, current: bool, effort: &str) -> Value {
    if !current {
        let budget = match effort {
            "low" => 2048,
            "medium" => 8192,
            "high" => 16_384,
            _ => 24_576,
        };
        return json!({ "thinkingBudget": budget });
    }
    let level = match effort {
        "low" => "LOW",
        "medium" => "MEDIUM",
        "high" => "HIGH",
        _ if GEMINI_EXTRA_HIGH.is_match(model) => "XHIGH",
        _ => "HIGH",
    };
    json!({ "thinkingLevel": level })
}

impl Api {
    pub fn standing_in(server: String) -> Self {
        Api { stand_in: Some(server), ..Default::default() }
    }

    fn send(&self, mut call: Call, way: &Way) -> Result<Value, AgentError> {
        if let Some(server) = &self.stand_in {
            call.url = format!("{server}/{}", call.url.split_once("://").map_or(call.url.as_str(), |(_, rest)| rest));
        }
        http::send(&call, way)
    }

    fn post(&self, request: &Request, label: &str, url: String, headers: Vec<(&'static str, String)>, body: Value) -> Result<Value, AgentError> {
        let partial = Mutex::default();
        let way = Way { label, watch: &request.watch, cancel: &request.cancel, limit: request.time_limit, patient: request.provider == ProviderId::Ollama, partial: &partial };
        let answer = self.send(Call { url, headers, body: Some(body) }, &way);
        answer.map_err(|error| {
            let partial = partial.into_inner().unwrap_or_else(PoisonError::into_inner);
            if partial.taken { error.after(spent_so_far(request, partial)) } else { error }
        })
    }

    pub fn complete(&self, request: &Request) -> Result<Reply, AgentError> {
        match request.provider {
            ProviderId::Claude => self.claude(request),
            ProviderId::ChatGpt => self.openai(request, "ChatGPT API", OPENAI),
            ProviderId::Gemini => self.gemini(request),
            ProviderId::Ollama => self.ollama(request),
            ProviderId::OpenRouter => self.openai(request, "OpenRouter API", OPENROUTER),
            ProviderId::Other(_) => Err(AgentError::new(format!("Unsupported provider: {}", request.provider))),
        }
    }

    fn claude(&self, request: &Request) -> Result<Reply, AgentError> {
        let key = key(request).ok_or_else(|| AgentError::new("Anthropic API key is missing. Add it in Settings or switch Claude to Local CLI."))?;
        let model = claude_api_model(&request.model);
        let live = request.watch.progress;
        // Earlier tool calls also need their definitions after the model can no longer use them.
        let (tools, open) = request.offered();
        let mut body = json!({ "model": model, "stream": live, "system": request.system_prompt });
        if !tools.is_empty() {
            let define = |tool: &Tool| {
                let mut tool = json!({ "name": tool.name, "description": tool.description, "input_schema": tool.parameters });
                if live {
                    // Send long inputs, such as whole files, as they are written.
                    tool["eager_input_streaming"] = true.into();
                }
                tool
            };
            body["tools"] = tools.iter().map(define).collect();
            if !open {
                body["tool_choice"] = json!({ "type": "none" });
            }
        }

        // Claude 4.6 and later choose how much to think. Earlier models need a token budget.
        let version = claude_version(&model).unwrap_or(u32::MAX);
        let adaptive = version >= 406;
        let before = |messages: &[Value]| {
            let all = json!([body["system"], body.get("tools"), messages]).to_string();
            Sha256::digest(all).iter().map(|byte| format!("{byte:02x}")).collect::<String>()
        };
        let opened = opened(request);
        let mut messages: Vec<Value> = Vec::new();
        let mut after_tool = false;
        for (i, m) in request.messages.iter().enumerate() {
            let joins = std::mem::replace(&mut after_tool, m.role == Role::Tool);
            let last = |messages: &mut Vec<Value>, part: Value| {
                // Results for one set of tool calls, and a message the user sent meanwhile, belong in a single message.
                match messages.last_mut().and_then(|m| m["content"].as_array_mut()).filter(|_| joins) {
                    Some(parts) => parts.push(part),
                    None => messages.push(json!({ "role": "user", "content": [part] })),
                }
            };
            match m.role {
                Role::Tool => {
                    let (text, picture) = tool_result(m, i, &opened)?;
                    let content = match picture {
                        Some((mime, data)) => json!([{ "type": "text", "text": text }, { "type": "image", "source": { "type": "base64", "media_type": mime, "data": data } }]),
                        None => json!(text),
                    };
                    last(&mut messages, json!({ "type": "tool_result", "tool_use_id": m.tool_call_id.as_deref().filter(|id| !id.is_empty()).unwrap_or("tool-call"), "content": content }));
                }
                Role::User if m.note && joins => last(&mut messages, json!({ "type": "text", "text": m.content })),
                Role::User => {
                    let images = turn_images(request, i)?;
                    let content = if images.is_empty() {
                        json!(m.content)
                    } else {
                        let image = |(mime, data): (String, String)| json!({ "type": "image", "source": { "type": "base64", "media_type": mime, "data": data } });
                        images.into_iter().map(image).chain([json!({ "type": "text", "text": m.content })]).collect()
                    };
                    messages.push(json!({ "role": "user", "content": content }));
                }
                Role::Assistant => {
                    let content: Vec<Value> = match &m.replay {
                        // Current models reject earlier thinking if anything before it has changed since.
                        Some(replay) => {
                            let keep_thinking = !adaptive || replay.prefix == before(&messages);
                            replay.content.iter().filter(|block| keep_thinking || !is_thinking(block)).cloned().collect()
                        }
                        None => {
                            let text = Some(&m.content).filter(|t| !t.trim().is_empty()).map(|text| json!({ "type": "text", "text": text }));
                            let calls = m.tool_calls.iter().map(|c| json!({ "type": "tool_use", "id": c.id, "name": c.name, "input": c.arguments }));
                            text.into_iter().chain(calls).collect()
                        }
                    };
                    if !content.is_empty() {
                        messages.push(json!({ "role": "assistant", "content": content }));
                    }
                }
            }
        }

        let effort = request.effort();
        let budget = match effort {
            Some("low") => 2048,
            Some("medium") => 6144,
            Some("high") => 16_384,
            Some("xhigh") => 32_768,
            Some("max") => 49_152,
            _ => 0,
        };
        let limit = request.max_output_tokens.unwrap_or(budget + 4096).min(model_output_limit(&ProviderId::Claude, &model));
        let mut extra = json!({ "max_tokens": limit });
        // With a token budget, tool calls from an agent without thinking can't be continued.
        let continues = || request.messages.iter().all(|m| m.tool_calls.is_empty() || m.replay.as_ref().is_some_and(|r| r.content.iter().any(is_thinking)));
        if let Some(effort) = effort {
            if adaptive {
                extra["thinking"] = json!({ "type": "adaptive" });
                // Extra high arrived after 4.6.
                extra["output_config"] = json!({ "effort": if effort == "xhigh" && version == 406 { "high" } else { effort } });
            } else if limit > 2048 && continues() {
                extra["thinking"] = json!({ "type": "enabled", "budget_tokens": budget.min(limit - 1024) });
            }
        }
        let prefix = before(&messages);
        if body["tools"].is_array() {
            cache_claude(&mut body, &mut messages);
        }
        body["messages"] = messages.into();
        merge(&mut body, extra);

        let headers = vec![("x-api-key", key.to_owned()), ("anthropic-version", "2023-06-01".into())];
        let mut data = self.post(request, "Claude API", format!("{ANTHROPIC}/messages"), headers, body)?;
        let stopped = text_of(&data["stop_reason"]);
        if stopped == "refusal" {
            let category = filled(&data["stop_details"]["category"]).map(|c| format!(" ({c})")).unwrap_or_default();
            return Err(AgentError::new(format!("Claude declined this request{category}. Rephrase it or choose another model.")).after(spent(request, &data["usage"])));
        }
        let truncated = matches!(stopped, "max_tokens" | "model_context_window_exceeded");
        let mut content = match data["content"].take() {
            Value::Array(blocks) => blocks,
            _ => vec![],
        };
        content.retain(|block| block["type"] != "text" || !text_of(&block["text"]).trim().is_empty());
        let mut calls = Vec::new();
        let count_blocks = content.len();
        for (i, block) in content.iter_mut().enumerate() {
            let unreadable = block.as_object_mut().is_some_and(|b| b.shift_remove("unreadable").is_some());
            let Some(name) = filled(&block["name"]).filter(|_| block["type"] == "tool_use").map(str::to_owned) else { continue };
            let error = if truncated && i + 1 == count_blocks { Some(CUT_OFF_CALL) } else { Some(UNREADABLE_CALL).filter(|_| unreadable) };
            let call = ToolCall {
                id: filled(&block["id"]).map_or_else(new_id, str::to_owned),
                name,
                arguments: block["input"].as_object().cloned().unwrap_or_default(),
                gemini: None,
                error: error.map(str::to_owned),
            };
            block["id"] = json!(call.id);
            block["input"] = json!(call.arguments);
            calls.push(call);
        }
        let texts: Vec<_> = content.iter().filter(|b| b["type"] == "text").map(|b| text_of(&b["text"])).collect();
        let text = texts.join("\n").trim().to_owned();
        // A thinking block that was cut off has no signature and can't be sent back.
        let mut thinking = content.iter().filter(|b| is_thinking(b)).peekable();
        let replays = thinking.peek().is_some() && thinking.all(|b| filled(&b["signature"]).or(filled(&b["data"])).is_some());
        let reply = Reply {
            text,
            tool_calls: calls,
            raw_model: filled(&data["model"]).unwrap_or(&model).to_owned(),
            truncated,
            replay: replays.then_some(Replay { prefix, content }),
            ..Default::default()
        };
        Ok(with_usage(reply, request, &data["usage"]))
    }

    fn openai(&self, request: &Request, label: &str, usual: &str) -> Result<Reply, AgentError> {
        let Some(key) = key(request) else {
            let or = if request.provider == ProviderId::ChatGpt { " or switch ChatGPT to Local Codex CLI" } else { "" };
            return Err(AgentError::new(format!("{label} key is missing. Add it in Settings{or}.")));
        };
        let mut messages = vec![json!({ "role": "system", "content": request.system_prompt })];
        let opened = opened(request);
        // Tool results can't hold pictures here, so they follow once all results of the step are in.
        let mut pictures: Vec<Value> = Vec::new();
        let show = |messages: &mut Vec<Value>, pictures: &mut Vec<Value>| {
            if !pictures.is_empty() {
                let content: Vec<Value> = [json!({ "type": "text", "text": "The pictures you opened, in order:" })].into_iter().chain(pictures.drain(..)).collect();
                messages.push(json!({ "role": "user", "content": content }));
            }
        };
        for (i, m) in request.messages.iter().enumerate() {
            if m.role != Role::Tool {
                show(&mut messages, &mut pictures);
            }
            messages.push(match m.role {
                Role::User => {
                    let images = turn_images(request, i)?;
                    let content = if images.is_empty() {
                        json!(m.content)
                    } else {
                        let image = |(mime, data): (String, String)| json!({ "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{data}") } });
                        [json!({ "type": "text", "text": m.content })].into_iter().chain(images.into_iter().map(image)).collect()
                    };
                    json!({ "role": "user", "content": content })
                }
                Role::Assistant => {
                    let mut message = json!({ "role": "assistant", "content": Some(&m.content).filter(|c| !c.is_empty()) });
                    if !m.tool_calls.is_empty() {
                        let call = |c: &ToolCall| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": Value::Object(c.arguments.clone()).to_string() } });
                        message["tool_calls"] = m.tool_calls.iter().map(call).collect();
                    }
                    message
                }
                Role::Tool => {
                    let (text, picture) = tool_result(m, i, &opened)?;
                    pictures.extend(picture.map(|(mime, data)| json!({ "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{data}") } })));
                    json!({ "role": "tool", "tool_call_id": m.tool_call_id.as_deref().filter(|id| !id.is_empty()).unwrap_or("tool-call"), "content": text })
                }
            });
        }
        show(&mut messages, &mut pictures);
        let mut body = json!({ "model": request.model().unwrap_or("gpt-4.1"), "messages": messages });
        if request.watch.progress {
            merge(&mut body, json!({ "stream": true, "stream_options": { "include_usage": true } }));
        }
        if let Some(effort) = request.effort().filter(|_| !without_effort(&request.provider, &request.model)) {
            body["reasoning_effort"] = json!(if effort == "max" { "xhigh" } else { effort });
        }
        let (tools, open) = request.offered();
        if !tools.is_empty() {
            body["tools"] = functions(tools);
            if !open {
                body["tool_choice"] = "none".into();
            }
            // OpenRouter passes this on to Claude. Other models find what they read before on their own.
            if request.provider == ProviderId::OpenRouter && request.model.trim().to_lowercase().starts_with("anthropic/") {
                body["cache_control"] = json!({ "type": "ephemeral" });
            }
        }
        let mut headers = vec![("authorization", format!("Bearer {}", key.trim()))];
        if request.provider == ProviderId::OpenRouter {
            headers.extend([("http-referer", "https://ai-agent-room.local".into()), ("x-title", "AI Agent Room".into())]);
        }
        let url = format!("{}/chat/completions", base(request.base_url.as_deref(), usual));
        let data = with_output_limit(request.max_output_tokens, |limit| {
            let mut body = body.clone();
            if let Some(limit) = limit.filter(|l| *l > 0) {
                body["max_completion_tokens"] = limit.into();
            }
            self.post(request, label, url.clone(), headers.clone(), body)
        })?;

        let choice = &data["choices"][0];
        let text = text_of(&choice["message"]["content"]).trim().to_owned();
        let truncated = choice["finish_reason"] == "length";
        let asked = choice["message"]["tool_calls"].as_array().map_or(&[][..], Vec::as_slice);
        let mut calls = Vec::new();
        for (i, call) in asked.iter().enumerate() {
            let Some(name) = filled(&call["function"]["name"]) else { continue };
            let input = filled(&call["function"]["arguments"]).map_or(Some(Map::new()), |text| json::parse::<Map<String, Value>>(text).ok());
            let error = if truncated && i + 1 == asked.len() { Some(CUT_OFF_CALL) } else { Some(UNREADABLE_CALL).filter(|_| input.is_none()) };
            calls.push(ToolCall {
                id: filled(&call["id"]).map_or_else(new_id, str::to_owned),
                name: name.to_owned(),
                arguments: input.unwrap_or_default(),
                gemini: None,
                error: error.map(str::to_owned),
            });
        }
        let reply = with_usage(Reply { text, tool_calls: calls, raw_model: filled(&data["model"]).unwrap_or(&request.model).to_owned(), truncated, ..Default::default() }, request, &data["usage"]);
        let cost_usd = reply.spent.report.as_ref().filter(|_| request.provider == ProviderId::OpenRouter).and_then(Report::stated_usd);
        Ok(Reply { cost_usd, ..reply })
    }

    fn gemini(&self, request: &Request) -> Result<Reply, AgentError> {
        let key = key(request).ok_or_else(|| AgentError::new("Gemini API key is missing. Add it in Settings or install Gemini CLI."))?;
        let model = gemini_api_model(&request.model);
        // Names without a version, such as gemini-flash-latest, point to current models.
        let current = GEMINI_VERSION.captures(&model).and_then(|found| found[1].parse::<u32>().ok()).is_none_or(|version| version >= 3);
        let mut contents: Vec<Value> = Vec::new();
        let opened = opened(request);
        let mut ids = HashSet::new();
        let mut after_tool = false;
        for (i, m) in request.messages.iter().enumerate() {
            let grouped = std::mem::replace(&mut after_tool, m.role == Role::Tool);
            match m.role {
                Role::User => {
                    let image = |(mime, data): (String, String)| json!({ "inlineData": { "mimeType": mime, "data": data } });
                    let parts = [json!({ "text": m.content })].into_iter().chain(turn_images(request, i)?.into_iter().map(image));
                    // A message the user sent while the agent worked follows the results in the same turn.
                    match contents.last_mut().and_then(|c| c["parts"].as_array_mut()).filter(|_| grouped && m.note) {
                        Some(open) => open.extend(parts),
                        None => contents.push(json!({ "role": "user", "parts": parts.collect::<Vec<_>>() })),
                    }
                }
                Role::Assistant => {
                    let mut parts: Vec<Value> = Some(&m.content).filter(|t| !t.is_empty()).map(|text| json!({ "text": text })).into_iter().collect();
                    let signature = |c: &ToolCall| c.gemini.as_ref().and_then(|g| g.signature.clone()).filter(|s| !s.is_empty());
                    let signed = m.tool_calls.iter().any(|c| signature(c).is_some());
                    for (i, call) in m.tool_calls.iter().enumerate() {
                        let mut function = Map::new();
                        if let Some(id) = call.gemini.as_ref().and_then(|g| g.id.as_deref()).filter(|id| !id.is_empty()) {
                            ids.insert(id);
                            function.insert("id".into(), id.into());
                        }
                        function.insert("name".into(), json!(call.name));
                        function.insert("args".into(), json!(call.arguments));
                        let mut part = json!({ "functionCall": function });
                        // Current models reject a step if its first call has no signature.
                        if let Some(signature) = signature(call).or_else(|| (current && !signed && i == 0).then(|| UNSIGNED_CALL.to_owned())) {
                            part["thoughtSignature"] = json!(signature);
                        }
                        parts.push(part);
                    }
                    if parts.is_empty() {
                        parts.push(json!({ "text": "" }));
                    }
                    contents.push(json!({ "role": "model", "parts": parts }));
                }
                Role::Tool => {
                    // Google takes only an object here.
                    let (text, picture) = tool_result(m, i, &opened)?;
                    let response = json::parse::<Map<String, Value>>(&text).map_or_else(|_| json!({ "result": text }), Value::Object);
                    let mut result = json!({ "name": m.tool_name.as_deref().filter(|n| !n.is_empty()).unwrap_or("tool"), "response": response });
                    if let Some(id) = m.tool_call_id.as_deref().filter(|id| ids.contains(id)) {
                        result["id"] = json!(id);
                    }
                    let shown = picture.map(|(mime, data)| json!({ "inlineData": { "mimeType": mime, "data": data } }));
                    let parts = [json!({ "functionResponse": result })].into_iter().chain(shown);
                    // Results for one set of calls belong together.
                    match contents.last_mut().and_then(|c| c["parts"].as_array_mut()).filter(|_| grouped) {
                        Some(open) => open.extend(parts),
                        None => contents.push(json!({ "role": "user", "parts": parts.collect::<Vec<_>>() })),
                    }
                }
            }
        }
        let mut body = json!({ "systemInstruction": { "parts": [{ "text": request.system_prompt }] }, "contents": contents });
        if let Some(effort) = request.effort() {
            body["generationConfig"] = json!({ "thinkingConfig": gemini_thinking(&model, current, effort) });
        }
        let (tools, open) = request.offered();
        if !tools.is_empty() {
            let define = |t: &Tool| json!({ "name": t.name, "description": t.description, "parameters": t.parameters });
            body["tools"] = json!([{ "functionDeclarations": tools.iter().map(define).collect::<Vec<_>>() }]);
            if !open {
                body["toolConfig"] = json!({ "functionCallingConfig": { "mode": "NONE" } });
            }
        }
        let method = if request.watch.progress { "streamGenerateContent?alt=sse" } else { "generateContent" };
        let url = format!("{GOOGLE}/models/{}:{method}", url_part(&model));
        let data = with_output_limit(request.max_output_tokens, |limit| {
            let mut body = body.clone();
            if let Some(limit) = limit.filter(|l| *l > 0) {
                body["generationConfig"]["maxOutputTokens"] = limit.into();
            }
            self.post(request, "Gemini API", url.clone(), vec![("x-goog-api-key", key.to_owned())], body)
        })?;

        let candidate = &data["candidates"][0];
        let (mut texts, mut calls) = (Vec::new(), Vec::new());
        for part in candidate["content"]["parts"].as_array().into_iter().flatten() {
            let function = &part["functionCall"];
            if let Some(text) = filled(&part["text"]) {
                if part["thought"] != true {
                    texts.push(text);
                }
            } else if let Some(name) = filled(&function["name"]) {
                let (id, signature) = (filled(&function["id"]).map(str::to_owned), filled(&part["thoughtSignature"]).map(str::to_owned));
                calls.push(ToolCall {
                    id: id.clone().unwrap_or_else(new_id),
                    name: name.to_owned(),
                    arguments: function["args"].as_object().cloned().unwrap_or_default(),
                    gemini: (id.is_some() || signature.is_some()).then_some(GeminiCall { id, signature }),
                    error: None,
                });
            }
        }
        let text = texts.join("\n").trim().to_owned();
        let reason = text_of(&candidate["finishReason"]);
        if text.is_empty() && calls.is_empty() && !matches!(reason, "" | "STOP" | "MAX_TOKENS") {
            let message = format!("Gemini stopped without an answer ({}). Try again.", reason.to_lowercase().replace('_', " "));
            return Err(AgentError { retryable: reason.contains("CALL") || reason.contains("SIGNATURE"), ..AgentError::new(message) }.after(spent(request, &data["usageMetadata"])));
        }
        let reply = Reply { text, tool_calls: calls, truncated: reason == "MAX_TOKENS", raw_model: model, ..Default::default() };
        Ok(with_usage(reply, request, &data["usageMetadata"]))
    }

    fn ollama(&self, request: &Request) -> Result<Reply, AgentError> {
        let mut messages = vec![json!({ "role": "system", "content": request.system_prompt })];
        for (i, m) in request.messages.iter().enumerate() {
            messages.push(match m.role {
                Role::Tool => json!({ "role": "user", "content": format!("Tool ({}) output:\n{}", m.tool_name.as_deref().filter(|n| !n.is_empty()).unwrap_or("tool"), m.content) }),
                role => {
                    let mut message = json!({ "role": role, "content": m.content });
                    let images = if role == Role::User { turn_images(request, i)? } else { vec![] };
                    if !images.is_empty() {
                        message["images"] = images.into_iter().map(|(_, data)| data).collect();
                    }
                    if !m.tool_calls.is_empty() {
                        message["tool_calls"] = m.tool_calls.iter().map(|c| json!({ "function": { "name": c.name, "arguments": c.arguments } })).collect();
                    }
                    message
                }
            });
        }
        let model = Some(request.model.as_str()).filter(|m| !m.is_empty()).unwrap_or("llama3.2");
        let mut body = json!({ "model": model, "messages": messages, "stream": request.watch.progress, "options": { "num_ctx": ollama_context(request) } });
        if !request.tools.is_empty() {
            body["tools"] = functions(&request.tools);
        }
        let data = self.post(request, "Ollama", format!("{}/api/chat", base(request.base_url.as_deref(), OLLAMA)), vec![], body)?;
        let text = text_of(&data["message"]["content"]).trim().to_owned();
        let calls = data["message"]["tool_calls"].as_array().into_iter().flatten().filter_map(|call| {
            Some(ToolCall { id: new_id(), name: filled(&call["function"]["name"])?.to_owned(), arguments: call["function"]["arguments"].as_object().cloned().unwrap_or_default(), ..Default::default() })
        });
        let reply = Reply {
            tool_calls: calls.collect(),
            text,
            truncated: data["done_reason"] == "length",
            raw_model: filled(&data["model"]).unwrap_or(&request.model).to_owned(),
            ..Default::default()
        };
        // Its report lies between the words of the reply, which don't belong in it.
        let raw = ["prompt_eval_count", "prompt_eval_cached_count", "eval_count"].into_iter().filter(|name| data[*name].is_number()).map(|name| (name.to_owned(), data[name].clone())).collect();
        Ok(with_usage(reply, request, &Value::Object(raw)))
    }

    fn read(&self, label: &str, url: String, headers: Vec<(&'static str, String)>, limit: Duration) -> Result<Value, AgentError> {
        self.send(Call { url, headers, body: None }, &Way { label, watch: &Watch::default(), cancel: &Default::default(), limit: Some(limit), patient: false, partial: &Default::default() })
    }

    /// The models this agent offers. Empty when they can't be read.
    pub fn models(&self, id: &ProviderId, key: Option<&str>, base_url: Option<&str>) -> Vec<String> {
        let key = key.map(str::trim).filter(|k| !k.is_empty()).map(str::to_owned);
        let names = |list: &Value, field: &str| -> Vec<String> { list.as_array().into_iter().flatten().filter_map(|m| filled(&m[field])).map(str::to_owned).collect() };
        let read = |url: String, headers| self.read("Models", url, headers, LOOKUP).unwrap_or_default();
        match (id, key) {
            (ProviderId::Ollama, _) => names(&read(format!("{}/api/tags", base(base_url, OLLAMA)), vec![])["models"], "name"),
            (ProviderId::Claude, Some(key)) => {
                names(&read(format!("{ANTHROPIC}/models?limit=100"), vec![("x-api-key", key), ("anthropic-version", "2023-06-01".into())])["data"], "id")
            }
            (ProviderId::Gemini, Some(key)) => {
                let list = read(format!("{GOOGLE}/models?pageSize=100"), vec![("x-goog-api-key", key)]);
                let answers = |m: &&Value| m["supportedGenerationMethods"].as_array().is_none_or(|methods| methods.iter().any(|method| method == "generateContent"));
                list["models"].as_array().into_iter().flatten().filter(answers).filter_map(|m| filled(&m["name"]))
                    .map(|name| name.strip_prefix("models/").unwrap_or(name).to_owned()).collect()
            }
            (ProviderId::ChatGpt | ProviderId::OpenRouter, Some(key)) => {
                let usual = if *id == ProviderId::OpenRouter { OPENROUTER } else { OPENAI };
                let mut list = names(&read(format!("{}/models", base(base_url, usual)), vec![("authorization", format!("Bearer {key}"))])["data"], "id");
                list.truncate(120);
                list
            }
            _ => vec![],
        }
    }

    /// What OpenRouter charges for a model. It publishes its prices, so this needs no key and sends nothing private.
    pub fn openrouter_rate(&self, model: &str, base_url: Option<&str>) -> Option<ModelRate> {
        let url = format!("{}/models", base(base_url, OPENROUTER));
        let mut prices = self.prices.lock().unwrap_or_else(PoisonError::into_inner);
        if prices.as_ref().is_none_or(|p| p.from != url || p.until <= Instant::now()) {
            let list = self.read("OpenRouter prices", url.clone(), vec![], Duration::from_secs(5));
            // Without them the app's own table is used for now.
            let until = Instant::now() + if list.is_ok() { PRICES_LAST } else { RETRY_PRICES };
            let price = |value: &Value| value.as_str().and_then(|v| v.trim().parse::<f64>().ok()).or(value.as_f64()).map(|v| v * 1_000_000.0);
            let rate = |m: &Value| {
                let (input, output) = (price(&m["pricing"]["prompt"])?, price(&m["pricing"]["completion"])?);
                // Routers report -1 because the price depends on the model they choose.
                (input >= 0.0 && output >= 0.0).then_some(())?;
                Some((filled(&m["id"])?.to_lowercase(), {
                    // Without a price of its own, input from a cache costs the same as any other.
                    let cached = price(&m["pricing"]["input_cache_read"]).filter(|p| *p >= 0.0).unwrap_or(input);
                    let write = price(&m["pricing"]["input_cache_write"]).filter(|p| *p > 0.0 && input > 0.0).map_or(1.0, |p| p / input);
                    ModelRate { write, write_hour: write, ..ModelRate::new(input, output).cached(cached) }
                }))
            };
            let rates = list.unwrap_or_default()["data"].as_array().into_iter().flatten().filter_map(rate).collect();
            *prices = Some(Prices { from: url, until, rates });
        }
        prices.as_ref()?.rates.get(&model.trim().to_lowercase()).copied()
    }
}

fn key(request: &Request) -> Option<&str> {
    request.api_key.as_deref().filter(|key| !key.is_empty())
}

fn base<'a>(chosen: Option<&'a str>, usual: &'a str) -> &'a str {
    chosen.filter(|url| !url.is_empty()).unwrap_or(usual).trim_end_matches('/')
}

fn merge(into: &mut Value, fields: Value) {
    if let (Value::Object(into), Value::Object(fields)) = (into, fields) {
        into.extend(fields);
    }
}

/// Escapes a name for an address, as `encodeURIComponent` does.
fn url_part(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b);
    text.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
