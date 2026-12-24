# Changelog

Each section below is also the notes for that version's GitHub release.

## Unreleased

### New

- **The phone app follows all your PCs**: pair it with each PC, and one screen shows them all, with the commands waiting for your OK first, then the work running on any PC, then each PC's rooms. A PC that is off doesn't affect the others. The phone keeps the PC it is already paired with, and the PCs need no update.
- **New design for the phone app**: replies are formatted, with headings, lists, tables and code you can copy. A workstream has **Chat** and **Tasks**, and one bar at the bottom holds the live work, commands waiting for your OK and your message.

### Fixes

- The phone app notices a connection that went dead without closing, and loads the open room again when it is back. Commands and finished work from the time it was offline now give an alert.

## 1.0.1 — 2026-12-24

### New

- **Graphite look**: a calmer dark design for the desktop app. Two greys carry the layout, and colour only marks what is live, what needs you and what went wrong. Settings has a list on the left and one row per setting. Your rooms, workstreams and settings stay as they were.
- **Your phone**: the Android app in `mobile/` follows and steers the app on your PC through Tailscale. See rooms, plans and what every agent is doing, send messages, approve commands, and **Stop** or **Continue**. Turn it on in **Settings → General → Phone and other PCs**. The phone app is built from the `mobile/` folder and is not one of the downloads below.
- **Your other PCs**: pair the app on your other PCs and see their rooms in the sidebar, with what each agent is doing. Send messages, approve commands, and stop or continue work there.
- **Live status line**: under the latest message, with what each agent is doing and for how long. The current plan sits above it while agents work.
- **Side chat talks to the orchestrator**: in a workstream, the side chat answers questions and passes your instructions to the orchestrator, which acts on them at its next step without stopping the work.

### Fixes

- Agents that keep asking for files they already read are pointed back to them. If they keep going, they are stopped with a report, and the orchestrator can give the task to another agent. Tasks take fewer steps.
- ChatGPT's file requests are no longer lost when it writes more than one message in a step, which made it report that the workspace was offline. When ChatGPT uses its own connectors, the room shows it.
- Opening the app a second time brings the open window to the front instead of starting a second copy that saved over the first one's rooms.

### Downloads

| System | File |
| --- | --- |
| macOS, Apple silicon | `AI-Agent-Room-1.0.1-mac-arm64.dmg` |
| macOS, Intel | `AI-Agent-Room-1.0.1-mac-x64.dmg` |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-1.0.1-windows-x64-setup.exe` |
| Linux, 64-bit | `AI-Agent-Room-1.0.1-linux-x86_64.AppImage` |
| Debian and Ubuntu, 64-bit | `AI-Agent-Room-1.0.1-linux-amd64.deb` |

If you have 1.0.0, the app offers this update. The installers are not yet signed with an Apple or Microsoft developer certificate, so macOS and Windows warn you the first time you open the app. See [Opening the app the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. Checksums are in `SHA256SUMS.txt`.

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
