//! What happens to the app itself, not in one room: newer versions, and alerts for the user.

use crate::glyphs as glyph;
use crate::format::ago;
use crate::icons::icon;
use crate::menu::{Menu, sheet};
use crate::opening::Heard;
use crate::settings::Page;
use crate::theme::*;
use crate::tray::{self, Said, Tray};
use crate::window::{RoomWindow, icon_button};
use agent_room_agents::release::{self, AppUpdates};
use agent_room_agents::updates::{State, Told};
use agent_room_core::model::{AppNotification, NotificationKind};
use agent_room_core::rooms::now_ms;
use agent_room_engine::{Engine, Event};
use agent_room_engine::notify::{Alerts, about_github, about_update, about_usage};
use agent_room_engine::pcs::{PcEvent, Pcs};
use agent_room_engine::phones::{Phones, tailscale_address, this_pc};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

/// Versions are looked up a little after the start, so that opening the app stays quick.
const FIRST_CHECK: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Debug)]
pub enum News {
    Programs(Told),
    App(release::News),
    /// Something about who may connect to this PC is different.
    Phones,
    Pcs(PcEvent),
    /// The icon near the clock, or another start of the app.
    Tray(Said),
}

/// Plays the system's own sound.
fn chime() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK);
    }
    #[cfg(not(windows))]
    {
        let (program, sound): (_, &[&str]) = if cfg!(target_os = "macos") { ("afplay", &["/System/Library/Sounds/Glass.aiff"]) } else { ("canberra-gtk-play", &["-i", "message"]) };
        let _ = std::process::Command::new(program).args(sound).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
}

