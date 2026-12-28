# AI Agent Room user guide

AI Agent Room gives coding tasks to one agent or a team, on your PC and from your phone. For downloads and an overview, see the [README](../README.md).

This guide is about the native app, written in Rust. The older app, built with Electron, works the same way where it has the same feature. It doesn't have the Orchestrator switch in rooms, GitHub projects, usage by request, or most of what the phone app shows.

## Start the app

Install the app from the [latest release](https://github.com/bc160201983/AI-Agent-Room/releases/latest), or run it from source: `cd rust`, then `cargo run --release -p agent-room-desktop`. See [Build from source](../README.md#build-from-source) for what you need.

1. Open **Settings** and choose how to connect each agent. Installed CLIs use their own model and effort defaults on a fresh setup. You can select a model or type an ID. A green dot means configuration was detected. Use **Test** to check a connection. **Settings → Manage agents** shows whether each CLI is signed in, its plan limits and its models. See [Managing agents](#managing-agents).
2. **Test** and **Fetch list** use the current draft. **Cancel** discards it. A connection test can send a real request to your chosen provider. Save settings when ready.
3. Attach individual files with **+** or open a project to give agents access to its files. Requests, attachments, selected evidence and relevant command output may be shared with providers involved in the task.
4. Choose a mode in the message box. Check the recipients and press **Enter** to send. **Ctrl + N** opens a new room. Room drafts, selected files and terminal logs stay separate for each room. To close a new room again, choose the X beside its name. See [Drafts](#drafts).

| Mode | How it works |
| --- | --- |
| Lead | A selected agent can consult teammates or hand off work. You can start a message with an enabled agent ID such as `@claude` to choose the initial lead. |
| Council | Available agents respond in parallel. The judge compares the answers with the original request. A completed retry clears the previous synthesis. |
| Pipeline | The planner, builder and reviewer work in sequence. The final review includes proposed diffs and the available test evidence. |

In Lead mode, the app calls in teammates when the lead has worked for 180 seconds, or taken 8 steps, without an answer or real progress such as an edit. Time spent writing a reply or an edit doesn't count, and neither does waiting for your approval or a review. A reply in progress is stopped only after a 15-second pause past the limit. ChatGPT through its local CLI, and file edits from Gemini by API or Ollama, arrive all at once, so the app can't see them being written and the limit still applies. You can change both limits in **Settings → Collaboration**.

An agent can take up to 30 steps for one message, where a step is a round of reading, editing or running something. On the last step it must answer, and the app offers **Continue** so you can give it more. Change **Steps per message** in the same place. When a long run’s conversation outgrows what a model can take, the app shortens its older steps to one line each and the work carries on. The instructions, your messages and the latest steps stay whole, and Activity shows **Shortened … earlier steps to make room**. If your settings still had the old limits of 6 steps, 2 steps and 45 seconds, the app raised them once.

## Workstreams

Use a workstream for work that needs several tasks. An orchestrator plans them, gives them to the agents you allow and checks each result. You can use the same model for the orchestrator and the main agent, or a different one for each.

1. Choose **+** beside **Workstreams** in the sidebar, or type `/workstream`.
2. Pick the kind of work. This sets how the orchestrator plans. **Quality and risk check** also suggests a goal.
3. Describe the goal, choose the folder and the models, and set the autonomy. Choose the team and where the work goes (below). Then choose **Start workstream**.

Closing the form with something written in it asks whether to keep it as a draft. See [Drafts](#drafts).

To carry on from a conversation, open **Room actions** (•••) in a room and choose **Turn into workstream**. The same setup opens, filled in from the room: its name, folder and lead. If the room runs commands without asking, the autonomy starts at **Full access**. The room keeps its conversation, changes and memory, and moves under **Workstreams**. The orchestrator reads the earlier conversation as background, and a marker in the chat shows where the workstream began. This can't be undone, and a workstream can't be forked. To keep the room as it is, fork it first and turn the fork into a workstream.

It runs on this computer, in the folder you choose, while the app is open. The goal stays at the top. While it works, the sidebar shows each agent under the workstream with the task it is on. **Tasks** shows the work as a list, a board or insights with estimated cost and time. Select a task in the list to see which agent did it, whether its work passed the check, what the agent reported, jump to it in the chat or run it again.

A click on a card of the **Board** opens the whole task over the window: what its agent does this moment, what there was to do, the result, the evidence and the review, every step it took and every file it changed, with its time and tokens beside them. The arrows go to the task before and after it. **Show in the chat** jumps to its reply, and **Ask the orchestrator about it** starts a message about it. The same view opens from **Open the whole task** in the list, from an agent at work above the message box, and from the name of a task in the chat.

### Team, checks and branches

- **Agents that can take tasks**: the main agent, plus any other connected agent you tick. The orchestrator picks one for each task. Agents other than the main one use the model set for them in Settings.
- **Think only as hard as needed**, on the **Rules** page of the settings, is on by default. Long thinking takes most of an agent's time, so **Extra high** and **Max** are kept for hard tasks. Everything else runs at High, also the orchestrator. If you chose High or less, all tasks run at what you chose. The orchestrator says that a task is hard before it starts. After that the level stays until the task is done, also when its work is refused. An agent on **Auto effort** decides for itself. Switch the rule off to have your level used at all times.
- **Fewer tokens** need no setting. A shortened conversation has to be read anew as a whole, so the app shortens it rarely and then by a lot: about a quarter of what fits is kept. For models with a small context it keeps half. Claude's program stores an agent's work on a task for five minutes instead of an hour, which costs less. The orchestrator and the main chat keep the hour, because they often wait longer. Reviewers differ a lot in how long they take. A request in **Usage** says how long it took.
- **Build before more testing**, on the same page: after two tasks in a row that only looked, tested or measured, something has to be built first. Inside a task, an agent hears after 8 commands in a row without a change that it is time to build or to report. After 20, no more run until something in the project has changed, except for three to end what it started. A task that only finds something out gets 15 and 30. What commands change counts too, but the app only sees that in a Git repository, and not in files that Git ignores. In a folder without Git it only tells the agent. A message from you starts the count again. The orchestrator goes on after each task that was checked or reviewed instead of testing it again. A reviewer only reads, so without a check command the orchestrator runs the project's build or tests after several tasks and before it finishes.
- **Agents at once**: **The orchestrator decides** is the default, also in workstreams from before it was there. The orchestrator then lets up to 4 agents work side by side where parts of the goal don't need each other, and one after the other where they do. You can also choose a number from 1 to 4 yourself. Each task works in its own copy of the project: a Git worktree on its own branch, in the app's data folder. Finished work is committed to the branch you chose under **Where the work goes**. Ignored `node_modules`, `.venv` and `venv` folders anywhere in the project are linked into the copy, not copied. In a workspace, links to the project's own packages lead to the copy's versions. Other files that Git ignores, such as build results and downloads, are not in the copy; agents are told what is missing and where it is. What a task makes in such places, for example a finished installer, is copied into your folder when the task is done. While a task isn't finished, such files wait in the app's data folder for its next run. A file you already have there is only replaced when the task edited exactly that version of it, which you can revert, or when an earlier task put it there and nobody changed it since. Otherwise yours stays, and the task says what stayed out.
- **What working at once needs**: the project in Git on your PC, with at least one commit, on a branch. It needs no GitHub: no account there, and no repository. In any other folder, agents work one at a time in the folder itself. A copy starts from the last commit. So when the folder has changes that aren't committed, the orchestrator also keeps to one at a time, in the folder itself, and no work is left behind. The same goes for a project with Git submodules, because a copy would be without their files, and what a task changes inside one can't go in from a copy. With a check or a number that you chose, tasks work in copies anyway, and the settings say what those are without. A number you choose stays, also while the folder isn't ready for it. The settings say what is missing, with a button beside it: **Set up Git here**, **Make the first commit** or **Commit the changes**. It commits what is in the folder, or in the whole repository when the folder is a part of one. Files with passwords or keys, files over 100 MB and folders such as `node_modules` stay out and go into `.gitignore`. So do projects with a Git history of their own inside the folder, when your project already has a commit. Before the first commit, the button stops and names them: open one of them instead, or put them into `.gitignore`. A folder with more than 2 GB of new files shows what takes the space first. Take the tick away from what agents don't need, such as downloads or the files of a game, and it stays where it is, outside Git. Up to 10 GB can go into the first commit, and 2 GB into a later one. Nothing leaves your PC, unless you chose **New branch on GitHub**: that branch starts with everything that is committed. Once agents worked in copies, later changes of your own don't hold them up any more, but they aren't in the copies until you commit them.
- **Who starts when**: the orchestrator can hand out all its tasks in one go. A task that comes after another one, that changes the same files, or that has no free agent yet waits, and its card on the **Board** says for what, such as **Starts once TASK-1 is done**. It then starts by itself, also while the orchestrator is busy. While the orchestrator tests something, nothing new starts.
- **Check before work goes in**: a command such as `npm test`. In a Git repository, each task's work is committed in its copy, the latest work is brought in, and the check runs there. The work is merged only if the check passes. If other work went in during its check or review, that is brought in too and the check runs once more, so what goes in is what was checked. Finished work goes in one task at a time. Work that fails stays out, and the task goes back on the list with the reason. When two tasks changed the same lines, the agent whose work comes second gets both versions and puts them together, and that is checked and reviewed like any other work. If it can't, its work is kept on the task's branch. Work that would write over a file of yours that isn't in Git doesn't go in; the task names the file. Without Git, the check runs in the folder after each task, and work that fails is already in the folder. The check runs without asking, like a command you type in Terminal.
- **Pictures of the result**: an agent can start your finished program, or open a page of your project, and the app takes a picture of that window only, then ends the program. The agent and the reviewer look at it, and you find it in the task under **Pictures** and among the evidence. For a video, an animation or a game it takes several and says whether something moved. A picture alone doesn't finish a task: a test or a review has to confirm it. Starting a program asks first like any other command, depending on the autonomy.
- **Where the work goes**: **Current branch** works on the branch you are on. **New local branch** makes a branch from it and works there, so your branch stays as it was until you merge. **New branch on GitHub** also pushes the branch, and each task's work once it goes in, to the repository's `origin`, using your own Git sign-in, or the one of GitHub's program `gh` where Git has none. Pushing never happens otherwise. You choose this when you start, and can't change it later. If you switch branches yourself, the workstream switches back to its branch when it next runs.

With **One at a time** and no check, edits are written straight to the folder. In a copy, an agent at **Low** autonomy asks you before it deletes a file, and files that can start programs, such as those in `.claude`, are left to you unless the workstream has **Full access**. Each task's merge shows in its reply as Git steps, and a merged change can still be reverted from the chat.

A run goes on until the goal is met, however many steps that takes. When the orchestrator stops early, for example to ask whether it should continue, the app sends it back to the tasks that are left. When the list is finished, the orchestrator compares the goal with what was really checked and adds the tasks that are missing. A run ends on its own only when:

- the goal is met.
- it needs a decision or access that only you can give. It does the tasks that can go ahead first.
- you asked it to stop.
- it is going in circles: no agent has finished a turn in the last 80 steps.
- an agent reports an error that waiting won’t fix, such as being signed out, or your budget cap is reached.

When an agent reaches its plan limit, or its service or your connection is down, another agent on the team stands in. If nobody can answer, the run waits and tries again, every 15 minutes at most for a limit and every 10 for an outage. Activity shows **Asking … again when its limit resets** with the time of the next try. To stop waiting, choose another agent in the workstream’s settings. The computer has to stay on and awake, with the app open.

**Stop** ends the work and puts the current task back on the list. **Continue** carries on with what is left, starting with a task that was stopped partway, also after the app restarts. The agent gets its earlier report on that task and continues from there instead of starting over. In its own copy, what it had made is kept on the task's branch until the task is done. The same goes for finished work that Git can't merge, for example because you have changes to the same file that aren't committed, or are in the middle of a merge: the task says what is in the way, and running it again brings the work in. Until then, **Changes** shows it as not in your project. A message you write while it works waits until the run finishes. Choose **Send now** on it to pass it on straight away: each agent at work reads it at its next step, and the orchestrator before its next turn. If you ask it to stop and save, the agents save their work and the orchestrator ends the run, saying what is done and what is left. **Stop** ends the run at once. Choose the orchestrator’s name in the message box to change the goal, models or autonomy. Changes apply from the next step, also while it works, and a task already underway finishes with its agent. You can also ask in the chat, for example “use Claude for the tasks” or “let Claude orchestrate”. The orchestrator can switch to an agent you name, but never changes the team on its own.

Agent CLIs run with their own edit and shell tools turned off, so every change goes through the app. Some agents take that for a read-only project. The app tells them it isn't, and tells the orchestrator to give the task again when an agent says it can't write.

**Orchestrator**, in the side panel, is where you talk to the orchestrator beside its work. It is the same one that runs the work: it knows its plan, what it read and said, and what each agent is doing right now. The work goes on while you talk, and it remembers what was said there, in this run and in later ones. When you ask for a change, such as “skip task 7” or “use Claude for the tasks”, your message goes into the work word for word, and the orchestrator acts on it at its next step. Your message then shows **Taken into the work**. If the work isn’t running, the message starts it. There it can read the project, but it changes files and tasks only in the work itself.

### Autonomy

Edits in a workstream don't ask you first. You can revert each one. Autonomy decides what else happens without asking:

| Level | Runs without asking | Asks first |
| --- | --- | --- |
| Low | Edits, new files and renames | Every command, and deleting a file |
| Medium | Also deleting files, and common test, build and Git status commands | Any other command |
| High | Also most other commands, such as installing a project package | Commands that look like they delete or move files, change Git history or branches, publish, push, install for the whole computer, use tools such as `curl` or reach outside the project |
| Full access | Every command | Nothing |

The same goes for a task that works in its own copy. Its deletions reach your folder when its work goes in. Except at Full access, commands that name a file with passwords or keys, such as `.env`, ask first, and so do edits to files that other programs start by themselves, such as `.claude`, `.husky` or `.mcp.json`. In its own copy, an agent can't change those files at all, and tells you what should go in them.

This is a safety net, not a sandbox. The app judges a command by its text, so it can miss a harmful one. Tests and builds run your project’s own code, and the app can’t check what that code does. Use version control, and keep High and Full access for projects you can restore. Autonomy only applies to workstreams. In an ordinary room, see [Commands](#commands).

## Message box

- **Enter** sends. **Shift + Enter** adds a line. The box grows as you type.
- **+** adds files, mentions, commands and playbooks, opens a project or turns on **Read only**.
- The mode menu switches between Lead, Council and Pipeline. The agent menu sets the lead or judge and its effort. It offers only the effort levels that agent and model can use. Claude 4.6 has no XHigh, the OpenAI API has no Max, and Ollama, Gemini CLI and OpenAI's older models by API, such as `gpt-4.1` (its **default**), have no effort setting. If a saved level doesn't apply, the menu shows the level the agent actually runs at, and your saved choice applies again when you switch back. Both menus are locked while agents work.
- Type **/** at the start of an empty message for commands such as `/council`, `/compact`, `/changes` and `/settings`. Commands run in the app and are not sent to the agents.
- Type **@** to find a project file and attach it. At the start of a message in Lead mode, `@claude` and the other agent names choose who leads that message.
- Press **Up** in an empty box to reuse an earlier message from the room.
- The ring shows how much of the context budget is used. Older messages are summarized automatically when it fills up, in a workstream also while the agents work. Click it to compact the history yourself.

You can keep writing while agents work. Each message waits above the box and sends when the run finishes, using the mode selected at that time. Edit or remove a waiting message there, or press **Up** to edit the last one. **Stop** or **Esc** ends the run. Stopping, or an error, pauses the waiting messages until you choose **Resume**.

To tell a working agent something without stopping it, choose **Send now** (the arrow in a speech bubble) beside a waiting message. The agent reads it before its next step and takes it into account from then on. Your message then shows inside the agent's reply. Works in Lead and Pipeline mode, and for each agent in a workstream. It is not available while the Council answers, or for a message with attached files. An API agent takes a step for each tool it uses, so it reads your message within seconds. A CLI agent runs its own tools inside one step, so it may finish first. If it finishes before reading your message, the message sends as the next one instead.

Waiting messages are saved with their attached files, so they are still there after the app closes or reloads. They come back paused, because the run they were waiting for has ended. Choose **Resume** to send them. In the Rust app, drafts and their files come back too, also those in the side chat and in the forms for GitHub.

In the Rust app, Claude Code, Codex and Antigravity go on in the same conversation after your next message, a stop, a pause or a restart of the app, so they don't read everything again. See [Going on where an agent was](../rust/README.md#going-on-where-an-agent-was).

Point at a message of yours to copy it, or to edit it and send it again.

## Drafts

What you begin and don't start isn't lost, in the Rust app:

- **A new workstream.** If you close its form, or the one of **Turn into workstream**, after writing or choosing something, the app asks: **Save as draft**, **Keep editing** or **Discard**. A draft stands under **Workstreams** in the sidebar with everything you chose. Click it to go on, or point at it and choose the bin to delete it. Starting the workstream removes its draft. If the app closes while the form is open, a draft is kept by itself.
- **A new room.** If you wrote something in it or changed its settings and then open another room, or choose the X beside its name, the app asks the same. As a draft it stays under **Rooms**. A new room in which you did nothing goes away by itself when you leave it.

A room in which nobody has written yet shows **Draft** in the sidebar.

## Attaching files

Click **+** and choose **Add files or photos** to pick one or more files, drag files into chat from your desktop or the Workspace sidebar, or paste a screenshot into the message box. You can attach files without opening a project. Click a filename to preview it or use **×** to remove it. Sending files with no message asks the agents to review them.

- A message can include up to 12 files. Text, code, PDFs and Word documents (`.docx`) can be up to 16 MB each. The app extracts text locally and marks excerpts. Each attachment includes up to 12,000 characters. PDF extraction stops after 80 pages and requires selectable text. For scanned pages, attach screenshots.
- PNG, JPEG and WebP images can be up to 5 MB each. Image interpretation depends on the model and its connection. With local CLIs, the agent may need to read the image using its own tools.
- Files are captured when you attach them. If you change a file before sending, remove it and attach it again. Only send files you want the participating providers to see. The app saves sent image copies in the `attachments` folder under Electron’s user data directory. Council saves the task and extracted text in room history so you can retry an answer.

## Project-wide access

Open the root of your project once. Each active agent, including the Council judge and Pipeline reviewers, can inspect the whole folder in both writable and read-only rooms. Attach a file to draw attention to it. The app sends a map of project paths and fetches file contents as requested. Models can search across folders, read several files at a time, continue through pages and request specific line ranges. An agent may only need a subset of the project. Context size, budget and tool limits still apply.

Project search checks source and documentation before bulk logs and traces. On large projects, the app returns the current matches after about five seconds and marks incomplete results. Select **Continue search** in the sidebar to keep looking. Agents can continue at the same point or focus on a specific folder.

Automatic discovery skips generated folders, common binary formats, local credential files such as `.env` and `prod.env`, and symbolic links. Keep sensitive data out of projects you share. Native CLI tools have their own permissions and may report a blocked read. Check **Activity** to see the files each agent actually inspected.

## Following a task

In **Council**, use **Compare** to follow all responses at once. Choose **Focus** or **Read full response** to read one answer at full width. Switch agents with the tabs. Scroll up to pause automatic scrolling and choose **Latest** to catch up. Use the copy or retry button on an individual response, or combine the answers again.

While a room works, the sidebar shows each working agent under it, with what it is doing now. That is the step it is on, such as **Reading src/cart.ts** or **Running npm test**, or **Waiting for your approval** when a command needs your answer. Without a step, it shows **Thinking** or **Writing an answer**. In **Council** and **War Room**, each agent still answering has its own line. The lines stay up to date while you work in another room, and go away when the run ends. A workstream shows each agent's task instead.

In the room itself, a card above the message box shows who is at work. For each agent it says which task it is on, what it does this moment and since when, such as **Running npm test 1m 12s**, and under that what it wrote or did last. In a workstream each task has its own line, so an agent with two tasks is there twice, and the top of the card says how many tasks are done. Between steps, a line names the plan step the agent is on. If an agent hasn't shown anything for more than three minutes, the line says so. Click a line to open its task, or to go to what the agent writes. Click the top of the card to fold it into one line, and again to open it. In a low window it starts folded. While one agent works and keeps a plan, the Plan card sits just above, and goes back into its reply when the run ends. The plans of several agents stay in their replies.

In the chat, a reply that is being written says **Working**, and its last line shows what the agent does and for how long while it is between steps.

Choose **Stop** to end the current run. You can retry unfinished responses individually. If you stop a retry before it finishes, the app restores any previous answer and comparison.

Live and saved replies display headings, code and tables. In narrow views, each table row shows its column labels. Hover over a file citation to see the path, or click to preview a file in the open project with the cited lines highlighted. Web links open in your default browser. Copying a response preserves the original Markdown.

**Activity** shows which agent searched, read a file, proposed a change or ran a tool. Expand a project search to see up to five matching paths and line numbers. Select a proposed edit to jump to its change card and use **Show Diff** to review the lines. Council changes always wait for your approval, even with auto-apply enabled. In a read-only room, Council agents can still inspect the project.

Each message keeps up to 100 recent actions in room history, including search terms and file paths. Active actions stay visible alongside recent results. Project searches show file and match counts as they run. Activity also reads supported events from [Claude Code](https://code.claude.com/docs/en/headless#stream-responses), [Codex](https://developers.openai.com/codex/noninteractive/) and [Gemini CLI](https://geminicli.com/docs/cli/headless/). Details depend on the CLI version and the events it sends. The activity log omits raw command output, except in workstreams. There you can select a command to see it with the end of its output.

**Plan** shows an agent's own to-do list while it works, above **Activity**. Each step changes in place as the agent reports it: to do, in progress, done, blocked or cancelled. The card shows only what the agent itself reports:

- **Claude Code**: its task list, with every step's status. Current versions keep it with `TaskCreate`, `TaskUpdate` and `TaskList`, and older ones with `TodoWrite`. Claude Code otherwise runs here with only `Read`, `Grep` and `Glob`, so the app adds these to-do tools for runs that show a plan. They keep Claude's list and change no files.
- **Codex**: the `todo_list` item from `codex exec --json`. Codex 0.177 sends it only when its own plan tool is on, so the app adds `-c tools.update_plan.enabled=true` for runs that show a plan. This applies to that run only and doesn't change your Codex settings. Codex reports only whether each step is done, so the other steps say **Not done** rather than in progress.
- **Gemini CLI**: its `write_todos` list, when the call succeeds. The app runs Gemini CLI in plan approval mode, and version 0.73 denies `write_todos` there, so a plan usually doesn't appear.
- **Antigravity (`agy`)** and agents connected by API don't report a to-do list, so they show no card.

Plans come from the agent doing the main work: the lead or a workstream task agent, each Council member in its own card, and the plan and review stages of **Pipeline**. A judge, reviewer or consulted teammate doesn't add a card. Each message keeps the last plan of each agent in room history. After **Stop**, the card shows **Not finished** for a step the agent never completed.

A reply can be up to about 32,000 tokens, plus room for reasoning, where the model supports it. The limit is lower when little of the budget is left. If a model still reaches its limit, the answer ends with **Reply cut off** so you can ask it to continue. Incomplete tool calls are never run, and a cut-off review does not count as an approval.

When Gemini uses Antigravity (`agy`), a read-only project review uses the CLI’s built-in file readers in one session. File activity appears separately from the answer. If a blocked read leaves the answer empty or a native review asks to start another room tool, the app asks Gemini once to finish from the evidence it already has. The follow-up uses the same [Antigravity session](https://antigravity.google/docs/cli/headless/#stream-prompts-from-stdin) and may use additional account quota. File permissions stay unchanged. If the response is still empty, check **Activity** for failed reads, then use **Retry Gemini** after the run ends. To supply new evidence, attach it to a new message. After the retry, choose **Synthesize with Judge** for a new comparison. Older Council turns containing raw event logs are repaired when the room loads.

In the Rust app, a message to Antigravity of more than about 150,000 characters goes in parts, in the same conversation. Gemini only confirms the parts before the last one, and the room doesn’t show that.

## Managing agents

**Settings → Manage agents** lists every agent. Choose one to see four tabs. Everything shown comes from the agent itself. When an agent can't report something, the tab says so instead of showing a guess.

- **Account** shows who the CLI is signed in as, how, and the plan, as the CLI reports it with `claude auth status`, the Codex app server's `account/read`, or `agy login --status`. The app never signs in for you and never opens sign-in or credential files. If a CLI is signed out, the tab shows the command to run in a terminal. Opening an agent also reads its plan limits: Claude Code's `/usage` report (current session and weekly, including per-model weeks such as Sonnet only), Codex's rate limits (the 5-hour and weekly windows for each limit, such as Codex and Codex Spark), and `agy usage`. Each limit says whether its number is the share used or the share left, and when it resets. Claude Code answers `/usage` itself without sending it to a model, and only for a Claude account sign-in. Antigravity CLI does not document its usage format, so the app reads the parts that state a percentage and otherwise shows its own text. Agents connected by API key have no plan limits here, because API use is billed per request. See Costs instead. The same tab shows the installed version and updates.
- **Models** lists the models the agent reports: `codex debug models`, `agy models`, the provider's list with your API key, or the models pulled into Ollama. Claude Code and Gemini CLI have no command that lists models, so the tab shows the names the app knows and says that they are not checked. Ticked models appear in the model pickers for rooms and workstreams. Until you change the list, pickers show the same models as before. Models the agent hides, and names the app knows that the agent didn't list, are labelled. **Make default** sets the model the agent uses. Save settings to keep these changes.
- **Health** sums up the connection, sign-in, updates, model list and limits. A limit at 80% or more is a warning. **Test connection** sends one short message, which counts toward usage.
- **Abilities & import** compares what the app does with the agent in API and CLI mode, such as images, reasoning effort, edits, read-only rooms and live plans. The table is checked against the real requests in the tests. MCP servers, plugins and skills set up in a CLI still work when it runs, but are not listed. For Claude Code and Codex, **Find sessions** reads that CLI's own session folder (`~/.claude/projects` or `~/.codex/sessions`, or the folder set by `CLAUDE_CONFIG_DIR` or `CODEX_HOME`). It runs only when you choose it. **Import** copies one session's messages into a new room. Tool calls, tool output and the agent's own instructions are left out. If the session's project folder still exists, the room opens it with project files locked. The original session is not changed. Antigravity and Gemini CLI sessions can't be imported.

## App updates

**Settings → General → About** shows the version you have. The installed app looks for a newer release on [GitHub](https://github.com/bc160201983/AI-Agent-Room/releases) about 30 seconds after it starts and every 6 hours. Turn this off with **Check every 6 hours**, or choose **Check for updates** at any time. A copy run from source doesn't update itself.

When a new version is out, the bell shows **AI Agent Room … is available**. Choosing it opens the About card. Nothing changes until you choose **Update**:

- **Windows**: the update downloads in the background while you keep working. When it's ready, save your work and choose **Restart to update**. The app closes, installs the new version and opens again. If a download fails, try again or choose **Open the download page**.
- **macOS and the Linux `.deb`**: **Update** opens the release page to download the new version. A Mac app can replace itself only when it is signed with an Apple Developer ID, which this app isn't yet.

The older Electron app installs only newer versions of itself. On Linux it also updates its AppImage and `.deb`. To change to the native app, download it from the release page once.

The phone app doesn't look for updates. Download the new `.apk` from the release page and open it. It keeps your paired PCs.

## Agent CLI updates

The app looks up the newest Claude Code, Codex CLI and Gemini CLI versions shortly after it starts and every 6 hours. Turn this off under **Manage agents → Account → Check every 6 hours**. A green dot on **Manage agents**, a mark on the agent in the sidebar and an alert show when an update is ready. Nothing is installed or updated until you choose **Update…** and confirm the exact command shown. The command matches how the CLI was installed: npm, Bun, Homebrew, or the CLI's own `update` command for Claude Code's native install, Codex and Antigravity. If an agent is using the CLI, the update waits for it to finish, and new work waits for the update. The output stays visible, and a failure explains likely causes such as a file still in use.

## Light and dark

The native app follows your computer's light or dark setting. To choose one yourself, open **Settings → General → Appearance**. The choice is for this computer only.

## Sidebar and panel widths

In the native Rust app, drag the edge of the sidebar or of the panel on the right to make it wider or narrower. Double-click the edge for its usual width. The board has a width of its own. The app remembers all of them. The conversation always keeps enough space to read, so a wide panel gets narrower when the window does.

### Small windows

The app fits windows down to 600 by 440. When a room would get too narrow, the sidebar goes first, and then the panel takes the room's place until you close it. The button at the top left, or **Ctrl+B**, opens the sidebar over the room. Choose a room, click beside it or press **Escape** to close it again. A long message scrolls inside its box.

## GitHub

The native Rust app shows your projects on GitHub, on the PC and in the phone app. It works through GitHub's own program, [`gh`](https://cli.github.com/), with the account signed in there. The app never asks for or keeps a password or token. If the app can't find `gh`, install it, run `gh auth login` in a terminal and choose **Look again**.

Choose **+** beside **GitHub** in the sidebar and pick a project. If one of your rooms uses a folder of that project, the app finds it. Otherwise, choose the folder at the top of the project's page, so that agents can work in it. A project can be removed from the app in its menu, which changes nothing on GitHub.

**On the project's page:**

- **Issues.** Read, search, answer, label, close and reopen them, and write new ones. **Let an agent write it** drafts a reply. It stays **Not sent** until you check it and post it.
- **Sort with an agent.** An agent reads the open issues and suggests labels, duplicates and replies. Untick what you don't agree with, then choose **Apply**. Nothing changes on GitHub before that.
- **Give it to agents.** Opens the form for a workstream with the issue as its goal, on a branch of its own. You look it over and start it.
- **Pull requests.** Read the description, checks, reviews and changed files, then merge, comment or close. **Ask for changes** sends your words to the agents that made it, not to GitHub.
- **Releases.** Choose a version, a title and a branch, write the notes or let an agent write them from what was merged, and add files. The app adds `SHA256SUMS.txt`. **Save draft** puts it on GitHub where only you see it. **Publish** asks once more, because everyone can see it. Files are chosen on the PC, and uploaded by it.

**Connect a room or workstream you already have.** If its folder is a copy of a GitHub project, it is connected by itself. Otherwise choose **Connect to GitHub** beside the folder at the top of the room, or under **Workspace** in the sidebar, and pick the project. In a narrow window, the one at the top is only GitHub's mark. The room can then work on the project's issues. Pull requests need a folder that is a copy of the project, so for those, start a workstream in one. **Disconnect this room** in the same place undoes it and changes nothing on GitHub.

**Create a repository when the project has none.** In a room whose folder isn't on GitHub, choose **Connect to GitHub → Create a new repository**. The app suggests the folder's name. Choose **Private** or **Public** (it starts on Private), and look at **What goes there** before you choose **Create repository**. Nothing is made or changed before that.

- **A folder without Git history** goes there as a first version. Files that look like passwords or keys, installed packages such as `node_modules`, files over 100 MB and other Git projects inside the folder stay on your PC, and the app adds them to `.gitignore`. An empty folder starts with a README.
- **A folder with commits** sends its main branch as it is. Changes you haven't committed stay on your PC. If a commit has a file that looks like passwords or keys, the app says which one and makes nothing.
- **A large folder** (over 1 GB) shows what takes the space, the largest first. Open a folder with its arrow to see inside. Take the tick away from what should stay on your PC, such as downloads, build results or the files of a game, and the app adds it to `.gitignore`. GitHub asks for less than 10 GB in a repository, so above that you have to leave something out. More than 500 MB goes up in parts, one after the other, because GitHub takes at most 2 GB at once. You can close the form meanwhile, but leave the app running. A repository that is made from the phone can't leave folders out and takes at most 2 GB, so make a larger one on the PC.
- **If the files don't arrive**, for example because the internet went away, the repository stays there, and **Send this folder to GitHub** in the panel tries again. If some parts are there already, the button says **Send the rest to GitHub**, and only the rest is sent. As long as nothing arrived and no file has changed since, you can still leave out more. To send something you left out, take its line out of `.gitignore`.

The app knows files with passwords by their names only, so check the others yourself before you make a repository public. A room without a folder gets a repository with only a README. To make one without a room, choose **+** beside **GitHub** in the sidebar.

**On the phone**, both are in the room under **Overview**: **Connect to a project** and **Create a new repository**. The phone shows the same lists of what goes to GitHub and what stays on the PC, and asks once more before it makes a public one. The PC does the work, so you can leave the page. To make a repository without a room, choose **GitHub → Add a project → Create a new repository**.

**In a connected room or workstream**, **GitHub** in the panel on the right shows the issue the room works on, the branch and the pull request with its checks. Put an issue into your message, make the pull request, and merge it when it is ready. When you make a pull request there, the app commits what isn't committed yet and pushes the branch. It refuses when a file in it looks like one with passwords or keys, such as `.env`, and it never pushes the project's main branch. If the work began from an issue, merging closes that issue.

Everything you post, merge, close or publish is done as you, for everyone who can see the project. The app looks for news every 5 minutes, and alerts you to new issues, comments and pull requests by others.

Issues are written by strangers, so the agents that sort, draft replies and write notes get them as text and have no tools: they can't read files, run commands or change GitHub. Claude, ChatGPT and agents connected with an API key can do these jobs. Antigravity can't, because it always has tools of its own. They use your plan or API like any message. A workstream that begins with an issue has the access you choose in its form, so read the issue first.

## Alerts, forks and shortcuts

- The bell lists approvals, finished replies and failures. **Settings → General** chooses which kinds to keep, whether to show desktop alerts while you are away, and a sound. Clicking a desktop alert opens its room.
- **Fork** on a reply, or **Room actions → Fork room**, copies the room up to that reply into a new room. Workstreams can't be forked. Both rooms use the same project folder.
- **Side chat** works in every room. Start a message with `/btw`, or select text in a reply and choose **Ask in side chat**. Where a room has an orchestrator, this place is called **Orchestrator**, and you talk to the orchestrator itself. **Quote** (Ctrl + L) adds the selected text to your message.
- In the Rust app, **Tab** and **Shift + Tab** go through every button, with a line around the one you are on, and the arrow keys go through an open menu. **Enter** or **Space** chooses.
- **Ctrl + K** searches rooms, actions and project files. **Ctrl + /** lists every shortcut, and **Ctrl + F** finds text in the chat.
- **Room actions → Open in** opens the project in an installed editor such as VS Code, Cursor, Windsurf or Zed. Choose the editor in **Settings → General**.
- **Room actions → Delete room** in the Rust app deletes the open room for good after you confirm, or archives it instead. In both apps, the bin icon in the archive deletes an archived room for good. Project files are not touched. In the Rust app, pictures you sent go with the last room that uses them.

## Phone

The Android app controls this app from your phone, wherever you are, on as many PCs as you pair. The agents keep running on the PCs. On the phone you can:

- See all your PCs on one screen: the commands waiting for your OK first, then the rooms where agents work now on any PC, then each PC's other rooms.
- See what each agent is doing, with the same plan, live line and timers as the PC.
- Read the conversation in **Chat**.
- Ask a question in **Side chat** while the work goes on. Where there is an orchestrator, it answers, and the phone shows when it passed a change on to the work.
- Follow the tasks on the **Board**, with a column for each state to swipe between, or as a list. Tap a task for its result, evidence, time and tokens.
- See in **Overview** what each agent did and with which model, the changed files line by line, the tokens, what the agents remember, and how the room is set up. Approving a change stays on the PC.
- Start a workstream or a room with **New**, on any PC that is connected. Only what is possible there can be chosen: its connected agents and their models, and branches where the folder is a Git project. In a room you choose which agent leads. Its model is the one set on the PC. The room opens on the phone, and on the PC it is added to the list without changing what is open there.
- Send a message. While agents work, it goes to them as **Send now**, and they read it at their next step. Words you haven't sent stay in the box, also after Android closes the app.
- Approve or decline a command an agent wants to run, from the first screen or in its room. For a moment after another command appears or goes, the buttons don't react, so that a second tap can't answer the wrong one.
- **Stop** the work, or **Continue** a workstream.
- Look after your projects on [GitHub](#github) through one of your PCs: answer and sort issues, give one to agents, merge pull requests and publish releases. **GitHub** is on the first screen. In a room of such a project, **Overview** has its issue, branch and pull request. In any other room, it connects the room to a project or creates a repository for it.
- Delete a room with the bin at the top of it. It asks first, and can archive the room instead, so that you can restore it on the PC. Agents at work there are stopped. Project files stay.

The phone reaches each PC through [Tailscale](https://tailscale.com/). Install it on the PC and the phone, and sign in to both with the same account. Then:

1. On the PC, open **Settings → General**. Under **Phone and other PCs**, turn on **Let phones and other PCs connect**. The card shows the PC's Tailscale address and port, 47821 by default. If Tailscale isn't connected, the card says so and checks again every 30 seconds. Windows may ask whether to let the app through its firewall the first time. Allow it on private networks.
2. Choose **Pair a phone or PC**. An 8-letter code appears. It works once, for 10 minutes, and 5 wrong tries end it.
3. Install the phone app from the [latest release](https://github.com/bc160201983/AI-Agent-Room/releases/latest) (`…-android-arm64.apk`), and enter the address and the code. The first time, also name the phone.

To follow another PC, do the same on that PC, then tap **Add a PC** on the phone. Each PC has its own connection, so one that is off doesn't affect the others: it shows as offline, and connects again by itself when it is back. Tap a PC to see all its rooms. The page also shows how much of the Claude and ChatGPT plans on that PC is used, and when they start again. The PC asks the installed programs for that, at most every 5 minutes, and no model gets a message. Its menu renames it on this phone, pairs it again, or removes it, which also takes the phone off that PC's list.

The phone appears under **Paired phones and PCs**, with when it last connected. **Remove** shuts it out at once. Turning off **Let phones and other PCs connect** stops listening. These changes take effect at once, without **Save Settings**.

The app listens only on the Tailscale address, never on your local network or the internet. Every request but pairing needs a paired phone's key, and the PC keeps only a hash of it. A paired phone can list the folders on the PC to choose a project, but not the files in them, and not hidden folders.

The phone shows the last 60 messages of a room, and cuts very long replies, with a note that the full text is on the PC. Files stay on the PC. **New**, **GitHub**, **Side chat**, **Overview**, the plan limits and deleting a room need the native Rust app on the PC. With the Electron app, a room shows **Chat** and, for a workstream, **Board**.

The phone app alerts you when a command needs approval or work finishes or stops. By default that works while the app is open. The alert says which room and PC it is about, and opens that room. Turn on **Stay connected in the background** in the phone app's settings to keep all PCs connected while it is in the background, with a quiet notification. If Android doesn't let the app show alerts, its settings say so, with **Allow** beside it. Android may still delay alerts while the phone is idle, and closing the app from Recents disconnects it.

## Other PCs

If you run AI Agent Room on more than one PC, any of them can show the others' rooms and steer their work. Each PC's rooms appear in the sidebar under **Other PCs**, under that PC's name, with a spinner while agents work, a mark when a command waits for approval, the tasks done, and what each agent is doing. Open one to see its conversation, plan and live line, with the same timers as on that PC. From there you can:

- Send a message. While agents work, it goes to them as **Send now**, and they read it at their next step.
- Approve or decline a command an agent wants to run. **Always allow** stays on the PC that runs the command.
- **Stop** the work, or **Continue** a workstream.

The work runs on the PC that owns the room, with its own folders, agents and accounts. Proposed changes show there as view-only: apply or reject them on that PC. A room shows its last 200 messages. Each PC keeps its own rooms, and nothing is copied between them.

The PCs reach each other through [Tailscale](https://tailscale.com/), signed in with the same account. To see PC B's rooms on PC A:

1. On PC B, open **Settings → General**, turn on **Let phones and other PCs connect**, and choose **Pair a phone or PC**.
2. On PC A, open **Settings → General → Other PCs**, enter the address and code that PC B shows, and choose **Add PC**.

To see PC A's rooms on PC B as well, pair the other way round. With three PCs, pair each one with the other two.

**Other PCs** lists each PC with **Connected**, **Connecting…** or why it can't be reached. A PC that is off, asleep or off Tailscale shows as unreachable in the sidebar and in its open room, and the app keeps trying to connect again. If the other PC removes this one, it shows as no longer paired: remove it and pair again. **Remove** also unpairs this PC on the other one when it can be reached. The key for each PC is kept encrypted with the system's secure storage.

## Connecting Claude by API

With an API key, **default** and **sonnet** use Claude Sonnet 5.5, **opus** uses Claude Opus 5.5, **haiku** uses Claude Haiku 5.5 and **fable** uses Claude Fable 5.2. You can also type a full model ID. Saved settings that name a retired model suggested by an earlier version move to the current model in the same family. The local CLI keeps its own meaning for these names.

## Connecting Gemini by API

With an API key, **default** uses Gemini 3.8 Flash. Google retired Gemini 2.5 Pro and 2.5 Flash on 1 December 2026. If you chose one of them, the app uses the model Google replaced it with, Gemini 3.8 Flash or Gemini 3.5 Flash-Lite. The effort menu offers the levels the model has, which go up to High on Gemini 3.8 Flash. A saved Extra high or Max runs at the highest level the model offers. The local CLI keeps its own default model.

## Commands

Agents ask before the app runs a command for them. The full command appears above the message box with the folder it runs in. Choose **Run command** or **Decline**. Text-direction marks and other hidden characters are shown as codes. **Run all without asking** runs the command and every later one without asking, including ones that delete or publish. In a room, it stays on until you choose **Commands run without asking · Ask again** below the message box. In a workstream, it sets the autonomy to **Full access**; change it beside the message box. The run waits until you answer, and a room that needs an answer is marked in the sidebar. A declined command is not run, and the agent is told to continue without it. **Stop** cancels the request.

An approved command runs with your user account and can reach files outside the project. Commands you type in Terminal, and the test command you set there, run without this question. Agents connected through a local CLI have read-only access for their own built-in tools. Codex may still run read-only commands, such as searches, inside its own sandbox without asking here.

## Changes and testing

**Read only** blocks file edits, reversions, memory exports and command execution through the app. Locking the room stops its current work. In writable rooms, commands you approve can change project files. Keep project backups or use version control.

- Agents can edit part of a file, create a file, rename or move one, and delete one. A card shows the kind of change and the lines added and removed. When a message has several, **Apply all** applies them together. If an agent changes the same file again before you answer, the card is updated instead of adding another. You can revert an applied change until the file changes again. Agents can only edit plain text files.
- **Changes**, in the panel on the right, lists proposed changes. Auto-apply is off by default. When enabled, it requires an explicit approval from a separate reviewer, and deleting a file still waits for you. If a file changed, refresh the diff and check it carefully. Refresh combines the change with the current file when they don’t overlap. When they do, it compares the two versions and may show removal of newer edits. Ask for a new edit to preserve those changes.
- **Terminal** there sets the test command and enables optional Pipeline verification. Automatic tests require the proposed changes to be applied. For manually applied changes, use **Test** next to a change. The app checks the file contents before and after testing. A result describes that check at that time.
- **Costs** there shows estimated API spend. A cap of zero disables that limit. Paid calls reserve an estimated allowance before dispatch. Estimates use a local table of each provider's listed prices. For OpenRouter, the app reads the current price list before a request and records the charge OpenRouter reports. A model without a listed price is counted at a high rate, so a cap may stop a run early. **Settings** shows the price used for an API model. Estimates may differ from invoices, particularly for interrupted requests. CLI and local Ollama usage count as zero in this view. The Rust app also counts tokens and cache use, shows what plan work would cost through an API, and has token limits for CLI agents. See [its page](../rust/README.md#tokens-costs-and-compaction).

## History and recovery

Use **Room actions → Save checkpoint** to capture the conversation, memory and proposals. The archive icon beside **Rooms** restores a checkpoint as a separate room. Archiving a room also makes it available for restoration. These operations leave project files unchanged.

On first launch, valid legacy `rooms.json` data is imported into `rooms-v2` under Electron's user data directory. The original file is retained. Each active room has a previous-version backup. If a room can't be read, the others still open and the app offers **Restore backup**. The restored version may miss the latest changes. If the backup is damaged too, the room is set aside. Damaged files are renamed and kept in the same folder, never deleted. If the original legacy file is unreadable, restore a valid copy of that file and retry. Older proposals without a saved workspace need to be proposed again.

## Verification

In `rust/`, run `cargo test --workspace` for the native app. The tests use stand-ins for the agents and for GitHub, and made-up rooms. They do not require provider accounts. In `mobile/`, run `flutter test` for the phone app.

For the older Electron app, run `npm run check` to run both TypeScript checks, Vitest, the production build and the desktop checks. For a quick development pass run `npm test`. To test just the interface, build first and run `npm run test:desktop`. Add part names to run only those, as in `npx electron tests/desktop.cjs composer`. The parts are `core`, `approval`, `composer`, `changes`, `workstream`, `team`, `convert`, `attachments`, `agents`, `plan` and `phone`. The `team` part runs real Git on a temporary repository and never pushes. The `agents` part runs the app's account reader and session importer against fixed CLI output and synthetic sessions in a temporary folder. The `plan` part sends scripted plan updates through a real run and checks the Plan card live, after a reload, after **Stop** and in Council. The `phone` part turns on phone access in **Settings → General**, pairs a phone over local HTTP with the code shown, removes it and turns access off again.

The desktop checks use a temporary Electron profile, simulated providers, the real preload and IPC handlers, a disposable project and a local echo command. They do not require provider accounts. Set `ROOM_SNAPSHOTS` to an existing output directory to save PNG previews during that run.

An optional live Gemini check is separate from `npm run check`. With Antigravity configured, run `npm run test:gemini -- --sample-only` to test Gemini 4 Neon High. This uses your account quota. The test creates a temporary folder containing one sample file and asks Gemini to read a random code from it. It checks the answer locally and removes the sample.
