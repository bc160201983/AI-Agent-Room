//! Keeps API spending under the budgets. Mirrors `electron/orchestrator/costTracker.ts`.

use crate::trouble::{Outcome, fail};
use agent_room_agents::Request;
use agent_room_core::catalog::{ModelRate, empty_costs, estimate_cost_usd, model_output_limit, model_rate};
use agent_room_core::context::js_len;
use agent_room_core::json::Num;
use agent_room_core::model::*;
use agent_room_core::store::Store;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Room for a long answer or a whole file. Hidden reasoning comes on top.
const VISIBLE_TOKENS: f64 = 32_000.0;
/// The smallest useful limit when little of the budget is left.
const MIN_TOKENS: f64 = 4096.0;

fn reasoning(effort: &ReasoningEffort) -> (f64, f64) {
    match effort {
        ReasoningEffort::Low => (4096.0, 2048.0),
        ReasoningEffort::Medium => (8192.0, 8192.0),
        ReasoningEffort::High => (16_384.0, 16_384.0),
        ReasoningEffort::XHigh => (32_768.0, 32_768.0),
        ReasoningEffort::Max => (49_152.0, 49_152.0),
        ReasoningEffort::Default | ReasoningEffort::Other(_) => (16_384.0, 0.0),
    }
}

/// About how many tokens a request is. Code runs at three to four characters for each, so this counts a little too many.
/// The current app counts every byte as a token, which stopped runs long before their budget was used.
fn request_tokens(request: &Request) -> f64 {
    let args = |calls: &[agent_room_agents::ToolCall]| calls.iter().map(|c| c.name.len() + serde_json::to_string(&c.arguments).map_or(0, |t| t.len())).sum::<usize>();
    // A replayed turn repeats its text and tool calls, so only its reasoning adds to the request.
    let thinking = |turn: &agent_room_agents::Turn| {
        let blocks = turn.replay.iter().flat_map(|r| &r.content);
        blocks.filter(|b| b["type"].as_str().is_some_and(|kind| kind.contains("thinking"))).map(|b| b.to_string().len()).sum::<usize>()
    };
    let messages: usize = request.messages.iter().map(|m| js_len(&m.content) + args(&m.tool_calls) + thinking(m) + 40).sum();
    let tools: usize = request.tools.iter().chain(&request.closed_tools).map(|t| t.name.len() + t.description.len() + t.parameters.to_string().len()).sum();
    ((js_len(&request.system_prompt) + messages + tools) as f64 / 3.0).ceil() + 256.0 + (request.images.len() + request.messages.iter().filter(|m| m.image.is_some()).count()) as f64 * 2048.0
}

#[derive(Default)]
struct State {
    /// What each room's current task has cost.
    tasks: HashMap<String, f64>,
    reserved: HashMap<u64, (String, f64)>,
    next: u64,
}

pub struct Costs {
    store: Arc<Store>,
    state: Arc<Mutex<State>>,
}

/// Part of the budget, held while a request runs. It is free again when dropped.
pub struct Reservation {
    pub max_output_tokens: Option<u32>,
    held: Option<(Arc<Mutex<State>>, u64)>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some((state, key)) = self.held.take() {
            state.lock().unwrap_or_else(PoisonError::into_inner).reserved.remove(&key);
        }
    }
}

pub struct Used {
    pub cost_usd: f64,
    pub summary: CostSummary,
    pub task_usd: f64,
}

