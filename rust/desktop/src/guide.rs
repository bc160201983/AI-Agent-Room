//! What the app can do, in a few words each. Mirrors `src/components/HelpModal.tsx`.

use crate::archive::dialog;
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon};
use crate::theme::*;
use crate::window::RoomWindow;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::*;

#[rustfmt::skip]
static GUIDE: [(Glyph, &str, &str); 12] = [
    (glyph::SETTINGS_2, "Connect an agent", "Open Settings, choose an installed CLI or an API, then test the connection. Save to keep your changes. A green dot means configuration was detected. An account may still need sign-in."),
    (glyph::GAUGE, "Manage agents", "Settings → Manage agents shows each agent’s signed-in account and plan limits, as its CLI reports them, with the share used and when each limit resets. Choose which models appear in pickers, check health, see what the app can do with each agent, import past Claude Code or Codex sessions, and update a CLI after confirming the exact command."),
    (glyph::FOLDER_OPEN, "Give the team context", "Open a project to give all active agents a map of its files. They can search and read across folders. Use + in the message box, type @ and a file name, drop files into chat or paste a screenshot. Your providers receive the files you attach and any project files they request."),
    (glyph::CROWN, "Lead", "Choose one agent to start. It can consult others and hand off the task. Start your message with @claude or another configured agent name to choose the lead for one turn."),
    (glyph::USERS, "Council", "Compare live answers or use Focus to read one in full. The judge combines the responses. Expand searches in Activity to see matching files and line numbers. Council edits wait for your approval."),
    (glyph::GIT_BRANCH, "Pipeline", "The agents plan, implement and review in order. Open Changes in the side panel to see what they propose. Use Test on an applied change to run the saved test command. You can also enable automatic checks in Terminal."),
    (glyph::LIST_TODO, "Follow the plan", "When Claude Code or Codex keeps a to-do list, a Plan card above Activity shows its steps and ticks them off as the agent works. In Council, each agent has its own card. Codex reports only which steps are done. The sidebar shows what each working agent is doing, under its room, even while you are in another room."),
    (glyph::WORKFLOW, "Workstreams", "For bigger jobs, choose + beside Workstreams and describe the goal. An orchestrator plans the tasks, gives them to the agents you allow and checks each result. It lets up to 4 agents work at once when tasks don’t need each other, each in its own copy. That needs Git on this PC, but no GitHub, and the form has a button that sets it up. If you like, a check you choose decides whether each task’s work goes in. You can also put the work on a new local or GitHub branch. The sidebar shows which agent is on which task. To keep a room’s conversation, choose Turn into workstream in Room actions. Switch on Read only in the form when agents should only look at the project and not change it. Follow along in Tasks as a list, a board or insights. Stop at any time and choose Continue to carry on with the remaining tasks. A task that was stopped partway goes first, and its agent continues from its earlier report. Send now reaches the orchestrator too, so you can ask it to stop and save. To swap the orchestrator or the agents, also while it works, choose the Orchestrator button beside the message box, or ask in the chat, for example “use Claude for the tasks”. The change applies from the next step."),
    (glyph::MESSAGE_CIRCLE_QUESTION, "Side chat", "Ask a quick question beside the main chat, in the side panel or by starting a message with /btw. Where an orchestrator runs the work, you talk to that orchestrator itself: it knows all of the work, remembers what you say there, and acts on instructions such as “skip task 7” at its next step. If the work isn’t running, an instruction starts it. In other rooms the lead answers, and nothing you ask there changes the work."),
    (glyph::COMMAND, "Find your way", "Press Ctrl + K to search rooms, actions and project files, and Ctrl + / for every shortcut. Ctrl + F finds text in the chat. Fork a room from any reply to try another direction. The bell lists approvals, finished work and failures, and can show desktop alerts while you are away."),
    (glyph::MESSAGE_SQUARE_TEXT, "Use the message box", "Press Enter to send and Shift + Enter for a new line. Type / for commands, or press Up in an empty box to reuse an earlier message. You can keep writing while agents work. Your messages wait and send in order, and are kept if the app closes. Send now passes one to the working agent before its next step, without stopping it. Esc stops the agents and pauses waiting messages until you choose Resume."),
    (glyph::ARCHIVE, "Keep a checkpoint", "Open Room actions (•••) and save a checkpoint. Restore it from the archive beside Rooms to continue in a separate room. Checkpoints preserve conversation and memory. Use version control for your project files."),
];

#[rustfmt::skip]
static NOTES: [(&str, &str); 3] = [
    ("Approve each command", "When an agent wants to run a command, the full text appears above the message box. Choose Run command or Decline. Approved commands run with your user account and can reach files outside the project, so read them first."),
    ("Choose how much a workstream does alone", "In rooms, agents ask before every command unless you choose Run all without asking. Then they run every command until you choose Ask again below the message box. In a workstream, edits are written straight away and you choose the autonomy. Low asks before every command and before deleting a file. Medium also deletes files and runs your tests and builds. High also runs most other commands, and asks before ones that look like they delete, publish or reach outside the project. Full access runs every command. The app judges a command by its text, so it can miss a harmful one. Use High and Full access only with a project you have backed up."),
    ("Review changes before applying them", "Open Changes in the side panel to see each changed line. If the file changed, refresh the comparison and check which lines would be replaced. Read only blocks applying and reverting edits, exporting memory and running commands through the app."),
];

const COSTS: &str = "Costs are estimates based on each provider’s listed prices. CLI subscription charges and calls without usage data may differ from the estimate.";

fn text(words: impl Into<SharedString>) -> Div {
    div().mt(px(2.)).text_size(BASE).line_height(px(20.)).text_color(c(MUTED)).child(words.into())
}

impl RoomWindow {
    pub fn render_guide(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let title = |words: &'static str| div().font_weight(FontWeight::MEDIUM).child(words);
        let articles = GUIDE.iter().map(|(glyph, name, body)| {
            div().flex().gap(px(12.)).py(px(12.)).border_b_1().border_color(c(LINE)).child(icon(*glyph, 16.0, MUTED).mt(px(2.))).child(div().flex_1().min_w_0().child(title(name)).child(text(crate::here(body))))
        });
        let keys = [("Enter", "Send"), ("Shift + Enter", "New line"), ("Ctrl + N", "New room"), ("Ctrl + K", "Search"), ("Esc", "Close or stop")];
        let keys = keys.map(|(keys, does)| div().flex().items_center().gap(px(6.)).child(key(crate::here(keys))).child(does));
        dialog(660., "Quick guide", cx)
            .px(px(24.))
            .child(
                div().id("guide-text").max_h(window.viewport_size().height * 0.87 - px(100.)).overflow_y_scrollbar().child(
                    div()
                        .pr(px(12.))
                        .children(articles)
                        .children(NOTES.iter().map(|(name, body)| div().mt(px(16.)).child(title(name)).child(text(*body))))
                        .child(text(COSTS).mt(px(12.)))
                        .child(div().flex().flex_wrap().justify_between().gap(px(8.)).mt(px(16.)).text_size(SMALL).text_color(c(MUTED)).children(keys)),
                ),
            )
            .into_any_element()
    }
}

/// A key's name, with an edge like a key.
pub fn key(name: impl Into<SharedString>) -> Div {
    div().flex_none().px(px(6.)).py(px(1.)).border_1().border_color(c(EDGE_STRONG)).rounded(R_SIGN).text_size(SMALL).line_height(px(16.)).text_color(c(SOFT)).whitespace_nowrap().child(name.into())
}
