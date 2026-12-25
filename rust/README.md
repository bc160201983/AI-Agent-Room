# The desktop app

AI Agent Room as a native program, written in Rust. It draws its own window: there is no web page and no browser engine in it. It uses the
same rooms, workstreams and settings as the older Electron app, in the same folder, but the two can't have it open at the same time.
The first time it opens that folder, it keeps a copy of what was there in `before-rust`.

| Folder | What is in it |
| --- | --- |
| `core` | Rooms, settings and saved keys, and the rules for memory, plans and tasks |
| `agents` | Claude, ChatGPT, Gemini, Ollama and OpenRouter, and the connections to phones and other PCs |
| `engine` | Runs, workstreams, reviews, commands, project files, and what phones and other PCs may do |
| `desktop` | The window |
| `parity` | Makes the examples that check that `core` and `engine` do the same as the Electron app |
| `package` | The installers |

```powershell
cargo test --workspace
cargo run -p agent-room-desktop -- --data C:\some\folder
```

`--data` opens another folder than your own rooms. Without it, the app opens your own.

On Windows, closing the window leaves the app running with an icon near the clock: agents go on, and phones and other PCs stay
connected. Click the icon, or start the app again, to bring the window back. Right-click it to quit. **Settings → General →
Background** turns this off. On macOS and Linux the app still ends with its window. A build can't replace the program while it
runs, so quit it first.

## Tokens, costs and compaction

The app writes down every request that it sends to an agent, in `usage\<year>-<month>.jsonl` in its data folder: the tokens,
the cost, what the request was for, and the provider's own report. No messages are in it. Work from before this version isn't
in the figures. **Costs**, in the panel on the right, shows them for this room or all rooms.

- **Reported, estimated or unknown.** An estimate says "about". What a provider doesn't tell says "Not reported" and never
  counts as zero. Tokens from a cache are part of the input, and reasoning is part of the output, so neither counts twice.
- **Two amounts that are never added up.** **Paid APIs** is what you were charged, or the list price where the provider
  doesn't say. **Plan work at API prices** is what the work of Claude Code, Codex and Gemini would have cost through an API.
- **By** agent, model, task, room, workstream, session or single request. Click a request to compare the app's figures with
  what the provider reported. Where that report has a total, the app checks its own figures against it.
- **Extra work** shows orchestration, planning, reviews, summaries, retries, and requests that failed or were cut off.
- **Limits for agents on a plan** sets a number of new tokens in 5 hours, 24 hours or 7 days. The app warns you before a
  limit, and can stop sending to that agent when it is reached. Another agent then takes over if one is available. Where an
  agent reports how full its plan is, the app warns about that too.
- **Caches.** Agents work in steps, and each step sends the conversation again. The app keeps its start the same, so that a
  cache can serve it, but each agent decides what it keeps. The panel shows how much was sent again and how much of that is
  known to come from a cache. See also [Going on where an agent was](#going-on-where-an-agent-was).
- **Compaction** lists each time a conversation was made shorter: tokens before and after, the cost of the summary, how long
  it took and what was kept. The app adds your requests, pinned rules, failed attempts and open steps from its own records,
  so they don't depend on the summary. Click **Context compacted** in the conversation to read it.

## Going on where an agent was

Claude Code, Codex and Antigravity keep a copy of each conversation on this PC. The app goes on in that one, so an agent hears
only what is new: with each step, your next message, after **Stop**, a pause or an error, and after the app was closed. An agent
that was stopped keeps what it read until then, and is told how its last steps ended and which files changed since. In a
workstream, the orchestrator and each task have a conversation of their own.

An agent starts over with the room's own text when:

- you choose **Compact history**, or a message that it knows is gone from the room;
- the room has another project folder;
- its last work is more than 7 days old, or its program no longer has the conversation;
- its conversation got too long. After an hour that limit is lower, because providers no longer have it in their cache then;
- it is Claude Code from before `--session-id`.

`conversations.json` in the data folder has the links to these conversations, with the first words of each part of the
instructions and no messages. The conversations themselves are in the programs' own folders, also after you delete a room.
Claude Code removes them after 30 days unless you change that. They aren't in the list of past sessions to import. Models that
you use through an API or Ollama have no such copy, so they get the conversation each time.

## Installers

The workflow **Rust app** (`.github/workflows/rust-app.yml`) builds and starts them on Windows, macOS and Linux. Start it by
hand on GitHub. With a tag, it also adds them to that release, or makes a draft release.

| System | Files | Updates |
| --- | --- | --- |
| Windows | `…-windows-x64-setup.exe`, and the program by itself | Installs them itself when you choose Update |
| macOS | `…-macos-arm64.dmg`, `…-macos-x64.dmg` | Opens the release page |
| Linux | `…-linux-x64.deb`, and the program by itself | The program by itself installs them; the `.deb` opens the release page |
