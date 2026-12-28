<div align="center">

<img src="build/icon.png" alt="" width="112" height="112">

# AI Agent Room

**Claude, ChatGPT, Gemini, Ollama and OpenRouter plan, write and review code together. On your PC, and in your pocket.**

[![Latest release](https://img.shields.io/github/v/release/bc160201983/AI-Agent-Room?label=release&color=56ceb1)](https://github.com/bc160201983/AI-Agent-Room/releases/latest)
[![Desktop checks](https://github.com/bc160201983/AI-Agent-Room/actions/workflows/checks.yml/badge.svg)](https://github.com/bc160201983/AI-Agent-Room/actions/workflows/checks.yml)
![Windows, macOS, Linux and Android](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android-328872)

[Download](#download) | [Features](#features) | [Phone app](#your-phone) | [Getting started](#getting-started) | [User guide](docs/GUIDE.md) | [Build from source](#build-from-source)

<picture>
<source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-council-dark.png">
<img src="docs/screenshots/app-council.png" alt="Claude, ChatGPT and Gemini answer the same question side by side in a Council. Below them, Gemini as the judge compares the answers in a table." width="900">
</picture>

</div>

## Why AI Agent Room

Coding agents are strongest when they check each other's work. AI Agent Room puts the agents you already use in one window and lets them work as a team on your project. You stay in charge of every edit and every command.

- **Use what you have.** Connect each agent with an API key, or through the CLI you already use and are signed in to: Claude Code, Codex, Gemini CLI or Antigravity.
- **Let them work together.** One agent leads and asks the others for help. Or several answer side by side and a judge compares the answers. Or a planner, a builder and a reviewer work in turn.
- **Hand over bigger jobs.** A workstream breaks a goal into tasks. Up to four agents work at once, each on its own Git branch, and the work goes in only if your checks pass.
- **Leave your desk.** The Android app shows what every agent is doing on all your PCs, and lets you answer, approve, stop and start work.
- **Keep control.** Every change shows as a diff you can apply or revert. Commands wait for your approval unless you choose otherwise, and rooms can be locked to read only.

The desktop app is a native program written in Rust. It draws its own window, with no browser engine inside, in a light or a dark look.

## Download

The app for Windows is in the **[latest release](https://github.com/bc160201983/AI-Agent-Room/releases/latest)**. The apps for macOS, Linux and Android are in **[version 2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0)** for now.

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-Rust-<version>-windows-x64-setup.exe` |
| macOS 12 or later, Apple silicon | `AI-Agent-Room-Rust-<version>-macos-arm64.dmg` |
| macOS 12 or later, Intel | `AI-Agent-Room-Rust-<version>-macos-x64.dmg` |
| Ubuntu 24.04, Debian 13 or later, 64-bit | `AI-Agent-Room-Rust-<version>-linux-x64.deb` |
| **Android 7 or later** (64-bit ARM phones) | `AI-Agent-Room-<version>-android-arm64.apk` |

The checksums are in `SHA256SUMS.txt` and `SHA256SUMS-rust.txt`.

The app is used every day on Windows. The macOS and Linux versions are built and started once on GitHub, but have had little real use so far. Please [report](https://github.com/bc160201983/AI-Agent-Room/issues) what doesn't work.

<details>
<summary><b>Opening it the first time</b></summary>

The files aren't signed with an Apple or Microsoft developer certificate yet, so your system warns you the first time.

- **Windows**: if SmartScreen shows **Windows protected your PC**, choose **More info → Run anyway**. It installs for your account only and needs no administrator.
- **macOS**: open the `.dmg` and drag **AI Agent Room Rust** to **Applications**. If macOS says it can't check the app, open **System Settings → Privacy & Security** and choose **Open Anyway**. You can also run this once in Terminal:

  ```sh
  xattr -dr com.apple.quarantine "/Applications/AI Agent Room Rust.app"
  ```

- **Linux**: install with `sudo apt install ./AI-Agent-Room-Rust-*-linux-x64.deb`. It needs a graphics driver with Vulkan.
- **Android**: open the `.apk` on the phone and allow your browser or file manager to install apps when Android asks. Play Protect may warn that it doesn't know the app. Then [pair it with your PC](#your-phone).

Removing the app from a computer keeps your rooms and settings.

</details>

<details>
<summary><b>Updating</b></summary>

The desktop app looks for a new version shortly after it starts and every 6 hours. When one is out, a notice appears under the bell. Nothing changes until you choose to update, so you can save your work first. You can turn the check off in **Settings → General**.

- **Windows**: choose **Update** in **Settings → General**, then **Restart to update**.
- **macOS and the `.deb`**: **Update** opens the download page.
- **Android**: download the new `.apk` and open it. It installs over the old one and keeps your paired PCs.

</details>

<details>
<summary><b>Coming from version 1, or staying on the older app</b></summary>

Version 1 was built with Electron. Its **Update** button installs the newest version of that same older app, so download the native app from the table above once.

The native app opens the same rooms, workstreams and settings. Quit the older app first, because the two can't be open at the same time. The first time, the native app keeps a copy of what was there in the folder `before-rust`.

The older app still gets important fixes, and these are its files:

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-<version>-windows-x64-setup.exe` |
| macOS, Apple silicon or Intel | `AI-Agent-Room-<version>-mac-arm64.dmg` or `-mac-x64.dmg` |
| Linux, 64-bit | `AI-Agent-Room-<version>-linux-x86_64.AppImage` or `-linux-amd64.deb` |

It doesn't have GitHub projects, usage analytics, the Orchestrator switch in rooms, or most of what the phone app shows.

</details>

## Features

### Rooms: one conversation, one or more agents

Each room is a conversation about a project. Choose how the agents work for each message:

| Mode | How it works |
| --- | --- |
| **Lead** | One agent does the work. It can ask teammates for help or hand the work to one of them. |
| **Council** | The agents answer side by side. A judge compares their answers with your request. |
| **Pipeline** | A planner, a builder and a reviewer work in turn. The review includes the proposed diffs and test results. |

Switch on **Orchestrator** in any of them, and one agent plans the work, gives it to the others and checks the results. You can keep typing while agents work. Your messages wait their turn, or choose **Send now** to tell a working agent something without stopping it.

### Workstreams: an orchestrator and a team

<img src="docs/screenshots/app-workstream.png" alt="A workstream: the orchestrator reports that four of seven tasks are done and checked, and asks about a blocked one. The task list is beside it." width="900">

Describe a goal, and the orchestrator plans tasks, gives each one to an agent and checks the result. You choose:

- **The team**: which connected agents can take tasks, and how many work at once. By default the orchestrator decides, up to 4. Each works in its own Git worktree. That needs Git on your PC, but no GitHub, and one button sets it up. Tasks that depend on others start by themselves when it is their turn.
- **A check before work goes in**: a command such as `npm test`. Work that fails stays out, and its task goes back on the list with the reason. When two tasks changed the same lines, an agent puts both together.
- **Pictures as proof**: agents start the finished program or page, and the app takes a picture for the reviewer and for you.
- **Where the work goes**: your current branch, a new local branch, or a new branch pushed to GitHub.
- **Autonomy**: from read only, through asking before every command, to full access.

**Stop** and **Continue** pick up a task where it stopped, even after the app restarts. Claude Code, Codex and Antigravity go on in the same conversation, so they don't read everything again. A room can be turned into a workstream when a conversation grows into a project.

### Your phone

<img src="docs/screenshots/phone.png" alt="Four screens of the Android app: all PCs with a command waiting for approval, a task board, an overview of what each agent did, and a side chat with the orchestrator." width="900">

Follow and steer the agents on all your PCs from anywhere:

- **See everything at once**: every PC, the commands waiting for your OK, and what each agent is doing right now.
- **Act**: approve or decline commands, send messages while agents work, **Stop**, **Continue**, and start a workstream or a room on any PC.
- **Look closer**: the conversation, a side chat with the orchestrator, the task board, changed files line by line, tokens and plan limits.
- **GitHub**: issues, pull requests, releases and new repositories, through one of your PCs.
- **Alerts** when a command needs approval or work finishes.

The agents keep running on your PCs. To connect the phone:

1. Install [Tailscale](https://tailscale.com/) on the PC and the phone, and sign in to both with the same account.
2. On the PC, open **Settings → General**, turn on **Let phones and other PCs connect** and choose **Pair a phone or PC**.
3. Install the [phone app](#download), and enter the address and the code that the PC shows.

See [Phone](docs/GUIDE.md#phone) in the guide.

### Your projects on GitHub

<img src="docs/screenshots/app-github.png" alt="The GitHub page of a project: its open issues on the left, and one issue with its comments, a reply box and the button Give it to agents." width="900">

Look after your projects without leaving the app: answer, label and close issues, merge pull requests, and publish releases with files. An agent can sort the open issues and draft replies and release notes, and you decide what is posted. **Give it to agents** turns an issue into a workstream on its own branch, and merging its pull request closes the issue. A project that isn't on GitHub yet gets a repository from its room, private unless you say otherwise.

It uses GitHub's own program, [`gh`](https://cli.github.com/), and nothing is public until you choose it. See [GitHub](docs/GUIDE.md#github) in the guide.

### See what every agent does, and what it costs

- **Activity** lists every file an agent searched or read, every edit it proposed and every command it ran.
- **Plan** shows the to-do list Claude Code or Codex keeps for itself, updated live.
- **Costs** shows tokens, cache and cost by agent, model, task or single request, and says what is reported and what is estimated. Set limits for API spending and for agents on a plan.
- The sidebar shows what each working agent is doing, even in rooms you aren't looking at.

### Your other PCs

Run AI Agent Room on more than one PC and see them all from any of them. Each PC's rooms show in the sidebar under its name, and open with the conversation, plan, live line and approvals. The work runs on that PC, and each PC keeps its own rooms. Pair them in **Settings → General → Other PCs**, through Tailscale. See [Other PCs](docs/GUIDE.md#other-pcs) in the guide.

### Built for real projects

- **Project-wide access.** Open a folder and agents can search and read the whole project. Project search skips generated folders and credential files such as `.env`.
- **Reviewable changes.** Agents edit, create, rename and delete files through change cards with diffs. Apply them one at a time or all together, and revert them later.
- **Approved commands.** A command an agent wants to run shows with the folder it runs in. Run it, decline it, or allow commands for that room.
- **Attachments.** Add files, PDFs, Word documents and screenshots to a message.
- **History you can trust.** Checkpoints, archive and restore, forks, and automatic backups that recover a damaged room.
- **Agent management.** See each CLI's sign-in, plan limits, models and health. Get told about CLI updates, and import Claude Code or Codex sessions into a room.
- **Keeps working.** On Windows, closing the window leaves the agents running, with an icon near the clock.

## Getting started

1. **Install** the [app](#download), or [build it from source](#build-from-source).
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
4. **Pair your phone**, if you like, as described under [Your phone](#your-phone).

The [user guide](docs/GUIDE.md) explains every feature in detail.

## Privacy and safety

- The app runs on your computer and has no account or server of its own. Your requests go only to the providers you connect.
- API keys are stored encrypted with your system's secure storage when it is available.
- Your messages, attachments, the files agents read and relevant command output go to the providers taking part in the task. **Activity** shows which files each agent read.
- Phone and PC access is off until you turn it on. It then listens only on the PC's Tailscale address, port 47821, and lets in only phones and PCs paired with a code shown on the PC. The PC keeps only a hash of each device's key, and Tailscale encrypts the connection. A PC that shows another PC's rooms keeps that PC's key encrypted with the system's secure storage.
- GitHub is reached only through its own program, `gh`, for the projects you add. The app never reads or stores its token. Agents that sort issues or draft replies have no tools, because issues are written by strangers.
- Commands run with your user account. Autonomy settings judge a command by its text, so they are a safety net, not a sandbox. Use version control, and keep full access for projects you can restore.

## Build from source

```sh
git clone https://github.com/bc160201983/AI-Agent-Room.git
cd AI-Agent-Room
```

### The desktop app

You need [Rust](https://rustup.rs/) (stable) and Git. Windows also needs the Visual Studio C++ build tools, and Linux the packages named in the [workflow](.github/workflows/rust-app.yml).

```sh
cd rust
cargo run --release -p agent-room-desktop
cargo test --workspace
```

[rust/README.md](rust/README.md) has more on its parts and its installers.

### The phone app

You need [Flutter](https://docs.flutter.dev/get-started/install) and the Android SDK. [mobile/README.md](mobile/README.md) has the versions.

```sh
cd mobile
flutter pub get
flutter build apk --release
flutter test
```

### The older Electron app

You need [Node.js](https://nodejs.org/) 22.12, 24 or 26 (or newer).

```sh
npm ci
npm start        # build and open the app
npm run check    # TypeScript, unit tests, production build and desktop checks
```

### Project layout

| Folder | What's in it |
| --- | --- |
| `rust/` | The desktop app: rooms and rules (`core`), agents (`agents`), runs and workstreams (`engine`), and the window (`desktop`) |
| `mobile/` | The Android app, built with Flutter |
| `docs/` | The user guide and its pictures |
| `electron/`, `src/`, `shared/`, `tests/` | The older Electron app |

The tests of all three use stand-ins for the agents and for GitHub, so they need no accounts.

## Releases

The desktop app, the older app and the release tag have the same version number. The phone app counts its own versions.

1. Start the workflow [Rust app](.github/workflows/rust-app.yml) with the new tag. It tests, builds and starts the app on Windows, macOS and Linux, and puts the installers into a draft release.
2. Push the tag. The [release workflow](.github/workflows/release.yml) adds the older app's installers, which its **Update** button needs.
3. Build the phone app on the computer that has its signing key, and add the `.apk` to the draft and its checksum to `SHA256SUMS.txt`.
4. Add the notes from [CHANGELOG.md](CHANGELOG.md) and publish the draft.

## License

No license has been chosen yet. Until one is added, the code can be read, but all rights are reserved.
