//! Everything in the settings that isn't about agents. Mirrors `src/components/GeneralSettings.tsx`.

use crate::format::{clock, date_time, plural};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, logo, spinner};
use crate::manage::meter;
use crate::menu::{button, switch, tick};
use crate::settings::{group, link, setting, words};
use crate::setup::well;
use crate::theme::*;
use crate::window::{RoomWindow, mono, named, pressable, tip};
use agent_room_agents::release::{AppUpdate, RELEASES, Step};
use agent_room_core::model::NotificationKind;
use agent_room_core::rooms::now_ms;
use agent_room_engine::Outcome;
use agent_room_engine::editors::{Editor, find_editors};
use agent_room_engine::pcs::{Pc, PcState};
use agent_room_engine::phones::{Access, Code, Phones};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

/// The parts of General, in the order they are shown.
pub const PARTS: &[&str] = if crate::tray::HERE {
    &["About and updates", "Appearance", "Background", "Notifications", "Editor", "Phone and other PCs", "Other PCs"]
} else {
    &["About and updates", "Appearance", "Notifications", "Editor", "Phone and other PCs", "Other PCs"]
};

const KINDS: [(NotificationKind, &str, &str); 4] = [
    (NotificationKind::Approval, "Approvals", "An agent wants to run a command."),
    (NotificationKind::Finished, "Finished work", "Agents replied in a room you are not looking at."),
    (NotificationKind::Failed, "Errors", "A room stopped with an error."),
    (NotificationKind::Update, "Updates", "A newer AI Agent Room or agent CLI is available, or an update finished."),
];

pub struct General {
    /// Missing while the app looks for them.
    editors: Option<Vec<Editor>>,
    /// Why something with the devices that connect here didn't work.
    access_problem: Option<String>,
    /// Where another PC is, and the code it shows.
    address: Entity<InputState>,
    code: Entity<InputState>,
    pairing: bool,
    pcs_problem: Option<String>,
}

impl General {
    pub fn new(window: &mut Window, cx: &mut Context<RoomWindow>) -> Self {
        let mut field = |hint: &'static str| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            cx.subscribe_in(&state, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add_pc(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            state
        };
        let (address, code) = (field("100.101.102.103:47821"), field("ABCD-EFGH"));
        General { editors: None, access_problem: None, address, code, pairing: false, pcs_problem: None }
    }
}

/// A row for a device or a PC, with a way to remove it.
fn device(glyph: Glyph, name: String, about: Div) -> Div {
    div().flex().items_center().gap(px(12.)).py(px(8.)).border_b_1().border_color(c(LINE)).child(icon(glyph, 16.0, MUTED)).child(div().flex_1().min_w_0().child(div().truncate().child(name)).child(about.text_size(BASE).line_height(px(19.))))
}

/// The code in two halves, as it is read out.
fn halves(code: &str) -> String {
    match code.split_at_checked(4) {
        Some((first, second)) => format!("{first}-{second}"),
        None => code.to_owned(),
    }
}

/// How the connection to another PC stands, and in which colour.
fn link_state(pc: &Pc) -> (String, u32) {
    let why = || pc.error.clone().unwrap_or_else(|| "Can’t reach it.".into());
    match pc.state {
        PcState::Online => (format!("{} · {}", plural(pc.rooms.len(), "room", "rooms"), pc.address), MUTED),
        PcState::Connecting => (format!("Connecting… · {}", pc.address), MUTED),
        PcState::Offline => (format!("{} Trying again. · {}", why(), pc.address), ASKS),
        PcState::Unpaired => (format!("{} · {}", why(), pc.address), PROBLEM),
    }
}

