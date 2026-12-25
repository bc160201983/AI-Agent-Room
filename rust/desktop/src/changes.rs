//! Proposed file changes, in the conversation and in the side panel. Mirrors `InlineDiffCard` and `ChangesTab`.

use crate::format::{capitalized, date_time};
use crate::glyphs as glyph;
use crate::icons::{icon, mark};
use crate::menu::small;
use crate::theme::*;
use crate::window::{RoomWindow, mono, pressable, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::*;
use agent_room_core::model::*;
use agent_room_engine::Engine;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

const LINE_HEIGHT: f32 = 22.0;

/// The colours of a line: its edge, its background and its text.
fn line_colors(line: &str) -> (Hsla, Hsla, u32) {
    if line.starts_with('+') && !line.starts_with("+++") {
        (c(LIVE), rgba(0x4fd6a117).into(), 0xc4f3df)
    } else if line.starts_with('-') && !line.starts_with("---") {
        (c(BAD), rgba(0xf0837714).into(), 0xf3bcb5)
    } else {
        (transparent_black(), transparent_black(), if line.starts_with("@@") { FAINT } else { SOFT })
    }
}

/// The app's own words when the change can't be used in the open folder, or waits for an answer.
fn note(room: &Room, change: &DiffProposal) -> Option<(String, bool)> {
    match change.status {
        ProposalStatus::Pending => {
            let issue = proposal_folder_issue(room.workspace_path.as_deref(), change);
            let asks = issue.is_some() || !suggested(change);
            Some((issue.or(change.review_note.clone()).unwrap_or_else(|| "Pending approval".into()), asks))
        }
        ProposalStatus::Withdrawn => Some(("The agent undid this change before you answered.".into(), false)),
        ProposalStatus::Applied => Some((format!("Verification · {}", checked(change)), false)),
        _ => None,
    }
}

/// One of the answers of a Council, which are there to compare. Its colour and button stay quiet.
fn suggested(change: &DiffProposal) -> bool {
    change.review_note.as_deref() == Some(COUNCIL_NOTE)
}

fn checked(change: &DiffProposal) -> &str {
    change.verification.as_ref().map_or("untested", |v| v.status.as_str())
}

fn status_color(status: &ProposalStatus) -> u32 {
    match status {
        ProposalStatus::Applied => LIVE,
        ProposalStatus::Pending => ASK,
        _ => MUTED,
    }
}

fn size(change: &DiffProposal, cx: &App) -> Div {
    let (added, removed) = change_size(change);
    div()
        .flex()
        .flex_none()
        .gap(px(7.))
        .font_family(mono(cx)).font_weight(CODE)
        .text_size(px(12.5))
        .when(added > 0, |this| this.child(div().text_color(c(LIVE)).child(format!("+{added}"))))
        .when(removed > 0, |this| this.child(div().text_color(c(BAD)).child(format!("−{removed}"))))
}

/// The line with the most letters. This runs for every picture on the screen, so only lines that could be it are counted.
fn longest(lines: &[SharedString]) -> Option<usize> {
    let mut best = None;
    let mut most = 0;
    for (at, line) in lines.iter().enumerate() {
        // A letter takes at least one byte.
        if best.is_none() || line.len() > most {
            let count = line.chars().count();
            if best.is_none() || count > most {
                (best, most) = (Some(at), count);
            }
        }
    }
    best
}

/// The coloured lines of a diff. Only the ones in view are drawn.
pub fn diff_lines(id: String, lines: Rc<Vec<SharedString>>, height: f32, cx: &App) -> Div {
    let longest = longest(&lines);
    let shown = (lines.len() as f32 * LINE_HEIGHT).min(height);
    div().py(px(9.)).bg(c(CANVAS)).font_family(mono(cx)).font_weight(CODE).text_size(px(13.)).line_height(px(LINE_HEIGHT)).child(
        uniform_list(SharedString::from(id), lines.len(), move |range, _, _| {
            range
                .map(|at| {
                    let (edge, back, text) = line_colors(&lines[at]);
                    div().h(px(LINE_HEIGHT)).min_w_full().pl(px(12.)).pr(px(14.)).border_l_2().border_color(edge).bg(back).text_color(c(text)).whitespace_nowrap().child(lines[at].clone())
                })
                .collect::<Vec<_>>()
        })
        .with_width_from_item(longest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .h(px(shown)),
    )
}

impl RoomWindow {
    /// What can be done with a change: apply it, turn it down, compare it again, test it or take it back.
    fn change_buttons(&self, room: &Room, change: &DiffProposal, place: &str, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        type Act = fn(&Engine, &str, &str) -> agent_room_engine::Outcome<()>;
        if self.remote.is_some() {
            return vec![];
        }
        let issue = proposal_folder_issue(room.workspace_path.as_deref(), change);
        let locked = room.read_only_workspace.then(|| "The project is read only.".to_owned());
        let id = change.id.clone();
        let make = |label: String, primary: bool, said: &'static str, blocked: Option<String>, about: &'static str, act: Act| {
            let look = small(SharedString::from(format!("{place}-{said}-{id}")), label.clone(), primary).child(label);
            let id = id.clone();
            match blocked {
                Some(why) => look.opacity(0.45).cursor_default().tooltip(tip(why)),
                None => look.tooltip(tip(about)).on_click(cx.listener(move |this, _, window, cx| this.with_changes(vec![id.clone()], said, act, window, cx))),
            }
        };
        let blocked = issue.clone().or(locked);
        match change.status {
            ProposalStatus::Pending => vec![
                make(if change_kind(change) == ChangeKind::Delete { "Delete file" } else { "Apply" }.into(), !suggested(change), "Change applied", blocked, "Writes this change to your project. You can take it back later.", Engine::apply_change),
                make("Reject".into(), false, "Change rejected", None, "Leaves your files as they are, and tells the agents not to try the same again.", Engine::reject_change),
                make("Refresh diff".into(), false, "Diff refreshed. Review the new comparison.", issue, "Compares the change with the file as it is now.", Engine::refresh_change),
            ],
            ProposalStatus::Applied => {
                let command = room.test_command.trim().to_owned();
                let test = small(SharedString::from(format!("{place}-verify-{id}")), "Test", false).child("Test");
                let busy = self.live.busy(&room.id).then(|| "Available when the agents finish".to_owned()).or(blocked.clone()).or(command.is_empty().then(|| "This room has no test command.".into()));
                let (room_id, change_id) = (room.id.clone(), id.clone());
                let test = match busy {
                    Some(why) => test.opacity(0.45).cursor_default().tooltip(tip(why)),
                    None => test.tooltip(tip(format!("Runs {command} in the project"))).on_click(cx.listener(move |this, _, window, cx| {
                        let (room, change) = (room_id.clone(), change_id.clone());
                        this.start(&room.clone(), window, cx, move |engine| engine.verify(&room, &change), |_, _, _| {});
                    })),
                };
                vec![test, make("Revert".into(), false, "Change reverted", blocked, "Puts this file back as it was before the change.", Engine::revert_change)]
            }
            _ => vec![],
        }
    }

    /// A diff with a coloured edge on each added and removed line.
    fn diff(&mut self, id: String, change: &DiffProposal, height: f32, cx: &App) -> Div {
        let lines = self.diffs.entry(change.id.clone()).or_insert_with(|| Rc::new(readable_diff(change).split('\n').map(|line| SharedString::from(line.replace('\t', "    "))).collect())).clone();
        diff_lines(id, lines, height, cx)
    }

    /// `named` says which agent made the change, when the reply around it doesn't.
    pub fn render_change(&mut self, room: &Room, change: &DiffProposal, named: bool, compact: bool, cx: &mut Context<Self>) -> Div {
        let key = format!("change:{}", change.id);
        let open = self.flipped(&key) == compact;
        let (glyph, kind) = match change_kind(change) {
            ChangeKind::Create => (glyph::FILE_PLUS_2, Some(("New file", MUTED))),
            ChangeKind::Edit => (glyph::FILE_PEN_LINE, None),
            ChangeKind::Delete => (glyph::FILE_X_2, Some(("Delete", BAD))),
            ChangeKind::Rename => (glyph::FOLDER_INPUT, Some(("Rename", MUTED))),
        };
        let applied = change.status == ProposalStatus::Applied;
        let color = status_color(&change.status);
        let line = |asks: bool| div().px(px(13.)).py(px(7.)).border_t_1().border_color(c(EDGE)).text_size(px(13.)).line_height(px(19.5)).text_color(c(if asks { ASKS } else { MUTED }));
        let label = if open { "Hide diff" } else { "Show diff" };
        let buttons = self.change_buttons(room, change, "card", cx);
        let mut card = div().border_1().border_color(c(EDGE)).rounded(px(10.)).bg(c(CARD)).overflow_hidden().text_size(px(13.5)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(9.))
                .min_h(px(40.))
                .py(px(4.))
                .pl(px(13.))
                .pr(px(7.))
                // In a narrow room the buttons go under the name.
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w(px(150.))
                        .min_h(px(30.))
                        .items_center()
                        .gap(px(9.))
                        .child(icon(glyph, 16.0, MUTED).flex_none())
                        .when(named, |this| this.child(div().flex().flex_none().items_center().gap(px(6.)).text_color(c(SOFT)).child(mark(&change.proposed_by, 15.0)).child(short_label(&change.proposed_by).to_owned())))
                        .when_some(kind, |this, (text, color)| this.child(div().flex_none().text_color(c(color)).child(text)))
                        .child(div().min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(px(13.)).child(change_label(change).to_string()))
                        .child(size(change, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(9.))
                        .child(div().flex().flex_none().items_center().gap(px(5.)).text_size(px(13.)).text_color(c(color)).when(applied, |this| this.child(icon(glyph::CHECK, 14.0, LIVE))).child(capitalized(change.status.as_str())))
                        .child(
                            pressable(SharedString::from(key.clone()), label).aria_expanded(open).flex_none().px(px(10.)).py(px(4.)).rounded(px(7.)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(c(SOFT)).hover(|s| s.bg(c(HOVER)).text_color(c(TEXT))).on_click(self.flip(key.clone(), cx)).child(label),
                        )
                        .children(buttons),
                ),
        );
        let there = self.away().filter(|_| change.status == ProposalStatus::Pending).map(|pc| (format!("Apply or reject it on {pc}."), true));
        if let Some((text, asks)) = there.or_else(|| note(room, change)) {
            card = card.child(line(asks).child(text));
        }
        if let Some(review) = &change.review {
            let approved = review.verdict == Verdict::Approved;
            card = card.child(
                line(!approved).flex().items_start().gap(px(12.)).child(icon(if approved { glyph::SHIELD_CHECK } else { glyph::SHIELD_ALERT }, 16.0, if approved { LIVE } else { ASK }).mt(px(2.))).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(format!("Auto-review by {} ({})", short_label(&review.reviewer_provider), review.verdict.as_str().replacen('_', " ", 1))))
                        .child(div().text_color(c(SOFT)).child(review.comments.clone())),
                ),
            );
        }
        if open {
            card = card.child(div().border_t_1().border_color(c(EDGE)).child(self.diff(format!("diff-{key}"), change, 282.0, cx)));
        }
        card
    }

    pub fn render_changes_panel(&mut self, room: &Room, cx: &mut Context<Self>) -> Div {
        if room.diff_proposals.is_empty() {
            let locked = if room.read_only_workspace { " The project is read only now, so nothing can be changed." } else { "" };
            return div()
                .px(px(16.))
                .py(px(16.))
                .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child("No file edits yet"))
                .child(div().mt(px(6.)).text_size(px(13.5)).line_height(px(20.)).text_color(c(MUTED)).child(format!("When an agent changes a file or suggests a change, every line shows here. You can test it, or take it back.{locked}")));
        }
        let last = room.diff_proposals.len() - 1;
        let rows: Vec<_> = room.diff_proposals.iter().enumerate().map(|(at, change)| self.change_row(room, change, at == 0, at == last, cx)).collect();
        div().text_size(px(13.5)).children(rows)
    }

    fn change_row(&mut self, room: &Room, change: &DiffProposal, first: bool, last: bool, cx: &mut Context<Self>) -> Div {
        let key = format!("panel:{}", change.id);
        let open = self.flipped(&key);
        let applied = change.status == ProposalStatus::Applied;
        let check = change.verification.as_ref().filter(|_| applied);
        let says = |color: u32, text: String| div().text_color(c(color)).line_height(px(20.)).child(text);
        let label = change_label(change).to_string();
        let buttons = self.change_buttons(room, change, "panel", cx);
        div()
            .pt(px(if first { 0. } else { 14. }))
            .pb(px(14.))
            .when(!last, |this| this.border_b_1().border_color(c(LINE)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .mb(px(4.))
                    .child(div().id(SharedString::from(format!("name-{key}"))).min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(px(13.)).tooltip(tip(label.clone())).child(label))
                    .child(size(change, cx))
                    .child(div().flex_1())
                    .child(div().flex_none().text_size(px(13.)).text_color(c(status_color(&change.status))).child(capitalized(change.status.as_str()))),
            )
            .child(says(MUTED, format!("{}: {}", short_label(&change.proposed_by), change.explanation)))
            .children(if applied { Some(says(MUTED, format!("Verification · {}", checked(change)))) } else { change.review_note.clone().map(|note| says(MUTED, note)) })
            .children(check.and_then(|v| v.reason.clone()).map(|reason| says(ASKS, reason)))
            .children(check.and_then(|v| Some(format!("Last check · {} · {}", v.command.as_ref()?, date_time(*v.timestamp)))).map(|text| says(MUTED, text)))
            .children(proposal_folder_issue(room.workspace_path.as_deref(), change).map(|issue| says(ASKS, issue)))
            .child(
                pressable(SharedString::from(key.clone()), "View diff").aria_expanded(open).flex().items_center().gap(px(6.)).mt(px(4.)).text_color(c(SOFT)).hover(|s| s.text_color(c(TEXT))).on_click(self.flip(key.clone(), cx)).child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 13.0, FAINT)).child("View diff"),
            )
            .children((!buttons.is_empty()).then(|| div().flex().flex_wrap().gap(px(6.)).mt(px(9.)).children(buttons)))
            .when(open, |this| this.child(div().mt(px(8.)).border_1().border_color(c(EDGE)).rounded(px(8.)).overflow_hidden().child(self.diff(format!("diff-{key}"), change, 242.0, cx))))
    }
}

