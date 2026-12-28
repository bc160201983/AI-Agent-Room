# Changelog

Each section below is also the notes for that version's GitHub release.

## 2.3.2 — 2026-12-29

Folders over 2 GB can now go to GitHub, and it is clear that agents work side by side without GitHub.

**Updating:** on Windows, the native app offers this version by itself. Choose **Update** and then **Restart to update**. If agents are working, the app asks first. Coming from 2.1.0, stop your agents before you update, because that version closes without installing while they work. Your rooms, tasks and settings stay.

**This version is for Windows.** The apps for macOS, Linux and Android are still in [2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0). The phone app from there works with this version.

### Fixed

- **Folders over 2 GB can become a repository on GitHub.** The form only said that this is too much and left you there. It now shows what takes the space, and you take the tick away from what should stay on your PC, such as downloads, build results or the files of a game. The app adds that to `.gitignore`.
- **A large project goes to GitHub in parts**, one after the other, because GitHub takes at most 2 GB at once. The button shows which part is on its way. The GitHub panel of the room shows it too. If the internet goes away, **Send the rest to GitHub** goes on where it stopped, and the app asks before it closes in the middle of it. This also works for projects that already have a long history.
- **Set up Git here works for large folders too.** It shows the same list, so you choose what agents don't need in their copies.
- **Agents side by side need no GitHub**, only Git on your PC. The app now says so where you set it up, and so does the orchestrator when you ask it.

### Downloads

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-Rust-2.3.2-windows-x64-setup.exe` |
| macOS, Linux and Android | [version 2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0) |

The files without **Rust** in their names are the older app built with Electron. It has none of what is new here.

The files aren't signed with a Microsoft developer certificate, so Windows warns you the first time. See [Opening it the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. Checksums are in `SHA256SUMS-rust.txt` and `SHA256SUMS.txt`.

## 2.3.1 — 2026-12-28

The app finds GitHub's program `gh` and Git also when you installed them while it was open. With Git found, agents work side by side again.

**Updating:** on Windows, the native app offers this version by itself. Choose **Update** and then **Restart to update**. If agents are working, the app asks first. Coming from 2.1.0, stop your agents before you update, because that version closes without installing while they work. Your rooms, tasks and settings stay.

**This version is for Windows.** The apps for macOS, Linux and Android are still in [2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0). The phone app from there works with this version.

### Fixed

- **The app finds GitHub's program and Git also when they were installed while it was open.** It looked for them only in the folders it knew from its own start, and kept those over updates and while it ran in the background. So GitHub seemed to be missing, and agents worked one at a time because the project "isn't a Git repository". Now it looks again each time, and the agents and their commands find newly installed programs too.
- The GitHub window has a **Look again** button for right after you installed `gh` or signed in.
- **Agents no longer say that `gh` is missing or signed out when it isn't.** Some looked in a closed-off shell of their own that has no sign-in. They are now told to use the room's commands, which have yours. A command that failed because a program wasn't there or wasn't signed in is also no longer kept as something never to try again.
- Pull requests and branches on GitHub also work when only `gh` is signed in and Git has no sign-in of its own.
- Projects are recognized by more kinds of SSH addresses, and a folder that you connect to GitHub outside the app is noticed within half a minute.
- If Git isn't installed, or can't read a folder that has a Git history, **Workstream settings → Team** says that instead of offering to set up Git.

### Downloads

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-Rust-2.3.1-windows-x64-setup.exe` |
| macOS, Linux and Android | [version 2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0) |

The files without **Rust** in their names are the older app built with Electron. It has none of what is new here.

The files aren't signed with a Microsoft developer certificate, so Windows warns you the first time. See [Opening it the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. Checksums are in `SHA256SUMS-rust.txt` and `SHA256SUMS.txt`.

## 2.3.0 — 2026-12-27

Agents spend their time on building: they think and test less, work side by side by themselves, and show what they built.

**Updating:** on Windows, the native app offers this version by itself. Choose **Update** and then **Restart to update**. If agents are working, the app asks first. Coming from 2.1.0, stop your agents before you update, because that version closes without installing while they work. Your rooms, tasks and settings stay.

**This version is for Windows.** The apps for macOS, Linux and Android are still in [2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0). The phone app from there works with this version.

### New

