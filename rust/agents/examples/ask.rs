//! Asks a real agent on this PC through the Rust code, for a check by hand. It uses that agent's plan.
//!
//!     cargo run -p agent-room-agents --example ask -- claude "Reply with exactly: OK"
//!     cargo run -p agent-room-agents --example ask -- --found

use agent_room_agents::{Agents, Event, Request, Turn, Watch};
use agent_room_core::catalog;
use agent_room_core::model::{ConnectionMode, ProviderConfig};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let agents = Agents::new();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--found"] => {
            for status in agents.detect(&catalog::default_settings()) {
                println!("{}: {}", status.provider_id, status.version.or(status.path).unwrap_or("not found".into()));
            }
        }
        [agent, words] => {
            let config = ProviderConfig { id: agent.into(), mode: ConnectionMode::Cli, ..Default::default() };
            let watch = Watch::all(|event| {
                if !matches!(event, Event::Writing | Event::Progress(_)) {
                    println!("{event:?}");
                }
            });
            let request = Request { read_only: true, system_prompt: "Answer briefly.".into(), messages: vec![Turn::user(words)], watch, ..Request::to(&config, None) };
            match agents.complete(&request) {
                Ok(reply) => println!("{} ({} in, {} out)\n{}", reply.raw_model, reply.input_tokens, reply.output_tokens, reply.text),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
        }
        _ => eprintln!("Use: ask --found, or ask <claude|chatgpt|gemini> <message>"),
    }
}
