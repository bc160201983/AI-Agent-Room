import { Archive, GitBranch, Workflow, MessageCircleQuestion, MessageSquareText, Users, Crown, FolderOpen, Settings2, X, Gauge, Command, ListTodo } from 'lucide-react';

const guide = [
  { icon: Settings2, title: 'Connect an agent', body: 'Open Settings, choose an installed CLI or an API, then test the connection. Save to keep your changes. A green dot means configuration was detected. An account may still need sign-in.' },
  { icon: Gauge, title: 'Manage agents', body: 'Settings → Manage agents shows each agent’s signed-in account and plan limits, as its CLI reports them, with the share used and when each limit resets. Choose which models appear in pickers, check health, see what the app can do with each agent, import past Claude Code or Codex sessions, and update a CLI after confirming the exact command.' },
  { icon: FolderOpen, title: 'Give the team context', body: 'Open a project to give all active agents a map of its files. They can search and read across folders. Use + in the message box, type @ and a file name, drop files into chat or paste a screenshot. Your providers receive the files you attach and any project files they request.' },
  { icon: Crown, title: 'Lead', body: 'Choose one agent to start. It can consult others and hand off the task. Start your message with @claude or another configured agent name to choose the lead for one turn.' },
  { icon: Users, title: 'Council', body: 'Compare live answers or use Focus to read one in full. The judge combines the responses. Expand searches in Activity to see matching files and line numbers. Council edits wait for your approval.' },
  { icon: GitBranch, title: 'Pipeline', body: 'The agents plan, implement and review in order. Open Inspector to see proposed changes. Use Verify on an applied change to run the saved test command. You can also enable automatic checks in Terminal.' },
  { icon: ListTodo, title: 'Follow the plan', body: 'When Claude Code or Codex keeps a to-do list, a Plan card above Activity shows its steps and ticks them off as the agent works. In Council, each agent has its own card. Codex reports only which steps are done. The sidebar shows what each working agent is doing, under its room, even while you are in another room.' },
  { icon: Workflow, title: 'Workstreams', body: 'For bigger jobs, choose + beside Workstreams and describe the goal. An orchestrator plans the tasks, gives them to the agents you allow and checks each result. In a Git repository, up to 4 agents can work at once, each in its own copy, and a check you choose decides whether each task’s work goes in. You can also put the work on a new local or GitHub branch. The sidebar shows which agent is on which task. To keep a room’s conversation, choose Turn into workstream in Room actions. Follow along in Tasks as a list, a board or insights. Stop at any time and choose Continue to carry on with the remaining tasks. A task that was stopped partway goes first, and its agent continues from its earlier report. Send now reaches the orchestrator too, so you can ask it to stop and save. To swap the orchestrator or the agents, also while it works, choose the Orchestrator button beside the message box, or ask in the chat, for example “use Claude for the tasks”. The change applies from the next step.' },
  { icon: MessageCircleQuestion, title: 'Side chat', body: 'Ask a quick question beside the main chat, in Inspector or by starting a message with /btw. In a workstream it is a direct line to the orchestrator: it answers questions there, and passes instructions such as “skip task 7” to the orchestrator running the work, which acts on them at its next step. If the work isn’t running, an instruction starts it. In a room the lead answers, and nothing you ask there changes the work.' },
  { icon: Command, title: 'Find your way', body: 'Press Ctrl + K to search rooms, actions and project files, and Ctrl + / for every shortcut. Ctrl + F finds text in the chat. Fork a room from any reply to try another direction. The bell lists approvals, finished work and failures, and can show desktop alerts while you are away.' },
  { icon: MessageSquareText, title: 'Use the message box', body: 'Press Enter to send and Shift + Enter for a new line. Type / for commands, or press Up in an empty box to reuse an earlier message. You can keep writing while agents work. Your messages wait and send in order, and are kept if the app closes. Send now passes one to the working agent before its next step, without stopping it. Esc stops the agents and pauses waiting messages until you choose Resume.' },
  { icon: Archive, title: 'Keep a checkpoint', body: 'Open Room actions (•••) and save a checkpoint. Restore it from the archive beside Rooms to continue in a separate room. Checkpoints preserve conversation and memory. Use version control for your project files.' },
];

export function HelpModal({isOpen, onClose}: {isOpen: boolean; onClose: () => void}) {
  if (!isOpen) return null;
  return <div className="overlay" onMouseDown={e => {if (e.target === e.currentTarget) onClose();}}>
    <section className="guide" role="dialog" aria-modal="true" tabIndex={-1} aria-label="Quick guide">
      <header><h2>Quick guide</h2><button autoFocus className="icon-button" aria-label="Close guide" onClick={onClose}><X size={18}/></button></header>
      {guide.map(({icon: Icon, title, body}) => <article key={title}>
        <Icon size={18}/><div><h3>{title}</h3><p>{body}</p></div>
      </article>)}
      <aside>
        <b>Approve each command</b>
        <p>When an agent wants to run a command, the full text appears above the message box. Choose Run command or Decline. Approved commands run with your user account and can reach files outside the project, so read them first.</p>
        <b>Choose how much a workstream does alone</b>
        <p>In rooms, agents ask before every command unless you choose Run all without asking. Then they run every command until you choose Ask again below the message box. In a workstream, edits are written straight away and you choose the autonomy. Low asks before every command and before deleting a file. Medium also deletes files and runs your tests and builds. High also runs most other commands, and asks before ones that look like they delete, publish or reach outside the project. Full access runs every command. The app judges a command by its text, so it can miss a harmful one. Use High and Full access only with a project you have backed up.</p>
        <b>Review changes before applying them</b>
        <p>Open Inspector → Changes to see the diff. If the file changed, refresh the comparison and check which lines would be replaced. Read only blocks applying and reverting edits, exporting memory and running commands through the app.</p>
        <p>Costs are estimates based on each provider’s listed prices. CLI subscription charges and calls without usage data may differ from the estimate.</p>
      </aside>
      <footer><span><kbd>Enter</kbd> Send</span><span><kbd>Shift</kbd> + <kbd>Enter</kbd> New line</span><span><kbd>Ctrl</kbd> + <kbd>N</kbd> New room</span><span><kbd>Ctrl</kbd> + <kbd>K</kbd> Search</span><span><kbd>Esc</kbd> Close or stop</span></footer>
    </section>
  </div>;
}