fn state(update: &AppUpdate) -> (String, u32) {
    let latest = update.latest.as_deref().unwrap_or_default();
    match &update.step {
        Step::Off => ("This copy runs from source, so it doesn’t update itself.".into(), MUTED),
        Step::Idle => ("Not checked yet.".into(), MUTED),
        Step::Checking => ("Checking for updates…".into(), MUTED),
        Step::Current => (format!("You have the latest version.{}", update.checked_at.map(|at| format!(" Checked at {}.", clock(at))).unwrap_or_default()), MUTED),
        Step::Available => (format!("Version {latest} is available. {}", if update.installs { "Nothing changes until you choose Update." } else { "Update opens its download page." }), LIVE),
        Step::Downloading(percent) => (format!("Downloading version {latest}… {percent}%"), MUTED),
        Step::Ready => (format!("Version {latest} is ready. Save your work, then restart to install it."), LIVE),
        Step::Failed(why) => (why.clone(), PROBLEM),
    }
}

impl RoomWindow {
    pub fn read_general(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.as_ref().is_some_and(|prefs| prefs.general.editors.is_none()) {
            self.work(window, cx, |_| Ok(find_editors()), |this, found, _, cx| this.pref(cx, |prefs| prefs.general.editors = Some(found)));
        }
        self.access = self.phones.as_ref().map(|phones| phones.status());
    }

