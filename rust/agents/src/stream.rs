//! Turns the pieces of a streamed API reply into the same shape as a reply that arrives whole. Mirrors
//! `electron/providers/stream.ts`.

use crate::http::Partial;
use crate::types::*;
use agent_room_core::json;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Claude,
    OpenAi,
    Gemini,
    Ollama,
}

pub struct StreamReader<'a> {
    watch: &'a Watch,
    partial: &'a Mutex<Partial>,
    pending: Vec<u8>,
    result: Map<String, Value>,
    text: String,
    format: Option<Format>,
    /// Everything the provider sent has been read.
    pub done: bool,
    completed: bool,
    finish: Option<Value>,
    /// Claude's content, and the input of its tool calls as it is written.
    blocks: BTreeMap<u64, Value>,
    inputs: BTreeMap<u64, String>,
    calls: BTreeMap<u64, Value>,
    parts: Vec<Value>,
}

fn filled(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// Takes a part out, or nothing. Indexing would panic on a list that is shorter than expected.
fn take(value: &mut Value, at: &str) -> Value {
    value.pointer_mut(at).map(Value::take).unwrap_or_default()
}

fn append(object: &mut Value, key: &str, text: &str) {
    let before = object[key].as_str().unwrap_or("").to_owned();
    object[key] = Value::String(before + text);
}

impl<'a> StreamReader<'a> {
    pub fn new(watch: &'a Watch, partial: &'a Mutex<Partial>) -> Self {
        StreamReader {
            watch,
            partial,
            pending: Vec::new(),
            result: Map::new(),
            text: String::new(),
            format: None,
            done: false,
            completed: false,
            finish: None,
            blocks: BTreeMap::new(),
            inputs: BTreeMap::new(),
            calls: BTreeMap::new(),
            parts: Vec::new(),
        }
    }

    /// Takes the reply as it arrives. A piece may end anywhere.
    pub fn write(&mut self, chunk: &[u8]) -> Result<(), String> {
        self.pending.extend_from_slice(chunk);
        let Some(end) = self.pending.iter().rposition(|b| *b == b'\n') else { return Ok(()) };
        let rest = self.pending.split_off(end + 1);
        let lines = std::mem::replace(&mut self.pending, rest);
        self.lines(&lines)
    }

    fn lines(&mut self, lines: &[u8]) -> Result<(), String> {
        for line in String::from_utf8_lossy(lines).lines() {
            if self.done {
                break;
            }
            let data = line.strip_prefix("data:").unwrap_or(line).trim();
            if data == "[DONE]" {
                (self.done, self.completed) = (true, true);
            } else if data.starts_with('{') {
                let event: Value = json::parse(data).map_err(|e| format!("The provider sent an unreadable piece ({e})."))?;
                let error = &event["error"];
                if !error.is_null() && *error != false {
                    return Err(filled(&error["message"]).or(error.as_str()).map_or_else(|| error.to_string(), str::to_owned));
                }
                self.event(event);
                let mut partial = self.partial.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(usage) = self.result.get("usage").or(self.result.get("usageMetadata")) {
                    partial.usage.clone_from(usage);
                }
            }
        }
        Ok(())
    }

    fn wrote(&self, text: &str) {
        self.partial.lock().unwrap_or_else(PoisonError::into_inner).written += text.len();
    }

    fn writing(&self) {
        self.watch.tell(Event::Writing);
    }

    fn say(&mut self, text: &Value) {
        if let Some(text) = filled(text) {
            self.wrote(text);
            self.text.push_str(text);
            self.writing();
            if self.watch.progress {
                self.watch.tell(Event::Progress(self.text.clone()));
            }
        }
    }

    fn event(&mut self, mut item: Value) {
        let finish = [&item["choices"][0]["finish_reason"], &item["candidates"][0]["finishReason"]].into_iter().find(|f| filled(f).is_some()).cloned();
        self.completed |= finish.is_some() || item["type"] == "message_stop" || item["done"] == true;
        self.finish = finish.or(self.finish.take());
        if filled(&item["model"]).is_some() {
            self.result.insert("model".into(), item["model"].clone());
        }
        if item["choices"].is_array() {
            self.format = Some(Format::OpenAi);
            if item["usage"].is_object() {
                self.result.insert("usage".into(), take(&mut item, "/usage"));
            }
            let delta = take(&mut item, "/choices/0/delta");
            self.say(&delta["content"]);
            for call in delta["tool_calls"].as_array().into_iter().flatten() {
                self.writing();
                let entry = self.calls.entry(call["index"].as_u64().unwrap_or(0)).or_insert_with(|| json!({ "function": { "name": "", "arguments": "" } }));
                if filled(&call["id"]).is_some() {
                    entry["id"] = call["id"].clone();
                }
                for key in ["name", "arguments"] {
                    let text = call["function"][key].as_str().unwrap_or("");
                    append(&mut entry["function"], key, text);
                    self.partial.lock().unwrap_or_else(PoisonError::into_inner).written += text.len();
                }
            }
        } else if filled(&item["type"]).is_some() {
            self.format = Some(Format::Claude);
            self.claude(item);
        } else if item["candidates"].is_array() || item["usageMetadata"].is_object() {
            self.format = Some(Format::Gemini);
            if item["usageMetadata"].is_object() {
                self.result.insert("usageMetadata".into(), take(&mut item, "/usageMetadata"));
            }
            if let Value::Array(parts) = take(&mut item, "/candidates/0/content/parts") {
                for part in parts {
                    if part["thought"] != true {
                        self.say(&part["text"]);
                    }
                    if part["functionCall"].is_object() {
                        self.parts.push(part);
                        self.writing();
                    }
                }
            }
        } else if item["message"].is_object() {
            self.format = Some(Format::Ollama);
            let message = take(&mut item, "/message");
            self.say(&message["content"]);
            if let Some(calls) = message["tool_calls"].as_array().filter(|c| !c.is_empty()) {
                for call in calls {
                    self.calls.insert(self.calls.len() as u64, call.clone());
                }
                self.writing();
            }
            self.merge(item);
        }
    }

    fn merge(&mut self, fields: Value) {
        if let Value::Object(fields) = fields {
            self.result.extend(fields);
        }
    }

    fn claude(&mut self, mut item: Value) {
        let kind = item["type"].as_str().unwrap_or("").to_owned();
        let index = item["index"].as_u64().unwrap_or(0);
        match kind.as_str() {
            "message_start" => self.merge(take(&mut item, "/message")),
            "message_delta" => self.merge(take(&mut item, "/delta")),
            "content_block_start" => {
                let block = take(&mut item, "/content_block");
                if block["type"] == "tool_use" {
                    self.writing();
                }
                self.blocks.insert(index, block);
            }
            "content_block_delta" => {
                let delta = &item["delta"];
                let Some(block) = self.blocks.get_mut(&index).filter(|b| b.is_object()) else { return };
                for key in ["text", "thinking", "signature"] {
                    if let Some(text) = filled(&delta[key]) {
                        append(block, key, text);
                        if key == "thinking" {
                            self.partial.lock().unwrap_or_else(PoisonError::into_inner).written += text.len();
                        }
                    }
                }
                self.say(&delta["text"]);
                if let Some(input) = filled(&delta["partial_json"]) {
                    self.wrote(input);
                    self.inputs.entry(index).or_default().push_str(input);
                    self.writing();
                }
            }
            _ => {}
        }
        if let Value::Object(usage) = take(&mut item, "/usage") {
            match self.result.get_mut("usage").and_then(Value::as_object_mut) {
                Some(known) => known.extend(usage),
                None => drop(self.result.insert("usage".into(), Value::Object(usage))),
            }
        }
    }

    /// Call this at the end of the reply.
    pub fn end(mut self) -> Result<Value, String> {
        let rest = std::mem::take(&mut self.pending);
        self.lines(&rest)?;
        if !self.completed {
            return Err("The response stream ended early. Please retry.".into());
        }
        let mut result = self.result;
        let calls: Vec<_> = self.calls.into_values().collect();
        match self.format.ok_or("The provider returned no response.")? {
            Format::Claude => {
                for (index, input) in self.inputs {
                    if let Some(block) = self.blocks.get_mut(&index) {
                        // A reply that reaches its output limit can end in the middle of a tool call.
                        match json::parse(&input) {
                            Ok(input) => block["input"] = input,
                            Err(_) => block["unreadable"] = true.into(),
                        }
                    }
                }
                result.insert("content".into(), self.blocks.into_values().collect());
            }
            Format::Gemini => {
                let parts: Vec<_> = std::iter::once(json!({ "text": self.text })).chain(self.parts).collect();
                result.insert("candidates".into(), json!([{ "finishReason": self.finish, "content": { "parts": parts } }]));
            }
            Format::OpenAi => {
                result.insert("choices".into(), json!([{ "finish_reason": self.finish, "message": { "content": self.text, "tool_calls": calls } }]));
            }
            Format::Ollama => {
                result.insert("message".into(), json!({ "content": self.text, "tool_calls": calls }));
            }
        }
        Ok(Value::Object(result))
    }
}
