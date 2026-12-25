<div align="center">

<img src="build/icon.png" alt="" width="112" height="112">

# AI Agent Room

**A desktop app where Claude, ChatGPT, Gemini, Ollama and OpenRouter plan, write and review code together.**

[![Latest release](https://img.shields.io/github/v/release/bc160201983/AI-Agent-Room?label=release&color=56ceb1)](https://github.com/bc160201983/AI-Agent-Room/releases/latest)
[![Desktop checks](https://github.com/bc160201983/AI-Agent-Room/actions/workflows/checks.yml/badge.svg)](https://github.com/bc160201983/AI-Agent-Room/actions/workflows/checks.yml)
![macOS · Windows · Linux](https://img.shields.io/badge/platforms-macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-328872)

[Download](#download) · [Features](#features) · [Getting started](#getting-started) · [User guide](docs/GUIDE.md) · [Build from source](#build-from-source)

<img src="docs/screenshots/council.png" alt="Three agents answer the same question side by side in a Council, with their file reads, searches and a proposed edit listed below." width="900">

</div>

## Why AI Agent Room

Coding agents are strongest when they check each other's work. AI Agent Room puts the agents you already use in one window and lets them work as a team on your project. You stay in charge of every edit and every command.

- **Use what you have.** Connect each agent with an API key, or through the CLI you already use and are signed in to: Claude Code, Codex, Gemini CLI or Antigravity.
- **Let them work together.** One agent leads and asks the others for help. Or several agents answer side by side and a judge compares the answers. Or a planner, a builder and a reviewer work in turn.
- **Hand over bigger jobs.** A workstream breaks a goal into tasks. Up to four agents work at once, each on its own Git branch, and the work goes in only if your checks pass.
- **Keep control.** Every change shows as a diff you can apply or revert. Commands wait for your approval unless you choose otherwise, and rooms can be locked to read only.

## Download

Get the installer for your system from the **[latest release](https://github.com/bc160201983/AI-Agent-Room/releases/latest)**.

| System | File |
| --- | --- |
| macOS, Apple silicon (M1 or later) | `AI-Agent-Room-<version>-mac-arm64.dmg` |
| macOS, Intel | `AI-Agent-Room-<version>-mac-x64.dmg` |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-<version>-windows-x64-setup.exe` |
| Linux, 64-bit (any distribution) | `AI-Agent-Room-<version>-linux-x86_64.AppImage` |
| Debian and Ubuntu, 64-bit | `AI-Agent-Room-<version>-linux-amd64.deb` |

Each release also lists SHA-256 checksums in `SHA256SUMS.txt`.

<details>
<summary><b>Opening the app the first time</b></summary>

The installers are not yet signed with an Apple or Microsoft developer certificate, so your system warns you the first time.

- **macOS**: open the `.dmg` and drag **AI Agent Room** to **Applications**. If macOS says it can't check the app for malware, or that the app is damaged, open **System Settings → Privacy & Security** and choose **Open Anyway**. You can also run this command once in Terminal:

  ```sh
  xattr -dr com.apple.quarantine "/Applications/AI Agent Room.app"
  ```

- **Windows**: if SmartScreen shows **Windows protected your PC**, choose **More info → Run anyway**. The installer lets you choose the folder and installs for your account only.
- **Linux AppImage**: make the file executable with `chmod +x AI-Agent-Room-*.AppImage`, then run it. AppImages need FUSE 2 (`libfuse2`, or `libfuse2t64` on Ubuntu 24.04). If the AppImage doesn't start on Ubuntu 24.04 or later, use the `.deb`.
- **Debian and Ubuntu**: install with `sudo apt install ./AI-Agent-Room-*-linux-amd64.deb`.

Removing the app keeps your rooms and settings.

</details>

<details>
<summary><b>Updating</b></summary>

The app checks [Releases](https://github.com/bc160201983/AI-Agent-Room/releases) for a new version shortly after it starts and every 6 hours. When one is out, a notice appears under the bell. Nothing changes until you choose to update, so you can save your work first.

- **Windows, Linux AppImage and .deb**: open **Settings → General** and choose **Update**. The new version downloads in the background. Then choose **Restart to update**. The `.deb` asks for your password to install it.
- **macOS**: **Update** opens the download page. The app isn't signed with an Apple Developer ID yet, and macOS only lets a signed app replace itself.

Turn off the automatic check with **Check every 6 hours** in the same place.

</details>

## Features

### Rooms: one conversation, one or more agents

Each room is a conversation about a project. Choose how the agents work for each message:

| Mode | How it works |
| --- | --- |
| **Lead** | One agent does the work. It can ask teammates for help or hand the work to one of them. |
| **Council** | The agents answer side by side. A judge compares their answers with your request. |
| **Pipeline** | A planner, a builder and a reviewer work in turn. The review includes the proposed diffs and test results. |

You can keep typing while agents work. Your messages wait their turn, or choose **Send now** to tell a working agent something without stopping it.

### Workstreams: an orchestrator and a team

<img src="docs/screenshots/workstream-team.png" alt="A workstream where the orchestrator planned two tasks and gave one to Claude and one to ChatGPT, which work at the same time." width="900">

Describe a goal, and the orchestrator plans tasks, gives each one to an agent and checks the result. You choose:

- **The team**: which connected agents can take tasks, and how many work at once (up to 4). Each works in its own Git worktree.
- **A check before work goes in**: a command such as `npm test`. Work that fails stays out, and its task goes back on the list with the reason.
- **Where the work goes**: your current branch, a new local branch, or a new branch pushed to GitHub.
- **Autonomy**: from asking before every command to full access.

**Stop** and **Continue** pick up a task where it stopped, even after the app restarts. A room can be turned into a workstream when a conversation grows into a project.

<img src="docs/screenshots/workstream-board.png" alt="The workstream task board, with columns for To do, In progress, Blocked and Done, and a blocked task explaining why it stopped." width="900">

### See what every agent is doing

- **Activity** lists every file an agent searched or read, every edit it proposed and every command it ran.
- **Plan** shows the to-do list Claude Code or Codex keeps for itself, updated live.
- The sidebar shows what each working agent is doing, even in rooms you aren't looking at.
- Inspector tabs cover changes, the terminal, memory and estimated API costs, with spending caps.

<img src="docs/screenshots/plan.png" alt="Claude's live plan with three steps: read the cart code, sum the item prices, check an empty cart." width="900">

### Built for real projects

- **Project-wide access.** Open a folder and agents can search and read the whole project. Project search skips generated folders and credential files such as `.env`.
- **Reviewable changes.** Agents edit, create, rename and delete files through change cards with diffs. Apply them one at a time or all together, and revert them later.
- **Approved commands.** A command an agent wants to run shows with the folder it runs in. Run it, decline it, or allow commands for that room.
- **Attachments.** Add files, PDFs, Word documents and screenshots to a message.
- **History you can trust.** Checkpoints, archive and restore, forks, and automatic backups that recover a damaged room.
- **Agent management.** See each CLI's sign-in, plan limits, models and health. Get told about CLI updates, and import Claude Code or Codex sessions into a room.
- **Updates you control.** The app tells you when a new version is out, downloads it when you choose to, and installs it when you restart.

### Your projects on GitHub

Add a project from GitHub to the native Rust app and look after it there or from your phone: answer, label and close issues, merge pull requests and publish releases with files. An agent can sort the open issues and draft replies and release notes, and you decide what is posted. Give an issue to agents, and they work on it on a branch of its own. Make the pull request in the room, and merging it closes the issue. It uses GitHub's own program, `gh`, and nothing is public until you choose it. See [GitHub](docs/GUIDE.md#github) in the guide.

### Your phone

The Android app in `mobile/` follows and steers the app on all your PCs from anywhere, through [Tailscale](https://tailscale.com/). One screen shows every PC, the commands waiting for your OK and what each agent is doing. Start a workstream or a room on any of them. Open a room to read the conversation, ask the orchestrator on the side, follow the tasks on a board, see what each agent did, send messages (or **Send now** while agents work), approve or decline commands, and **Stop** or **Continue**. It can alert you when a command needs approval or work finishes. Turn it on in **Settings → General → Phone and other PCs** on each PC. See [Phone](docs/GUIDE.md#phone) in the guide.

### Your other PCs

Run AI Agent Room on more than one PC and see them all from any of them. Each PC's rooms show in the sidebar under its name, with what every agent there is doing, and open with the conversation, plan, live line and approvals. Send messages, approve commands, and **Stop** or **Continue**, while the work runs on that PC. Pair them in **Settings → General → Other PCs**, through Tailscale. Each PC keeps its own rooms. See [Other PCs](docs/GUIDE.md#other-pcs) in the guide.

<img src="docs/screenshots/manage-agents.png" alt="Settings, Manage agents, Health tab for Codex: signed in, version found, an update available, limits under 80 percent, models listed." width="900">

## Getting started

1. **Install** the app from the [latest release](https://github.com/bc160201983/AI-Agent-Room/releases/latest), or [build it from source](#build-from-source).
2. **Connect your agents** in **Settings**. Each agent connects in one of these ways:

   | Agent | With an API key | With a local CLI |
   | --- | --- | --- |
   | Claude | Anthropic API | [Claude Code](https://code.claude.com/docs) (`claude`) |
   | ChatGPT | OpenAI API | [Codex CLI](https://developers.openai.com/codex/) (`codex`) |
   | Gemini | Gemini API | [Gemini CLI](https://geminicli.com/) (`gemini`) or [Antigravity](https://antigravity.google/) (`agy`) |
   | Ollama | Your local Ollama server | |
   | OpenRouter | OpenRouter API | |

   A CLI uses its own sign-in and plan. The app never signs in for you and never opens a CLI's credential files. Choose **Test** to check a connection.
3. **Open a project folder**, choose a mode and send your first message. Or choose **+** beside **Workstreams** to hand over a bigger goal.

The [user guide](docs/GUIDE.md) explains every feature in detail.

## Privacy and safety

- The app runs on your computer and has no account or server of its own. Your requests go only to the providers you connect.
- API keys are stored encrypted with your system's secure storage when it is available.
- Your messages, attachments, the files agents read and relevant command output go to the providers taking part in the task. **Activity** shows which files each agent read.
- Phone and PC access is off until you turn it on. It then listens only on the PC's Tailscale address, port 47821, and lets in only phones and PCs paired with a code shown on the PC. The PC keeps only a hash of each device's key, and Tailscale encrypts the connection. A PC that shows another PC's rooms keeps that PC's key encrypted with the system's secure storage.
- GitHub is reached only through its own program, `gh`, for the projects you add. The app never reads or stores its token. Agents that sort issues or draft replies have no tools, because issues are written by strangers.
- Commands run with your user account. Autonomy settings judge a command by its text, so they are a safety net, not a sandbox. Use version control, and keep full access for projects you can restore.

## Build from source

You need [Node.js](https://nodejs.org/) 22.12, 24 or 26 (or newer) and Git.

```sh
git clone https://github.com/bc160201983/AI-Agent-Room.git
cd AI-Agent-Room
npm ci
npm start        # build and open the app
npm run dev      # development, with hot reload for the interface
```

To make an installer for your own system, build first, then package with [electron-builder](https://www.electron.build/). Installers are written to `release/`.

```sh
npm run build
npx electron-builder@26.18.1 --mac      # or --win, or --linux
```

### Tests

```sh
npm run check    # TypeScript, unit tests, production build and desktop checks
npm test         # unit tests only
```

The desktop checks drive the real app with simulated providers and a temporary profile, so they need no accounts. See [Verification](docs/GUIDE.md#verification) in the guide for running parts on their own.

### Project layout

| Folder | What's in it |
| --- | --- |
| `electron/` | The main process: providers and CLIs, the orchestrator, workspace files, terminal and storage |
| `src/` | The interface, built with React, Vite and Tailwind CSS |
| `shared/` | Types and logic used by both |
| `tests/` | Unit tests (Vitest) and desktop checks (Electron) |
| `mobile/` | The Android phone app, built with Flutter |

## Releases

Pushing a version tag such as `v1.0.0` runs the [release workflow](.github/workflows/release.yml). It builds the installers on macOS, Windows and Linux, starts each packaged app once to check it opens, and publishes them to [Releases](https://github.com/bc160201983/AI-Agent-Room/releases) with the notes from [CHANGELOG.md](CHANGELOG.md).

## License

No license has been chosen yet. Until one is added, the code can be read, but all rights are reserved.