/// What a panel says when it has nothing to show.
pub fn empty(text: String) -> Div {
    div().px(px(16.)).py(px(26.)).text_center().line_height(px(22.)).text_color(c(MUTED)).child(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn colours_only_changed_lines() {
        let text = |line| line_colors(line).2;
        assert_eq!(["+a", "+++ b", "-a", "--- b", "@@ -1 +1 @@", " a", ""].map(text), [0xc4f3df, SOFT, 0xf3bcb5, SOFT, FAINT, SOFT, SOFT]);
    }

    #[test]
    fn says_what_a_change_is_waiting_for() {
        let room = Room { workspace_path: Some("C:\\p".into()), ..Default::default() };
        let mut change = DiffProposal { workspace_root: Some("C:\\p".into()), ..Default::default() };
        assert_eq!(note(&room, &change), Some(("Pending approval".into(), true)));
        change.review_note = Some("Check it".into());
        assert_eq!(note(&room, &change), Some(("Check it".into(), true)));
        // Three amber cards under a Council would all ask for the user at once.
        change.review_note = Some(COUNCIL_NOTE.into());
        assert_eq!(note(&room, &change), Some((COUNCIL_NOTE.into(), false)));
        change.workspace_root = Some("C:\\q".into());
        assert!(note(&room, &change).unwrap().0.starts_with("Reopen the original folder"));
        change.status = ProposalStatus::Applied;
        assert_eq!(note(&room, &change), Some(("Verification · untested".into(), false)));
        change.status = ProposalStatus::Rejected;
        assert_eq!(note(&room, &change), None);
    }

    #[test]
    fn finds_the_widest_line() {
        let lines: Vec<SharedString> = ["ab", "ααα", "abcd", "äöüß", ""].map(SharedString::from).to_vec();
        assert_eq!(longest(&lines), Some(2));
        assert_eq!(longest(&[]), None);
    }
}