pub fn round6(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

impl Costs {
    pub fn new(store: Arc<Store>) -> Self {
        Costs { store, state: Arc::default() }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts counting from nothing again. The limits stay.
    pub fn reset(&self) -> Outcome<CostSummary> {
        let mut state = self.state();
        let settings = self.store.settings();
        let empty = empty_costs(settings.session_budget_usd, settings.task_budget_usd);
        self.store.save_costs(&empty)?;
        state.tasks.clear();
        Ok(empty)
    }

    pub fn reset_task(&self, room_id: &str) {
        self.state().tasks.insert(room_id.into(), 0.0);
    }

    pub fn task_usd(&self, room_id: &str) -> f64 {
        self.state().tasks.get(room_id).copied().unwrap_or(0.0)
    }

    /// Holds enough of the budget for one request, or says that there isn't enough left.
    pub fn reserve(&self, room_id: &str, config: &ProviderConfig, request: &Request, rate: Option<ModelRate>, settings: &AppSettings) -> Outcome<Reservation> {
        if config.mode == ConnectionMode::Cli || config.id == ProviderId::Ollama {
            return Ok(Reservation { max_output_tokens: None, held: None });
        }
        let costs = self.store.costs();
        let mut state = self.state();
        let (session_cap, task_cap) = (*costs.session_budget_usd, *costs.task_budget_usd);
        let (mut session, mut task) = (*costs.total_cost_usd, state.tasks.get(room_id).copied().unwrap_or(0.0));
        if session_cap > 0.0 && session >= session_cap {
            return fail(format!("Session budget cap (${session_cap:.2}) reached. Increase cap or reset costs in the Costs tab."));
        }
        if task_cap > 0.0 && task >= task_cap {
            return fail(format!("Task budget cap (${task_cap:.2}) reached for this room turn."));
        }
        for (room, amount) in state.reserved.values() {
            session += amount;
            if room == room_id {
                task += amount;
            }
        }
        let input = request_tokens(request);
        let price = |output: f64| estimate_cost_usd(&config.id, &config.model, &config.mode, input, output, rate);
        let left = (if session_cap > 0.0 { session_cap - session } else { f64::INFINITY }).min(if task_cap > 0.0 { task_cap - task } else { f64::INFINITY });
        // Agents can reply at the same time, so one long reply can't reserve the whole budget.
        let paid = settings.providers.values().filter(|p| p.enabled && p.mode == ConnectionMode::Api && p.id != ProviderId::Ollama).count();
        let per_token = (price(1_000_000.0) - price(0.0)) / 1_000_000.0;
        let affordable = if per_token > 0.0 { ((left / paid.max(2) as f64 - price(0.0)) / per_token).floor() } else { f64::INFINITY };
        let (usual, least) = reasoning(&config.reasoning_effort);
        let minimum = MIN_TOKENS + if matches!(config.id, ProviderId::Claude | ProviderId::Gemini) { least } else { 0.0 };
        let most = affordable.min(VISIBLE_TOKENS + usual).max(minimum).min(f64::from(model_output_limit(&config.id, &config.model)));
        let amount = price(most);
        if (session_cap > 0.0 && session + amount > session_cap) || (task_cap > 0.0 && task + amount > task_cap) {
            return fail("Estimated request exceeds the remaining budget cap. Check the Costs tab.");
        }
        state.next += 1;
        let key = state.next;
        state.reserved.insert(key, (room_id.into(), amount));
        Ok(Reservation { max_output_tokens: Some(most as u32), held: Some((self.state.clone(), key)) })
    }

    /// Writes down what a reply used. `charged` is what the provider says it cost.
    pub fn record(&self, room_id: &str, config: &ProviderConfig, model: &str, input: u64, output: u64, charged: Option<f64>, rate: Option<ModelRate>) -> Outcome<Used> {
        // Providers can answer with a more specific name that has no listed price.
        let priced = if model_rate(&config.id, model).1 { model } else { &config.model };
        let (input, output) = (input as f64, output as f64);
        let cost_usd = charged.unwrap_or_else(|| estimate_cost_usd(&config.id, priced, &config.mode, input, output, rate));
        // One at a time, so that two agents answering together don't lose each other's figures.
        let mut state = self.state();
        let mut summary = self.store.costs();
        let entry = summary.by_provider.entry(config.id.clone()).or_default();
        entry.input_tokens += Num(input);
        entry.output_tokens += Num(output);
        entry.cost_usd = round6(*entry.cost_usd + cost_usd).into();
        entry.requests += Num(1.0);
        summary.total_cost_usd = round6(*summary.total_cost_usd + cost_usd).into();
        self.store.save_costs(&summary)?;
        let task = state.tasks.entry(room_id.into()).or_default();
        *task = round6(*task + cost_usd);
        Ok(Used { cost_usd, summary, task_usd: *task })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_agents::Turn;
    use agent_room_core::rooms::Access;

    fn setup(session: f64, task: f64) -> (tempfile::TempDir, Costs, AppSettings, ProviderConfig) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path(), Access::ReadWrite));
        let mut settings = store.settings();
        (settings.session_budget_usd, settings.task_budget_usd) = (session.into(), task.into());
        store.save_settings(&settings).unwrap();
        let config = ProviderConfig { mode: ConnectionMode::Api, model: "claude-opus-5-5".into(), ..settings.providers[&ProviderId::Claude].clone() };
        (dir, Costs::new(store), settings, config)
    }

    #[test]
    fn holds_part_of_the_budget_while_a_request_runs() {
        let (_dir, costs, settings, config) = setup(10.0, 2.0);
        let request = Request { system_prompt: "x".repeat(3000), messages: vec![Turn::user("Hi")], ..Default::default() };
        let first = costs.reserve("a", &config, &request, None, &settings).unwrap();
        // About a dollar is the room for one of two agents, and 48,384 tokens are the most it needs.
        assert_eq!(first.max_output_tokens, Some(48_384));
        let second = costs.reserve("a", &config, &request, None, &settings).unwrap();
        assert!(second.max_output_tokens < first.max_output_tokens);
        drop((first, second));
        assert_eq!(costs.reserve("a", &config, &request, None, &settings).unwrap().max_output_tokens, Some(48_384));

        let cli = ProviderConfig { mode: ConnectionMode::Cli, ..config.clone() };
        assert_eq!(costs.reserve("a", &cli, &request, None, &settings).unwrap().max_output_tokens, None);
        let used = costs.record("a", &config, "claude-opus-5-5-20260901", 100_000, 80_000, None, None).unwrap();
        assert_eq!((used.cost_usd, used.task_usd, *used.summary.total_cost_usd), (2.0, 2.0, 2.0));
        assert!(costs.reserve("a", &config, &request, None, &settings).err().unwrap().to_string().starts_with("Task budget cap ($2.00)"));
        assert!(costs.reserve("b", &config, &request, None, &settings).is_ok());
        costs.reset_task("a");
        assert!(costs.reserve("a", &config, &request, None, &settings).is_ok());
        costs.record("b", &config, "x", 0, 0, Some(9.0), None).unwrap();
        assert!(costs.reserve("a", &config, &request, None, &settings).err().unwrap().to_string().starts_with("Session budget cap"));
    }

    #[test]
    fn refuses_what_the_rest_of_the_budget_cannot_pay() {
        let (_dir, costs, settings, config) = setup(0.0, 0.05);
        let long = Request { messages: vec![Turn::user("x".repeat(100_000))], ..Default::default() };
        assert!(costs.reserve("a", &config, &long, None, &settings).err().unwrap().to_string().starts_with("Estimated request exceeds"));
        let (_dir, costs, settings, config) = setup(0.0, 0.0);
        assert!(costs.reserve("a", &config, &long, None, &settings).unwrap().max_output_tokens.is_some());
    }
}
