//! One place to reach every agent. Mirrors `electron/providers/providerRegistry.ts`.

use crate::api::Api;
use crate::cancel::Cancel;
use crate::cli::{self, Times};
use crate::find::{agent_program, is_agy};
use crate::gate::Gate;
use crate::types::*;
use agent_room_core::catalog::{self, ModelRate, PROVIDERS};
use agent_room_core::model::*;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Whether an agent's command-line program is installed.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliStatus {
    pub provider_id: ProviderId,
    pub supported: bool,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub install_hint: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestResult {
    pub ok: bool,
    pub took: Duration,
    pub message: String,
    pub model: Option<String>,
}

#[derive(Default)]
pub struct Agents {
    api: Api,
    times: Times,
    /// Lets updates of the command-line programs wait for runs, and the other way round.
    pub gate: Gate,
    found: Mutex<HashMap<ProviderId, CliStatus>>,
}

impl Agents {
    pub fn new() -> Self {
        Self::default()
    }

    /// For tests: API requests go to a server on this PC, and other time limits apply.
    #[doc(hidden)]
    pub fn standing_in(server: Option<String>, times: Times) -> Self {
        Agents { api: server.map(Api::standing_in).unwrap_or_default(), times, ..Default::default() }
    }

    /// Asks an agent and waits for its reply.
    pub fn complete(&self, request: &Request) -> Result<Reply, AgentError> {
        if request.cancel.is_set() {
            return Err(AgentError::stopped());
        }
        if request.mode != ConnectionMode::Cli {
            return self.api.complete(request);
        }
        let _run = self.gate.enter(&request.provider, &request.cancel, || {
            request.watch.tell(Event::Progress(format!("Waiting for the {} CLI update to finish…", catalog::short_label(&request.provider))));
        })?;
        cli::run(request, &self.times)
    }

    /// Whether an agent can be asked. Command-line agents count once `detect` has found them.
    pub fn available(&self, config: &ProviderConfig, has_key: bool) -> bool {
        if config.mode == ConnectionMode::Cli {
            return self.found.lock().unwrap_or_else(PoisonError::into_inner).get(&config.id).is_some_and(|status| status.available);
        }
        config.id == ProviderId::Ollama || has_key
    }

    /// Looks for the agents' command-line programs and asks each for its version.
    pub fn detect(&self, settings: &AppSettings) -> Vec<CliStatus> {
        let path = |id: &ProviderId| settings.providers.get(id).and_then(|config| config.cli_path.clone());
        let all: Vec<CliStatus> = std::thread::scope(|scope| {
            let checks: Vec<_> = PROVIDERS.iter().map(|id| scope.spawn(move || check(id, path(id).as_deref()))).collect();
            checks.into_iter().map(|check| check.join().unwrap_or_default()).collect()
        });
        *self.found.lock().unwrap_or_else(PoisonError::into_inner) = all.iter().map(|status| (status.provider_id.clone(), status.clone())).collect();
        all
    }

    /// The models an agent offers. Empty when they can't be read.
    pub fn models(&self, config: &ProviderConfig, key: Option<&str>) -> Vec<String> {
        if config.id == ProviderId::Gemini && config.mode == ConnectionMode::Cli {
            return agy_models(config.cli_path.as_deref());
        }
        self.api.models(&config.id, key, config.base_url.as_deref())
    }

    /// The current price of a model, when the provider publishes one.
    pub fn price(&self, config: &ProviderConfig) -> Option<ModelRate> {
        let published = config.id == ProviderId::OpenRouter && config.mode == ConnectionMode::Api;
        published.then(|| self.api.openrouter_rate(&config.model, config.base_url.as_deref())).flatten()
    }

    /// Sends an agent one short message. This uses a little of its plan or credit.
    pub fn test(&self, config: &ProviderConfig, key: Option<String>, cancel: &Cancel) -> TestResult {
        let started = Instant::now();
        let result = |ok, message: String, model| TestResult { ok, took: started.elapsed(), message, model };
        if config.mode == ConnectionMode::Cli {
            let status = check(&config.id, config.cli_path.as_deref());
            if !status.available {
                return result(false, format!("CLI not found. Install with: {}", status.install_hint), None);
            }
        }
        let request = Request {
            read_only: true,
            system_prompt: "You are performing a quick connectivity check.".into(),
            messages: vec![Turn::user("Reply with exactly: OK")],
            cancel: cancel.clone(),
            time_limit: Some(Duration::from_secs(45)),
            ..Request::to(config, key)
        };
        match self.complete(&request) {
            Ok(reply) if reply.text.trim().is_empty() => result(false, "The provider returned an empty response.".into(), None),
            Ok(reply) => {
                let said: String = reply.text.chars().take(60).collect();
                result(true, format!("Connected ({}) — \"{said}\"", reply.raw_model), Some(reply.raw_model))
            }
            Err(error) => result(false, error.message, None),
        }
    }
}

fn check(id: &ProviderId, custom: Option<&str>) -> CliStatus {
    let Some(meta) = catalog::meta(id) else { return CliStatus { provider_id: id.clone(), ..Default::default() } };
    let mut status = CliStatus { provider_id: id.clone(), supported: meta.supports_cli(), install_hint: meta.cli_install_hint.into(), ..Default::default() };
    let Some(program) = agent_program(id, custom).filter(|_| meta.supports_cli()) else { return status };
    let answer = cli::short_answer(&program, &["--version"], Duration::from_secs(5));
    let line = answer.and_then(|(output, errors)| [output, errors].iter().find_map(|text| text.trim().lines().next().map(|line| line.trim_end().to_owned())));
    status.version = line.map(|line| if is_agy(&program) { format!("agy {line}") } else { line });
    status.available = status.version.is_some();
    status.path = Some(program.display().to_string());
    status
}

fn agy_models(custom: Option<&str>) -> Vec<String> {
    let Some(program) = agent_program(&ProviderId::Gemini, custom).filter(|p| is_agy(p)) else { return vec![] };
    let Some((output, _)) = cli::short_answer(&program, &["models"], Duration::from_secs(10)) else { return vec![] };
    let name = |line: &str| line.split('\t').next().and_then(|l| l.split("  ").next()).unwrap_or("").trim().to_owned();
    output.lines().map(name).filter(|id| !id.is_empty() && !id.starts_with("Fetching") && !id.contains(' ')).collect()
}
