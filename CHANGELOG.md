# Changelog

Each section below is also the notes for that version's GitHub release.

## 1.0.0 — 2026-12-23

The first release of AI Agent Room, a desktop app where Claude, ChatGPT, Gemini, Ollama and OpenRouter plan, write and review code together.

### Highlights

- **Rooms** with three ways to work: **Lead** (one agent leads and asks teammates for help), **Council** (agents answer side by side and a judge compares them) and **Pipeline** (planner, builder and reviewer in turn).
- **Workstreams**: an orchestrator breaks a goal into tasks and checks each result. Up to four agents work at once, each in its own Git worktree. Work goes in only after your check passes, on your current branch, a new local branch or a new GitHub branch. A stopped task picks up where it left off, even after a restart.
- **Connect agents your way**: an API key, or the CLI you already use (Claude Code, Codex, Gemini CLI or Antigravity), plus local models through Ollama and any model on OpenRouter.
- **You stay in control**: change cards with diffs, apply and revert, command approval with autonomy levels, read-only rooms and spending caps.
- **See the work**: live Activity and Plan cards, a sidebar that shows what each agent is doing, and **Send now** to tell a working agent something without stopping it.
- **Agent management**: sign-in, plan limits, models and health for each CLI, update alerts, and importing Claude Code or Codex sessions.
- **App updates**: the app tells you when a new version is out. On Windows and Linux it downloads the update when you choose **Update** and installs it when you choose **Restart to update**. On macOS, **Update** opens the download page. **Settings → General** shows your version.

### Downloads

| System | File |
| --- | --- |
| macOS, Apple silicon | `AI-Agent-Room-1.0.0-mac-arm64.dmg` |
| macOS, Intel | `AI-Agent-Room-1.0.0-mac-x64.dmg` |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-1.0.0-windows-x64-setup.exe` |
| Linux, 64-bit | `AI-Agent-Room-1.0.0-linux-x86_64.AppImage` |
| Debian and Ubuntu, 64-bit | `AI-Agent-Room-1.0.0-linux-amd64.deb` |

The installers are not yet signed with an Apple or Microsoft developer certificate, so macOS and Windows warn you the first time you open the app. See [Opening the app the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. Checksums are in `SHA256SUMS.txt`.