- **The orchestrator decides how many agents work at once.** It looks at the goal and lets up to 4 agents work side by side where tasks don't need each other. This is the default now, also in workstreams you already have. Until now that was one at a time unless you changed it. Numbers from 2 to 4 that you chose stay.
- **One button makes a folder ready for it.** Agents that work at the same time need a Git repository without uncommitted changes. If something is missing, agents work one at a time in the folder as before, and **Workstream settings → Team** says why and offers **Set up Git here** or **Commit the changes**. Passwords, very large files and folders such as `node_modules` stay out, and pressing it sends nothing anywhere.
- **Pictures as proof.** An agent can start the finished program, or open a page of the project, and the app takes a picture of it. The agent that reviews the work sees it, and you find it in the task under **Pictures**. For videos, animations and games the app takes several and says whether something moved. An empty window doesn't count, and a picture alone doesn't finish a task: a test or a review has to confirm it.
- **Tasks line up by themselves.** The orchestrator can hand out all its tasks in one go. Those that have to wait start by themselves, even while the orchestrator is busy, and the board says what they wait for, such as **Starts once TASK-1 is done**. Tasks that change the same files go one after the other.
- **Clashes are put together.** When two tasks changed the same lines, the second one was refused and started again. Now its agent gets both versions and puts them together, and that is checked and reviewed like any other work. If it can't, its work is kept on the task's branch.

### Better

- **Agents think only as hard as a task needs.** Long thinking took most of the time in long workstreams. Extra high and Max are now kept for tasks that the orchestrator calls hard, and everything else runs at High at the most. Low, Medium, High and Auto stay as you chose them. A task keeps its level from start to finish. Switch it off under **Workstream settings → Rules → Think only as hard as needed**.
- **More building, less testing.** An agent that runs 20 commands in a row without changing anything has to make the change or report, and after 30 when its task only finds something out. The orchestrator no longer tests each task again after a check or a review. Missing tests that nobody asked for are no reason to refuse work, and agents write no new tests, scripts or reports unless the task or the goal asks for them. **Build before more testing** switches this too.
- **Fewer tokens for the same work.** When a long conversation is shortened, more of it makes way, so it is sent anew less often. Claude's program keeps an agent's work on a task in its cache for five minutes instead of an hour, which costs less to store. The orchestrator and the main chat keep the hour, because they often wait longer. Reviewers begin with the changes and open other files only where something is left open, and the orchestrator passes on the places in the code it already knows.
- **Finished tasks no longer wait for each other's reviews.** Checks still run one at a time. If other work went in meanwhile, it is brought in and the check runs again, so what goes in is what was checked.
- A task whose check fails only together with somebody else's work no longer counts as refused.
- At **Low** autonomy, an agent asks before it deletes a file also when it works in its own copy.
- Agents that work in a copy are told which ignored files, such as build results, are not in it. What they make in such places, for example a finished installer, is now copied into your folder when the task is done. Before, it was lost with the copy. A file you already have there is only replaced when the task edited exactly that version of it, or when an earlier task put it there.
- Installed packages are found anywhere in the project, not only at its top.
- Work that would write over a file of yours that isn't in Git no longer goes in. The task names the file.
- A project that an agent sets up inside yours goes in with all its files. Before, only an empty entry did.
- After a stop, more is kept: files that Git ignores, and the work of an agent that was in the middle of a merge of its own or had left its branch.
- When a task runs again, **Changes** no longer says that what went in the first time was taken out, or that refused work went in.

**Good to know:** when agents work side by side, finished work is committed to your branch. To have it written into the folder without commits, choose **One at a time** under **Workstream settings → Team → Agents at once**.