    /// Does something about who may connect here. It works at once, without Save, because it starts or stops listening.
    fn with_phones(&mut self, window: &mut Window, cx: &mut Context<Self>, job: impl FnOnce(&Phones) -> Outcome<()> + Send + 'static) {
        let Some(phones) = self.phones.clone() else { return };
        let done = cx.background_executor().spawn(async move { (job(&phones), phones.status()) });
        cx.spawn_in(window, async move |this, cx| {
            let (done, status) = done.await;
            this.update_in(cx, |this, window, cx| {
                this.access = Some(status);
                this.pref(cx, |prefs| prefs.general.access_problem = done.err().map(|problem| problem.to_string()));
                this.count_down(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// While a pairing code shows, its minutes go down, and it goes away by itself.
    fn count_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.access.as_ref().is_none_or(|access| access.code.is_none()) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            this.update_in(cx, |this, window, cx| {
                if this.prefs.is_some() {
                    this.access = this.phones.as_ref().map(|phones| phones.status());
                    this.count_down(window, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Pairs with the PC whose address and code are written.
    fn add_pc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(general) = self.prefs.as_mut().map(|prefs| &mut prefs.general).filter(|general| !general.pairing) else { return };
        let text = |state: &Entity<InputState>| state.read(cx).value().trim().to_owned();
        let (address, code) = (text(&general.address), text(&general.code));
        if address.is_empty() || code.is_empty() {
            return;
        }
        (general.pairing, general.pcs_problem) = (true, None);
        self.with_pcs(window, cx, move |pcs| pcs.add(&address, &code), |this, added, window, cx| {
            let Some(general) = this.prefs.as_mut().map(|prefs| &mut prefs.general) else { return };
            general.pairing = false;
            match added {
                Ok(_) => for field in [&general.address, &general.code] {
                    field.update(cx, |state, cx| state.set_value("", window, cx));
                },
                Err(problem) => general.pcs_problem = Some(problem.to_string()),
            }
            cx.notify();
        });
        cx.notify();
    }

    pub fn general_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let background = crate::tray::HERE.then(|| self.background_settings(cx));
        [Some(self.about(cx)), Some(self.look_settings(cx)), background, Some(self.alert_settings(cx)), Some(self.editor_settings(cx)), Some(self.phone_settings(cx)), Some(self.pc_settings(cx))].into_iter().flatten().map(IntoElement::into_any_element).collect()
    }

    /// Light or dark. It shows at once, without Save, because nobody can judge it otherwise.
    fn look_settings(&self, cx: &Context<Self>) -> Div {
        let choices = Look::ALL.map(|(look, name, glyph)| {
            let on = self.look == look;
            pressable(name, name)
                .role(Role::RadioButton)
                .aria_selected(on)
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .h(px(28.))
                .px(px(8.))
                .rounded(R_SIGN)
                .text_color(c(if on { TEXT } else { MUTED }))
                .map(|this| if on { this.bg(c(RAISED)).border_1().border_color(c(EDGE_STRONG)).font_weight(FontWeight::MEDIUM) } else { this.hover(|s| s.text_color(c(TEXT))) })
                .on_click(cx.listener(move |this, _, window, cx| this.choose_look(look, window, cx)))
                .child(icon(glyph, 14.0, if on { FOCUS } else { MUTED }))
                .child(name)
        });
        group("Appearance").child(div().id("look").role(Role::RadioGroup).aria_label("Appearance").flex().gap(px(2.)).p(px(2.)).max_w(px(400.)).rounded(R_PART).bg(c(HOVER)).children(choices))
    }

    fn background_settings(&self, cx: &Context<Self>) -> Div {
        let Some(prefs) = &self.prefs else { return div() };
        let about = "Closing hides the window to an icon near the clock. Agents keep working, and your phone and other PCs stay connected. Click the icon to open the window, or right-click it to quit.";
        group("Background").child(self.toggle("stay-running", "Keep running when I close the window", about, prefs.draft.stays_running(), true, |s| s.run_in_background = Some(!s.stays_running()), cx))
    }

    fn about(&self, cx: &Context<Self>) -> Div {
        let Some(prefs) = &self.prefs else { return div() };
        let update = &self.update;
        let (line, color) = state(update);
        let act = |id: &'static str, label: &'static str, primary: bool| button(id, label, primary);
        let failed = matches!(update.step, Step::Failed(_));
        let known = failed && update.latest.is_some();
        let busy = matches!(update.step, Step::Downloading(_) | Step::Ready);
        let checking = update.step == Step::Checking;
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .when(!busy, |this| {
                this.child(act("check-app", "Check for updates", false).when(checking, |this| this.child(spinner(14.0, self.beat))).child("Check for updates").when(!checking, |this| {
                    this.on_click(cx.listener(|this, _, window, cx| {
                        this.with_updates(|app| app.check());
                        this.start_clock(window, cx);
                    }))
                }))
            })
            .when(known && update.installs, |this| this.child(act("open-release", "Open the download page", false).child(icon(glyph::DOWNLOAD, 14.0, MUTED)).child("Open the download page").on_click(cx.listener(|this, _, _, cx| this.open_release(cx)))))
            .when(update.step == Step::Available || known, |this| {
                let label = if failed { "Try the update again" } else { "Update" };
                this.child(act("update-app", label, true).child(icon(if update.installs { glyph::CIRCLE_ARROW_UP } else { glyph::DOWNLOAD }, 14.0, ON_ACCENT)).child(label).on_click(cx.listener(|this, _, _, cx| {
                    if this.update.installs { this.with_updates(|app| app.download()) } else { this.open_release(cx) }
                })))
            })
            .when(update.step == Step::Ready, |this| this.child(act("restart-app", "Restart to update", true).child(icon(glyph::REFRESH_CW, 14.0, ON_ACCENT)).child("Restart to update").on_click(cx.listener(|this, _, window, cx| this.restart_to_update(window, cx)))))
            .when(matches!(update.step, Step::Downloading(_)), |this| this.child(spinner(16.0, self.beat)));
        group("About and updates")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .py(px(12.))
                    .child(logo(41.0))
                    .child(div().flex_1().min_w_0().child(div().flex().items_baseline().gap(px(8.)).text_size(READ).font_weight(FontWeight::MEDIUM).child("AI Agent Room").child(words(MUTED, format!("Version {}", update.current)).font_weight(FontWeight::NORMAL))).child(words(color, line)))
                    .when(update.step != Step::Off, |this| this.child(actions)),
            )
            .children(if let Step::Downloading(percent) = update.step { Some(meter(f64::from(percent), ACCENT).mb(px(8.))) } else { None })
            .when(update.step != Step::Off, |this| this.child(self.toggle("app-checks", "Check every 6 hours", "You choose when to download and install.", prefs.draft.app_update_checks, true, |s| s.app_update_checks = !s.app_update_checks, cx)))
            .child(div().flex().child(link("releases", "Release notes and downloads").mt(px(12.)).text_size(BASE).on_click(cx.listener(|_, _, _, cx| cx.open_url(RELEASES)))))
    }

    fn open_release(&self, cx: &mut Context<Self>) {
        if let Some(app) = &self.app_updates {
            cx.open_url(&app.page());
        }
    }

    fn alert_settings(&self, cx: &Context<Self>) -> Div {
        let Some(prefs) = &self.prefs else { return div() };
        let alerts = &prefs.draft.notifications;
        let on = alerts.enabled;
        let kinds = KINDS.map(|(kind, title, about)| {
            let wanted = alerts.kinds.get(&kind) != Some(&false);
            pressable(title, title).role(Role::CheckBox).flex().items_center().gap(px(8.)).tooltip(tip(about)).child(tick(wanted, false)).child(title).when(on, |this| this.on_click(cx.listener(move |this, _, _, cx| this.pref(cx, |prefs| *prefs.draft.notifications.kinds.entry(kind.clone()).or_default() = !wanted))))
        });
        group("Notifications")
            .child(self.toggle("alerts-on", "Keep notifications", "List them under the bell at the top of each room.", on, true, |s| s.notifications.enabled = !s.notifications.enabled, cx))
            .child(self.toggle("alerts-desktop", "Desktop alerts", "Show an alert while AI Agent Room is in the background.", alerts.desktop, on, |s| s.notifications.desktop = !s.notifications.desktop, cx))
            .child(self.toggle("alerts-sound", "Sound", "Play the system sound for approvals and finished work.", alerts.sound, on && alerts.desktop, |s| s.notifications.sound = !s.notifications.sound, cx))
            .child(div().when(!on, |this| this.opacity(0.5)).pt(px(12.)).child(words(MUTED, "Notify me about")).child(div().flex().flex_wrap().gap_x(px(24.)).gap_y(px(8.)).mt(px(8.)).children(kinds)))
    }

    fn phone_settings(&self, cx: &Context<Self>) -> Div {
        let (Some(prefs), Some(access)) = (&self.prefs, &self.access) else { return div() };
        let on = access.enabled;
        let intro = "Follow rooms, send messages, approve commands and stop or continue work from the AI Agent Room phone app, from anywhere. Your other PCs running AI Agent Room can connect the same way and show this PC’s rooms. They reach this PC through Tailscale: install it on each device, and sign in to all of them with the same account. Changes here take effect at once.";
        let title = "Let phones and other PCs connect";
        let row = setting(title, format!("Listens only on this PC’s Tailscale address, port {}. Only paired phones and PCs get in, and Tailscale encrypts the connection.", access.port));
        let toggle = named(row.id("phones-on"), &title.into()).role(Role::Switch).aria_label(title).tab_index(0).focus_visible(ring).cursor_pointer().child(switch(on, false)).on_click(cx.listener(move |this, _, window, cx| this.with_phones(window, cx, move |phones| phones.set_enabled(!on))));
        let state = match &access.access {
            Access::Waiting => Some(words(ASKS, "Tailscale is not connected on this PC. Start Tailscale and sign in. The app looks for it again every 30 seconds.").mt(px(12.))),
            Access::Failed(problem) => Some(words(PROBLEM, problem.clone()).mt(px(12.))),
            Access::Listening(address) => Some(self.pairing(format!("{address}:{}", access.port), access.code.as_ref(), cx)),
            Access::Off => None,
        };
        let devices = access.devices.iter().map(|one| {
            let id = one.id.clone();
            let seen = one.last_seen.map(|at| format!(", last connected {}", date_time(at))).unwrap_or_default();
            let remove = format!("Remove {}", one.name);
            device(if one.pc { glyph::MONITOR } else { glyph::SMARTPHONE }, one.name.clone(), div().text_color(c(MUTED)).child(format!("Paired {}{seen}", date_time(one.paired_at))))
                .child(button(SharedString::from(format!("device-{id}")), remove, false).child("Remove").on_click(cx.listener(move |this, _, window, cx| {
                    let id = id.clone();
                    this.with_phones(window, cx, move |phones| phones.remove(&id));
                })))
        });
        group("Phone and other PCs")
            .child(words(MUTED, intro))
            .child(toggle)
            .children(state.filter(|_| on))
            .children(prefs.general.access_problem.clone().map(|problem| words(PROBLEM, problem).mt(px(8.))))
            .children(devices)
    }

    /// The address and code to enter on the phone or the other PC.
    fn pairing(&self, address: String, code: Option<&Code>, cx: &Context<Self>) -> Div {
        let label = |text: &'static str| div().text_size(SMALL).text_color(c(MUTED)).child(text);
        let copied = self.copied.as_deref() == Some("pc-address");
        let left = code.map(|code| {
            let minutes = ((code.expires_at - now_ms()) / 60_000.0).ceil().max(1.0) as usize;
            div().text_size(SMALL).text_color(c(MUTED)).child(format!("Works for {}, {} left", plural(minutes, "more minute", "more minutes"), plural(code.tries_left as usize, "try", "tries")))
        });
        let copy = {
            let address = address.clone();
            button("copy-address", "Copy address", false).child(if copied { "Copied" } else { "Copy address" }).on_click(cx.listener(move |this, _, _, cx| this.copy("pc-address".into(), &address, cx)))
        };
        let pair = if code.is_some() {
            button("cancel-code", "Cancel", false).child("Cancel").on_click(cx.listener(|this, _, window, cx| this.with_phones(window, cx, |phones| { phones.cancel_code(); Ok(()) })))
        } else {
            button("pair", "Pair a phone or PC", true).child("Pair a phone or PC").on_click(cx.listener(|this, _, window, cx| this.with_phones(window, cx, Phones::pair_code)))
        };
        div()
            .mt(px(12.))
            .mb(px(6.))
            .px(px(16.))
            .py(px(12.))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .bg(c(WELL))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_x(px(32.))
                    .gap_y(px(12.))
                    .child(div().child(label("This PC’s address")).child(div().h(px(32.)).flex().items_center().font_family(mono(cx)).font_weight(CODE).child(address)))
                    .children(code.map(|code| div().child(label("Pairing code")).child(div().h(px(32.)).flex().items_center().font_family(mono(cx)).font_weight(CODE).text_size(HERO).child(named(div().id("pairing-code"), &format!("Pairing code {}", halves(&code.value)).into()).child(halves(&code.value))))))
                    .child(div().flex_1().flex().flex_col().items_end().gap(px(6.)).children(left).child(div().flex().gap(px(6.)).child(copy).child(pair))),
            )
            .when(code.is_some(), |this| this.child(words(MUTED, "Enter this address and code in the phone app, or under Other PCs on another PC.").mt(px(12.))))
    }

    /// The PCs whose rooms show here.
    fn pc_settings(&self, cx: &Context<Self>) -> Div {
        let Some(general) = self.prefs.as_ref().map(|prefs| &prefs.general) else { return div() };
        let rows = self.others.iter().map(|pc| {
            let id = pc.id.clone();
            let (text, color) = link_state(pc);
            let about = div().text_color(c(color)).flex().flex_wrap().when(pc.state == PcState::Online, |this| this.child(div().text_color(c(LIVE)).child("Connected")).child(div().child("\u{a0}· "))).child(text);
            device(glyph::MONITOR, pc.name.clone(), about).child(button(SharedString::from(format!("pc-{id}")), format!("Remove {}", pc.name), false).child("Remove").on_click(cx.listener(move |this, _, window, cx| {
                let id = id.clone();
                this.with_pcs(window, cx, move |pcs| pcs.remove(&id), |this, removed, _, cx| this.pref(cx, |prefs| prefs.general.pcs_problem = removed.err().map(|problem| problem.to_string())));
            })))
        });
        let written = |state: &Entity<InputState>| !state.read(cx).value().trim().is_empty();
        let ready = !general.pairing && written(&general.address) && written(&general.code);
        let field = |title: &'static str, label: &'static str, width: f32, state: &Entity<InputState>| div().w(px(width)).child(words(SOFT, title).mb(px(6.))).child(well(Input::new(state).aria_label(label)).font_family(mono(cx)).font_weight(CODE));
        let add = button("add-pc", "Add PC", true).min_h(px(32.)).child(if general.pairing { "Pairing…" } else { "Add PC" });
        group("Other PCs")
            .child(words(MUTED, "See and steer the rooms on your other PCs that run AI Agent Room. Their rooms show in the sidebar under each PC’s name, with what each agent is doing. Each PC keeps its own rooms and does its own work; nothing is copied between them."))
            .child(div().mt(px(4.)).children(rows))
            .child(words(MUTED, "On the other PC, open Settings → General, turn on Let phones and other PCs connect, and choose Pair a phone or PC. Enter the address and code it shows here. To see this PC’s rooms there too, pair the other way round as well.").mt(px(12.)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(8.))
                    .mt(px(12.))
                    .child(field("Address", "Other PC’s address", 250., &general.address))
                    .child(field("Code", "Pairing code from the other PC", 140., &general.code))
                    .child(if ready { add.on_click(cx.listener(|this, _, window, cx| this.add_pc(window, cx))) } else { add.opacity(0.45).cursor_default() }),
            )
            .children(general.pcs_problem.clone().map(|problem| words(PROBLEM, problem).mt(px(8.))))
    }

    fn editor_settings(&self, cx: &Context<Self>) -> Div {
        let Some(prefs) = &self.prefs else { return div() };
        let chosen = prefs.draft.editor.clone();
        let found = prefs.general.editors.as_deref();
        let about = match found {
            None => "Looking for editors…".into(),
            Some([]) => "No editor command was found on PATH. VS Code, Cursor, Windsurf and Zed work once their command is installed. Until then, projects open in the file manager.".into(),
            Some(all) => format!("Found {}. Use Room actions or {} to open the project.", all.iter().map(|e| e.name).collect::<Vec<_>>().join(", "), crate::keys("K")),
        };
        let first = found.and_then(<[Editor]>::first).map_or_else(|| "First editor found".into(), |e| format!("First editor found ({})", e.name));
        let mut choices: Vec<(String, String)> = vec![("auto".into(), first)];
        choices.extend(found.into_iter().flatten().map(|e| (e.id.to_owned(), e.name.to_owned())));
        if found.is_some() && !choices.iter().any(|(id, _)| *id == chosen) {
            choices.push((chosen.clone(), format!("{chosen} (not found)")));
        }
        let shown = choices.iter().find(|(id, _)| *id == chosen).map_or_else(|| chosen.clone(), |(_, name)| name.clone());
        let ids: Vec<String> = choices.iter().map(|(id, _)| id.clone()).collect();
        let list = choices.into_iter().map(|(id, name)| (name.into(), id == chosen)).collect();
        let pick = self.dropdown("editor", shown, list, move |this, at, _, cx| this.pref(cx, |prefs| prefs.draft.editor.clone_from(&ids[at])), cx);
        group("Editor").child(setting("Open projects and files in", about).child(div().w(px(230.)).flex_none().child(pick)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_how_a_pc_is_connected() {
        let pc = |state, error: Option<&str>| Pc { id: "a".into(), name: "Office".into(), address: "100.1.2.3:47821".into(), added_at: 1.0, state, error: error.map(str::to_owned), rooms: vec![], skew: 0.0 };
        assert_eq!(link_state(&pc(PcState::Online, None)).0, "0 rooms · 100.1.2.3:47821");
        assert_eq!(link_state(&pc(PcState::Offline, None)).0, "Can’t reach it. Trying again. · 100.1.2.3:47821");
        assert_eq!(link_state(&pc(PcState::Unpaired, Some("Office removed this PC."))), ("Office removed this PC. · 100.1.2.3:47821".into(), PROBLEM));
        assert_eq!((halves("ABCDEFGH").as_str(), halves("AB").as_str(), plural(1, "try", "tries").as_str()), ("ABCD-EFGH", "AB", "1 try"));
    }
}
