//! The agents as the engine sees them, so that tests can put something else in their place.

use agent_room_agents::accounts::{self, Account, ModelList};
use agent_room_agents::gate::Gate;
use agent_room_agents::sessions::{self, Source};
use agent_room_agents::updates::{Told, Updater};
use agent_room_agents::{AgentError, Agents, Cancel, CliStatus, Reply, Request, TestResult};
use agent_room_core::catalog::ModelRate;
use agent_room_core::model::{AppSettings, ConnectionMode, ProviderConfig};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub type TellUpdates = Box<dyn Fn(Told) + Send + Sync>;

pub trait Brain: Send + Sync {
    fn complete(&self, request: &Request) -> Result<Reply, AgentError>;

    /// The current price of a model, when the provider publishes one.
    fn price(&self, _config: &ProviderConfig) -> Option<ModelRate> {
        None
    }

    fn available(&self, _config: &ProviderConfig, _has_key: bool, _settings: &AppSettings) -> bool {
        true
    }

    /// Looks for the agents' command-line programs.
    fn detect(&self, _settings: &AppSettings) -> Vec<CliStatus> {
        vec![]
    }

    /// The models a connection offers. Empty when they can't be read.
    fn models(&self, _config: &ProviderConfig, _key: Option<&str>) -> Vec<String> {
        vec![]
    }

    /// Sends one short message, which uses a little of a plan or credit.
    fn test(&self, _config: &ProviderConfig, _key: Option<String>) -> TestResult {
        TestResult::default()
    }

    /// Who is signed in, and how much of its limits is used.
    fn account(&self, _config: &ProviderConfig, _with_usage: bool) -> Account {
        Account::default()
    }

    /// The models as the agent itself lists them.
    fn own_models(&self, config: &ProviderConfig, key: Option<&str>) -> ModelList {
        accounts::models(config, key.is_some(), || self.models(config, key))
    }

    /// Looks after the versions of the command-line programs.
    fn updater(&self, _tell: TellUpdates) -> Option<Arc<Updater>> {
        None
    }

    /// Where a program keeps its past conversations.
    fn sessions(&self, source: Source) -> PathBuf {
        sessions::root(source)
    }
}

/// The real ones.
#[derive(Default)]
pub struct Connected {
    pub agents: Agents,
    looked: OnceLock<()>,
}

impl Brain for Connected {
    fn complete(&self, request: &Request) -> Result<Reply, AgentError> {
        self.agents.complete(request)
    }

    fn price(&self, config: &ProviderConfig) -> Option<ModelRate> {
        self.agents.price(config)
    }

    fn available(&self, config: &ProviderConfig, has_key: bool, settings: &AppSettings) -> bool {
        // Command-line agents count once they were found, so the first question looks for them.
        if config.mode == ConnectionMode::Cli {
            self.looked.get_or_init(|| drop(self.agents.detect(settings)));
        }
        self.agents.available(config, has_key)
    }

    fn detect(&self, settings: &AppSettings) -> Vec<CliStatus> {
        let found = self.agents.detect(settings);
        let _ = self.looked.set(());
        found
    }

    fn models(&self, config: &ProviderConfig, key: Option<&str>) -> Vec<String> {
        self.agents.models(config, key)
    }

    fn test(&self, config: &ProviderConfig, key: Option<String>) -> TestResult {
        self.agents.test(config, key, &Cancel::new())
    }

    fn account(&self, config: &ProviderConfig, with_usage: bool) -> Account {
        accounts::account(config, with_usage)
    }

    fn updater(&self, tell: TellUpdates) -> Option<Arc<Updater>> {
        let gate: Gate = self.agents.gate.clone();
        Some(Updater::new(gate, tell))
    }
}