### Downloads

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-Rust-2.3.0-windows-x64-setup.exe` |
| macOS, Linux and Android | [version 2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0) |

The files without **Rust** in their names are the older app built with Electron. It has none of what is new here.

The files aren't signed with a Microsoft developer certificate, so Windows warns you the first time. See [Opening it the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. Checksums are in `SHA256SUMS-rust.txt` and `SHA256SUMS.txt`.

## 2.2.0 — 2026-12-27

Agents that work for hours no longer go round in circles, and you can see what each of them is doing.

**Updating:** on Windows, the native app offers this version by itself. **Stop your agents first**: in 2.1.0, updating while they work closes the app without installing the new version. Then choose **Update** and **Restart to update**. Your rooms, tasks and settings stay.

**This version is for Windows.** The apps for macOS, Linux and Android are still in [2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0). The phone app from there works with this version.

### New

- **The side chat is the orchestrator itself.** Where a room has an orchestrator, the panel is now called **Orchestrator**. Before, a second conversation with the same model answered there, which knew only the goal, the tasks and the latest messages. Now the one that runs the work answers: it knows its plan, what it read and said, and what each agent is doing right now. It also remembers in its work what you said there. What you ask it to change goes into the work at its next step, as before.
- **The chat shows what is going on.** A card above the message box lists every agent at work with its task, what it does this moment, for how long, and what it wrote or did last. An agent with two tasks is there twice. Replies that are being written say **Working**, and their last line keeps moving between steps, where it only said **Waiting for response…** before. If an agent shows nothing new for more than three minutes, the card says so.
- **A task opens large.** A click on a card of the **Board** opens the whole task over the window: what happens now, what to do, the result, evidence and review, every step and changed file, time and tokens. It opens from the list, the card above the message box and the chat too.
- **Drafts.** Closing a new workstream or a new room with something in it asks whether to save it as a draft or discard it. Drafts are in the sidebar and survive a restart. A new room in which you did nothing goes away by itself when you leave it.
- **Your own messages** can be copied, and edited and sent again.
- **An agent whose work is refused twice is replaced.** The app then gives the task to another agent on the team, with the work so far and the whole reason, and the room says who takes over. The new agent never reviews its own work. When everyone's work was refused, the app stops trying and asks you.
- **Fixing comes before more testing.** After two tasks in a row that only looked, tested or measured, something has to be built first. The task panel counts both. Switch it off under **Workstream settings → Rules → Build before more testing**.
- **No more endless polishing of tests and tools.** When three tasks in a row only changed the same test, benchmark or tool, the app goes on with what was on the list before, whatever the new tasks are called. Reviews of such files only ask whether what they show is right.
- **Tasks really run side by side.** With more than one agent at once, the next task starts as soon as an agent is free, instead of when all are done. A task that needs the computer to itself, such as a measurement, waits for the others.
- **Change who does a task while it runs.** **Give to…** on the card above the message box and in the task's window hands it to another agent, which goes on from what is there.
- **Reasoning for each agent.** Every agent under **Agents that can take tasks** has its own effort menu.
- **The whole review.** The agent gets all of it, and you can read it in the room and in the task. Small remarks no longer refuse a task, and a second review first checks whether the earlier points were fixed.

### Fixes

- The side panel and the pages in Settings no longer scroll a little further than what is in them.
- **A long conversation no longer ends a run.** When it gets too long for the model, the app shortens it and goes on by itself.
- A task whose agent says that it isn't finished is no longer marked as done.
- A command that reaches the limit of 15 minutes says so to the agent, which then tries a smaller part, and an agent that works on one task for long is told to finish and report.
- **The update button works for a copy of the app that lies beside its source code**, and updating while agents work asks first and then really installs.

### Downloads

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-Rust-2.2.0-windows-x64-setup.exe` |
| macOS, Linux and Android | [version 2.1.0](https://github.com/bc160201983/AI-Agent-Room/releases/tag/v2.1.0) |

The files without **Rust** in their names are the older app built with Electron. It has none of what is new here.

The files aren't signed with a Microsoft developer certificate, so Windows warns you the first time. See [Opening it the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. Checksums are in `SHA256SUMS-rust.txt` and `SHA256SUMS.txt`.

## 2.1.0 — 2026-12-26

The desktop app has a new look, light and dark, and takes better care of your work: a power cut, a lost connection or a busy Git folder no longer costs you anything.

**Updating:** on Windows, the native app offers this version by itself. Choose **Update** and then **Restart to update**. On macOS and Linux, download it below. The older app's **Update** button only installs newer versions of the older app, so [download the native app](https://github.com/bc160201983/AI-Agent-Room#download) once.

### New

- **A new look for the desktop app**: calmer and more compact, with the room and the side panel as cards, one scale for text and space, and one blue for what matters most. The search and **New room** are at the top of the sidebar.
- **Light and dark**: the app follows your computer's setting. Choose one in **Settings → General → Appearance**.
- **What you type is kept**: messages, side questions, attached files and texts for GitHub that you haven't sent come back after the app was closed. A message that fails goes back into its box. The phone app keeps unsent words too, also when Android ends it.
- **Everything works with the keyboard**: **Tab** reaches every button in the message box, the forms and the menus and shows where you are. Arrow keys go through a menu.

### Fixes

- **Rooms survive a power cut.** Files are on the disk before they replace the old ones, and damaged settings are kept beside the new ones.
- **A task's work is never thrown away.** Work that Git can't commit or merge, for example because you are in the middle of a merge, stays on its branch. The app tells you what is in the way, and the next run goes on from there.
- **Commands ask when they should.** Extra spaces, quotes or brackets no longer get a command past **Always ask** and **Always run**. Paths outside the project, more ways to delete or install, and files with passwords now ask as well.
- **A message arrives once**, also when the connection drops right after a phone or another PC sent it.
- **No approval by accident on the phone.** For a moment after a waiting command comes or goes, no card takes an answer, so a second tap can't approve a command you haven't read.
- Buttons that send something to GitHub can't act twice, and the answer to an older search is ignored.
- The workstream form and the settings ask before they throw changes away.
- In small windows, headers and tabs wrap, and the list of shortcuts scrolls.
- On the phone, what went wrong shows above the message box, and settings say when Android holds back alerts. Pairing a PC again keeps drafts and earlier alerts.
- The older app got the fixes that protect a task's work, and keeps what the native app saved in a room.

### Downloads

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-Rust-2.1.0-windows-x64-setup.exe` |
| macOS 12 or later, Apple silicon | `AI-Agent-Room-Rust-2.1.0-macos-arm64.dmg` |
| macOS 12 or later, Intel | `AI-Agent-Room-Rust-2.1.0-macos-x64.dmg` |
| Ubuntu 24.04, Debian 13 or later, 64-bit | `AI-Agent-Room-Rust-2.1.0-linux-x64.deb` |
| Android 7 or later, 64-bit ARM | `AI-Agent-Room-2.1.0-android-arm64.apk` |

The files without **Rust** in their names, apart from the Android app, are the older app built with Electron. It has only a part of what is new here.

The files aren't signed with an Apple or Microsoft developer certificate, and the phone app isn't from Google Play, so your system warns you the first time. See [Opening it the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. The macOS and Linux apps were built and started once on GitHub, but have had little real use so far. Checksums are in `SHA256SUMS.txt` and `SHA256SUMS-rust.txt`.

## 2.0.0 — 2026-12-25

AI Agent Room is now a native app, written in Rust. It draws its own window, with no browser engine inside, and opens the rooms, workstreams and settings you already have. The Android app is a download too, so your phone can follow and steer the agents on all your PCs.

**Coming from 1.0.1?** Its **Update** button installs version 2.0.0 of the older app. Download the native app from the table at the end once, and quit the older app before you open it. After that, it updates itself on Windows when you choose **Update**.

### New

- **The desktop app in Rust**, with the same look, for Windows, macOS and Linux. It keeps a copy of your data from before in the folder `before-rust`.
- **The Orchestrator switch in rooms**: in Lead, Council or Pipeline, one agent plans the work, gives it to the others and checks the results. Tasks say how they were proven, another agent can review them, and a task that keeps failing goes to someone else.
- **What the work costs**: **Costs** shows tokens, cache and cost by agent, model, task or single request, and says what is reported and what is estimated. Set limits for agents on a plan.
- **Agents go on where they were**: Claude Code, Codex and Antigravity continue the same conversation with each step, after **Stop** and after a restart, so they don't read everything again. Long conversations are made shorter by themselves, and the work goes on.
- **The phone app follows all your PCs**: pair it with each PC, and one screen shows them all, with the commands waiting for your OK first, then the work running on any PC, then each PC's rooms. A PC that is off doesn't affect the others. The phone keeps the PC it is already paired with, and the PCs need no update.
- **New design for the phone app**: replies are formatted, with headings, lists, tables and code you can copy. One bar at the bottom holds the live work, commands waiting for your OK and your message.
- **The phone app shows much more of a room.** **Side chat** asks the orchestrator while the work goes on. The **Board** has a column for each state, and a task opens with its result, evidence, time and tokens. **Overview** shows what each agent did, the changed files line by line, tokens, memory and setup. A PC's page shows how much of its Claude and ChatGPT plans is used. Side chat, overview and plan limits need the Rust app on that PC.
- **Start work from the phone**: **New** on the first screen starts a workstream or a room on any of your PCs. Choose the project from the ones that PC's rooms used, or look through its folders, then the branch, the agents with their models and effort, how many work at once, and what they may do without asking. The room shows up on the PC without changing what is open there. This needs the Rust app on that PC.
- **Delete a room in one step**, on the phone and in the Rust app: the bin at the top of a room on the phone, or **Room actions → Delete room** on the PC. Both ask first, and can archive the room instead.
- **Your GitHub projects in the app**, on the PC (Rust app) and the phone. A page for each project has its issues, pull requests and releases. Read, search, answer, label and close issues, look through a pull request and merge it, and publish releases with notes and files. An agent can sort the open issues, or write a reply or release notes for you to check first. **Give it to agents** turns an issue into a workstream on its own branch, and the room's **GitHub** panel makes the pull request that closes it. Nothing is posted, merged or published until you choose it. It uses GitHub's own program, `gh`, so the app never sees your password.
- **Connect any room to GitHub**: in the Rust app, choose **Connect to GitHub** beside the folder at the top of a room, or under **Workspace** in the sidebar. On the phone, it is in the room's **Overview**. Before, GitHub only showed up in rooms whose folder was a copy of a project.
- **Create a GitHub repository from a room**, in the Rust app and on the phone, when its project has none yet: **Connect to GitHub → Create a new repository**, or **Overview → Create a new repository** on the phone. It starts on private, shows what goes there first, and keeps files that look like passwords on your PC.
- **Drag the sidebar and the panel wider or narrower** in the Rust app. Double-click the edge for the usual width. The app remembers what you chose.
- **The Rust app fits small windows**, down to 600 by 440. The sidebar and the panel make way for the room, forms and settings go into one column, and nothing overlaps or runs out of the window.
- **The app in Rust keeps running when you close its window** (Windows): agents go on and your phone stays connected. An icon near the clock opens the window again or quits the app. You can turn this off in **Settings → General → Background**.
- **A workstream can start read only** in the Rust app: agents read the project and write what they would change, but can't change files or run commands. Switch on **Read only** in the form, and allow changes later at the top of the workstream.

### Fixes

- Scrolling in the Rust app: each panel, issue, pull request and release keeps its own place instead of starting where the last one was. The side chat opens at your last question, and a long message scrolls in its box.
- The Rust app shows Claude's 5-hour and weekly limits again. Newer versions of Claude Code add words to those lines, and the app skipped them. Antigravity's limits now say which models they cover.
- Phones can connect to the Rust app on Windows again. It did not find the PC's Tailscale address, so it never started listening.
- The phone app notices a connection that went dead without closing, and loads the open room again when it is back. Commands and finished work from the time it was offline now give an alert.
- **A stopped task keeps its work.** When a task in its own copy is stopped, fails or runs out of steps, what the agent made is kept on the task's branch, and its next run goes on from there. It used to be thrown away.
- Tasks in their own copies also work when the open folder is a part of a larger repository, when packages in a workspace use each other, when the project has a rule for commit messages, and when the agent commits by itself.
- A command that fails shows the error number the program gave. On Windows, it was often shown as 1.
- Commands for agents: `&&` works in Windows PowerShell, text in other languages arrives as it was written, a server left running in the background no longer holds up the task, and long builds get 15 minutes instead of 5.
- When an agent writes a request the app can't read, the agent is told, so it can ask again. Before, the request was lost without a word.
- **Escape** closes Settings and other windows instead of stopping the agents behind them, and what you type no longer goes to the room behind the window.
- Quitting from the menu, or for an update, stops the agents and their commands too.
- A message sent from a phone or another PC is no longer lost when the agents finish before they read it: it starts the next run, or the room says that it was not read. Rooms you make, rename or archive show up on your other devices right away.
- On the phone, **Back** on the first screen leaves the app open in the background instead of closing its connections, and new alerts no longer replace older ones.
- When the lead's time is up while it is still writing, its teammates are called in as soon as it stops writing, not up to 15 seconds later.
- Pictures and files that agents name in a message open when you choose them, and agents can look at pictures in the project.
- Ollama models no longer lose the start of a long task. ChatGPT by API works with an effort chosen while its model is an older one, such as `gpt-4.1`.
- More files with passwords are kept from agents, such as `prod.env`. Saved API keys that can't be read are never overwritten.

### Downloads

| System | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `AI-Agent-Room-Rust-2.0.0-windows-x64-setup.exe` |
| macOS 12 or later, Apple silicon | `AI-Agent-Room-Rust-2.0.0-macos-arm64.dmg` |
| macOS 12 or later, Intel | `AI-Agent-Room-Rust-2.0.0-macos-x64.dmg` |
| Ubuntu 24.04, Debian 13 or later, 64-bit | `AI-Agent-Room-Rust-2.0.0-linux-x64.deb` |
| Android 7 or later, 64-bit ARM | `AI-Agent-Room-2.0.0-android-arm64.apk` |

The files without **Rust** in their names, apart from the Android app, are the older app built with Electron. It has only a part of what is new here.

The files aren't signed with an Apple or Microsoft developer certificate, and the phone app isn't from Google Play, so your system warns you the first time. See [Opening it the first time](https://github.com/bc160201983/AI-Agent-Room#download) for what to do. The macOS and Linux apps were built and started once on GitHub, but have had little real use so far. Checksums are in `SHA256SUMS.txt` and `SHA256SUMS-rust.txt`.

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