impl RoomWindow {
    /// Listens to what isn't about a room, and looks for newer versions from time to time.
    pub fn follow_news(&mut self, heard: Heard, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        let (tell, news) = async_channel::unbounded();
        self.connect_others(&engine, &heard, tell.clone());
        let to = tell.clone();
        self.tray = Tray::start(&self.folder, move |said| drop(to.try_send(News::Tray(said))));
        self.follow_tray();
        let to = tell.clone();
        self.updater = engine.brain().updater(Box::new(move |told| drop(to.try_send(News::Programs(told)))));
        self.updates = self.updater.as_ref().map(|updater| updater.list()).unwrap_or_default();
        let app = AppUpdates::new(env!("CARGO_PKG_VERSION"), Box::new(move |told| drop(tell.try_send(News::App(told)))));
        self.update = app.get();
        self.app_updates = Some(app);
        self.alerts = Alerts::load(&engine.store);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(one) = news.recv().await {
                if this.update_in(cx, |this, window, cx| this.take_news(one, window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let mut wait = FIRST_CHECK;
            loop {
                cx.background_executor().timer(wait).await;
                wait = CHECK_EVERY;
                let checked = this.update_in(cx, |this, window, cx| {
                    if this.settings.app_update_checks {
                        this.with_updates(|app| app.check());
                    }
                    if this.settings.cli_update_checks {
                        this.check_updates(window, cx);
                    }
                });
                if checked.is_err() {
                    return;
                }
            }
        })
        .detach();
        std::thread::spawn(release::clean_up);
        self.answer_system_alerts(window, cx);
    }

    /// Lets paired phones and PCs in, and connects to the other PCs this one follows.
    fn connect_others(&mut self, engine: &Arc<Engine>, heard: &Heard, tell: async_channel::Sender<News>) {
        // A test is only found on this computer, never by a real phone.
        let find = || if crate::watched() { Some(Ipv4Addr::LOCALHOST) } else { tailscale_address() };
        let to = tell.clone();
        let phones = Phones::new(engine.store.clone(), Box::new(engine.clone()), Box::new(find), Box::new(move || drop(to.try_send(News::Phones))));
        let _ = heard.set(Arc::downgrade(&phones));
        let pcs = Pcs::new(engine.store.clone(), this_pc(), Box::new(move |event| drop(tell.try_send(News::Pcs(event)))));
        (self.access, self.others) = (Some(phones.status()), pcs.list());
        (self.phones, self.pcs) = (Some(phones.clone()), Some(pcs.clone()));
        std::thread::spawn(move || {
            phones.start();
            pcs.start();
        });
    }

    /// Does something with the app's updates beside the window. A download can take minutes.
    pub fn with_updates(&self, act: impl FnOnce(&AppUpdates) + Send + 'static) {
        if let Some(app) = self.app_updates.clone() {
            std::thread::spawn(move || act(&app));
        }
    }

    fn take_news(&mut self, news: News, window: &mut Window, cx: &mut Context<Self>) {
        match news {
            News::Programs(Told::Changed(list)) => {
                let done = |list: &[agent_room_agents::updates::CliUpdate]| list.iter().filter(|cli| cli.state == State::Updated).count();
                let changed = done(&list) > done(&self.updates);
                self.updates = list;
                // A new version can offer other models and answer differently.
                if changed {
                    self.look_for_agents(window, cx);
                }
                self.start_clock(window, cx);
            }
            News::Programs(Told::Available(cli)) => {
                let body = format!("You have {}. Open Settings → Manage agents to update.", cli.installed.as_deref().unwrap_or("an older version"));
                self.alert(about_update(format!("{} {} is available", cli.name, cli.latest.as_deref().unwrap_or_default()), body, Some(cli.id)), window, cx);
            }
            News::Programs(Told::Finished(cli)) => {
                let title = format!("{} {}", cli.name, if cli.state == State::Failed { "could not be updated" } else { "was updated" });
                self.alert(about_update(title, cli.result.unwrap_or_default(), Some(cli.id)), window, cx);
            }
            News::App(release::News::Changed(update)) => {
                self.update = update;
                self.start_clock(window, cx);
            }
            News::Tray(Said::Open) => tray::reveal(window),
            News::Tray(Said::Quit) => self.quit(window, cx),
            News::Tray(Said::End) => self.end(window, cx),
            News::Phones => self.access = self.phones.as_ref().map(|phones| phones.status()),
            News::Pcs(event) => return self.hear_pcs(event, window, cx),
            News::App(release::News::Say(title, body)) => self.alert(about_update(title, body, None), window, cx),
        }
        cx.notify();
    }

    /// Tells what the agents do on the icon near the clock.
    pub fn follow_tray(&self) {
        let Some(tray) = &self.tray else { return };
        let words = match (self.live.asks.len(), self.live.runs.len()) {
            (0, 0) => "AI Agent Room".to_owned(),
            (0, 1) => "AI Agent Room: agents are working".into(),
            (0, rooms) => format!("AI Agent Room: agents are working in {rooms} rooms"),
            _ => "AI Agent Room: waiting for your approval".into(),
        };
        tray.show(self.settings.stays_running(), &words);
    }

    /// Says once where the app went when its window closed for the first time.
    pub fn explain_background(&self, cx: &mut Context<Self>) {
        const FILE: &str = "background.json";
        let Some(engine) = self.engine.clone() else { return };
        if crate::watched() || engine.store.read_object(FILE).contains_key("explained") {
            return;
        }
        let body = "Agents keep working, and your phone stays connected. Click the icon near the clock to open the window, or right-click it to quit.";
        cx.show_system_notification(SystemNotification { tag: "background".into(), title: "AI Agent Room is still running".into(), body: body.into(), actions: vec![] });
        std::thread::spawn(move || drop(engine.store.write_json(FILE, &std::collections::BTreeMap::from([("explained", true)]))));
    }

    /// Makes an alert of an event in a room that the user isn't looking at.
    pub fn notice_event(&mut self, room_id: &str, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.place(room_id);
        let looks = match event {
            Event::GitHubNews(news) => self.github.open.as_ref().is_some_and(|project| project.repo == news.repo),
            _ => at == Some(self.open) && self.room_shows(),
        };
        let seen = window.is_window_active() && looks;
        let room = at.map(|at| self.rooms[at].clone());
        if let Some(item) = self.alerts.observe(room_id, event, room.as_deref(), seen) {
            self.alert(item, window, cx);
        }
    }

    fn alert(&mut self, item: AppNotification, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = &self.settings.notifications;
        let Some(item) = self.alerts.add(item, wanted) else { return };
        if !window.is_window_active() && !crate::watched() {
            if wanted.desktop {
                cx.show_system_notification(SystemNotification { tag: item.id.clone().into(), title: item.title.clone().into(), body: item.body.clone().into(), actions: vec![] });
                if wanted.sound && matches!(item.kind, NotificationKind::Approval | NotificationKind::Finished) {
                    chime();
                }
            }
            if item.kind == NotificationKind::Approval {
                window.request_attention();
            }
        }
        self.keep_alerts(cx);
    }

    fn keep_alerts(&self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        let items = self.alerts.items.clone();
        // One after another, because the last one is what should stay.
        let turn = self.alert_saves.clone();
        std::thread::spawn(move || {
            let _turn = turn.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            Alerts::save(&items, &engine.store);
        });
        cx.notify();
    }

    /// A click on a system alert opens what it is about.
    fn answer_system_alerts(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (view, handle) = (cx.weak_entity(), window.window_handle());
        cx.on_system_notification_response(move |answer, cx| {
            let view = view.clone();
            handle
                .update(cx, |_, window, cx| {
                    tray::reveal(window);
                    view.update(cx, |this, cx| {
                        if let Some(item) = this.alerts.items.iter().find(|item| item.id == *answer.tag).cloned() {
                            this.open_alert(&item, window, cx);
                        }
                    })
                    .ok();
                })
                .ok();
        });
    }

    fn open_alert(&mut self, item: &AppNotification, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self.dialog.is_some() {
            self.close_dialog(window, cx);
        }
        // A file with changes that aren't saved stays open and asks.
        if self.dialog.is_some() {
            return;
        }
        if let Some(news) = about_github(item) {
            self.prefs = None;
            return self.open_project_at(&news.repo, news.number, news.pull, window, cx);
        }
        if about_usage(item) {
            self.prefs = None;
            if !self.room_shows() {
                self.show(self.open, window, cx);
            }
            self.set_panel(Some(crate::inspector::Panel::Costs), cx);
        } else if let Some(room) = &item.room_id {
            match self.place(room) {
                Some(at) => {
                    self.prefs = None;
                    self.show(at, window, cx);
                }
                None => self.tell("That room is no longer open. Look for it in the archive beside Rooms.".into(), cx),
            }
        } else if let Some(agent) = &item.provider_id {
            self.manage(agent.clone(), window, cx);
        } else {
            self.open_settings(Page::General, window, cx);
        }
        cx.notify();
    }

    /// The bell and what it rang for.
    pub fn render_alerts(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let unread = self.alerts.unread();
        let label = if unread > 0 { format!("Notifications, {unread} new") } else { "Notifications".into() };
        let bell = icon_button("alerts", glyph::BELL, label).relative().when(unread > 0, |this| this.child(crate::topbar::badge(unread.min(99)).absolute().top(px(1.)).right_0()));
        self.menu(Menu::Alerts, Anchor::TopRight, bell, |this, _, cx| {
            let now = now_ms();
            let rows: Vec<_> = this.alerts.items.iter().take(60).enumerate().map(|(at, item)| {
                let (glyph, color) = match item.kind {
                    NotificationKind::Approval => (glyph::CIRCLE_ALERT, ASK),
                    NotificationKind::Failed => (glyph::CIRCLE_X, BAD),
                    NotificationKind::Update if about_usage(item) => (glyph::GAUGE, ASK),
                    NotificationKind::Update if about_github(item).is_some() => (glyph::GITHUB, MUTED),
                    NotificationKind::Update => (glyph::CIRCLE_ARROW_UP, MUTED),
                    _ => (glyph::CIRCLE_CHECK, LIVE),
                };
                let one = item.clone();
                div()
                    .id(("alert", at))
                    .role(Role::Button)
                    .aria_label(item.title.clone())
                    .tab_index(0).focus_visible(ring)
                    .cursor_pointer()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(R_PART)
                    .hover(|s| s.bg(c(EDGE)))
                    .child(div().pt(px(2.)).child(icon(glyph, 16.0, color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(BASE).line_height(px(18.)).when(!item.read, |this| this.font_weight(FontWeight::MEDIUM)).child(item.title.clone()))
                            .when(!item.body.is_empty(), |this| this.child(div().text_size(SMALL).line_height(px(17.)).text_color(c(MUTED)).child(item.body.clone())))
                            .child(div().text_size(SMALL).text_color(c(FAINT)).child(ago(*item.created_at, now))),
                    )
                    .when(!item.read, |this| this.child(div().mt(px(6.)).size(px(6.)).flex_none().rounded_full().bg(c(ACCENT))))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_alert(&one, window, cx)))
            }).collect();
            let empty = rows.is_empty();
            sheet(372.)
                .child(
                    div().flex().items_center().justify_between().px(px(8.)).pt(px(6.)).pb(px(6.)).child(div().font_weight(FontWeight::MEDIUM).child("Notifications")).when(!empty, |this| {
                        this.child(crate::settings::link("clear-alerts", "Clear all").text_size(SMALL).on_click(cx.listener(|this, _, _, cx| {
                            this.alerts.items.clear();
                            this.keep_alerts(cx);
                        })))
                    }),
                )
                .when(empty, |this| this.child(crate::menu::words("Approvals, finished work, errors and CLI updates show up here while you are in another room or app.")))
                .children(rows)
                .into_any_element()
        }, cx)
    }

    /// Everything in the list counts as read once it was open.
    pub fn alerts_seen(&mut self, cx: &mut Context<Self>) {
        if self.alerts.unread() > 0 {
            self.alerts.items.iter_mut().for_each(|item| item.read = true);
            self.keep_alerts(cx);
        }
    }

    /// Stops the work, puts the new version in place and opens it.
    pub fn restart_to_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = self.app_updates.clone() else { return };
        // Agents at work are asked about first, and the answer comes back here.
        self.updating = true;
        if !self.may_close(window, cx) {
            return;
        }
        match app.install() {
            Ok(program) => {
                // The folder has to be free before the new version opens it.
                (self.claim, self.tray) = (None, None);
                cx.set_restart_path(program);
                cx.restart();
            }
            Err(problem) => {
                // The agents have stopped, but the app stays open with the version it has.
                (self.leaving, self.updating) = (false, false);
                self.tell(problem, cx);
            }
        }
    }
}
