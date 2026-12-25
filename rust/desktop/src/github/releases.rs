//! Releases: the ones on GitHub, and a new one with its notes and files.

use super::*;
use crate::format::{grouped, moment};
use crate::icons::mark;
use crate::menu::{Item, Menu, sheet, switch, title};
use crate::text::answer;
use crate::window::{icon_button, mono, small_button, tip};
use agent_room_core::catalog::short_label;
use gpui_kit::component::input::Textarea;
use std::path::Path;

/// The size of a file, in the words people use.
pub(super) fn size(bytes: u64) -> String {
    match bytes as f64 {
        b if b < 1024.0 => format!("{bytes} bytes"),
        b if b < 1_048_576.0 => format!("{:.0} KB", b / 1024.0),
        b if b < 104_857_600.0 => format!("{:.1} MB", b / 1_048_576.0),
        b if b < 1_073_741_824.0 => format!("{:.0} MB", b / 1_048_576.0),
        b => format!("{:.1} GB", b / 1_073_741_824.0),
    }
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

fn file_glyph(name: &str) -> Glyph {
    let name = name.to_lowercase();
    if [".zip", ".7z", ".rar", ".gz", ".xz", ".exe", ".msi", ".dmg", ".apk", ".appimage"].iter().any(|end| name.ends_with(end)) { glyph::FILE_ARCHIVE } else { glyph::FILE_TEXT }
}

/// The name of a release beside its version, when it says more than the version.
fn name_beside(tag: &str, name: &str) -> String {
    let plain = tag.trim_start_matches('v');
    let rest = name.trim();
    let rest = rest.strip_prefix(tag).or_else(|| rest.strip_prefix(plain)).unwrap_or(rest);
    rest.trim_start_matches([':', '-', '–', '—', ' ']).to_owned()
}

fn release_row(tag: String, name: String, about: String, draft: bool, kind: Option<(&'static str, u32)>, on: bool) -> Stateful<Div> {
    entry(SharedString::from(format!("release-{tag}-{draft}")), format!("Release {tag}").into(), on)
        .child(sign(if draft { glyph::PENCIL } else { glyph::TAG }, if draft { ASK } else { FAINT }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().flex().gap(px(6.)).text_size(px(14.)).line_height(px(21.)).text_color(c(if on { TEXT } else { BODY })).child(div().flex_none().when(on, |this| this.font_weight(FontWeight::MEDIUM)).child(tag)).child(div().min_w_0().truncate().text_color(c(MUTED)).child(name)))
                .child(div().truncate().text_size(px(13.)).line_height(px(19.)).text_color(c(MUTED)).child(about)),
        )
        .children(kind.map(|(text, color)| chip(text, color)))
}

impl RoomWindow {
    pub(super) fn render_releases(&mut self, page: &Rc<Page>, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let (Some(project), Some(overview)) = (&self.github.open, page.overview.clone()) else { return div() };
        let making = project.making == Some(Making::Release);
        // The one that was chosen, or the latest.
        let find = |tag: &Option<String>| overview.releases.iter().find(|release| Some(&release.tag) == tag.as_ref()).or(overview.releases.first()).cloned();
        let shown = if making { None } else { find(&project.release) };
        let chosen = shown.as_ref().map(|release| release.tag.clone());
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(new) = &page.release {
            let sending = page.jobs.iter().any(|job| job == "release");
            rows.push(release_row(if new.tag.is_empty() { "No version yet".into() } else { new.tag.clone() }, "not published".into(), if sending { "On its way to GitHub…" } else { "Only on this PC" }.into(), true, Some(("Draft", ASKS)), making).on_click(cx.listener(|this, _, window, cx| {
                if let Some(project) = &mut this.github.open {
                    project.making = Some(Making::Release);
                }
                this.start_clock(window, cx);
                cx.notify();
            })).into_any_element());
        }
        rows.extend(overview.releases.iter().map(|release| {
            let tag = release.tag.clone();
            let about = if release.draft { "A draft on GitHub. Only you can see it.".to_owned() } else { format!("{}, {}", when(*release.at), plural(release.downloads, "download", "downloads")) };
            release_row(release.tag.clone(), name_beside(&release.tag, &release.name), about, false, release_kind(release), chosen.as_ref() == Some(&release.tag)).on_click(cx.listener(move |this, _, window, cx| {
                this.keep_release(window, cx);
                if let Some(project) = &mut this.github.open {
                    (project.release, project.making) = (Some(tag.clone()), None);
                }
                cx.notify();
            })).into_any_element()
        }));
        let empty = rows.is_empty();
        let list = div().w(relative(0.36)).min_w(px(270.)).max_w(px(400.)).flex_none().h_full().border_r_1().border_color(c(LINE)).child(div().id("release-list").size_full().overflow_y_scrollbar().child(div().py(px(10.)).children(rows).when(empty, |this| this.child(aside("No releases yet.").px(px(22.)).py(px(10.))))));
        let right = if making {
            match page.release.clone() {
                Some(new) => self.release_form(page, &new, cx),
                None => waiting("Preparing a release…", self.beat),
            }
        } else if let Some(release) = shown {
            self.render_release(page, &release, overview.may_write, cx)
        } else {
            middle("A release gives people a version to download, with notes about what changed.")
        };
        div().flex().flex_1().min_h_0().child(list).child(right)
    }

    /// A release that is on GitHub.
    fn render_release(&mut self, page: &Rc<Page>, release: &Release, may: bool, cx: &mut Context<Self>) -> Div {
        let id = format!("notes-{}-{}", page.line.repo, release.tag);
        let notes = if release.body.trim().is_empty() { aside("No notes.").into_any_element() } else {
            let text = self.answer_text(&id, &release.body);
            answer(SharedString::from(id), typed_lines(&text).into(), 14.5, cx).into_any_element()
        };
        let (url, repo, tag) = (release.url.clone(), page.line.repo.clone(), release.tag.clone());
        let publish = format!("Publish {tag}…");
        let title = if release.name.trim().is_empty() { release.tag.clone() } else { release.name.clone() };
        div().flex_1().min_w_0().child(div().size_full().overflow_y_scrollbar().id(SharedString::from(format!("release-body-{}", release.tag))).child(
            div()
                .px(px(28.))
                .pt(px(22.))
                .pb(px(24.))
                .child(headline(title, None))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mt(px(9.))
                        .child(chip(release.tag.clone(), SOFT))
                        .children(release_kind(release).map(|(text, color)| chip(text, color)))
                        .child(aside(if release.draft { "Not published".to_owned() } else { moment(*release.at) }))
                        .child(div().flex_1())
                        .when(!url.is_empty(), |this| this.child(small_button("release-on-github", glyph::EXTERNAL_LINK, 15.0, "Open on github.com").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))))
                        .when(release.draft && may, |this| this.child(button("publish-draft", publish.clone(), true).min_h(px(30.)).child(publish).on_click(cx.listener(move |this, _, window, cx| this.be_sure(format!("Publish {tag}?"), "Everyone can see and download it on GitHub.".into(), "Publish", &repo, Act::Publish { tag: tag.clone() }, "Published.", window, cx))))),
                )
                .child(div().mt(px(20.)).child(notes))
                .when(!release.files.is_empty(), |this| {
                    this.child(card().mt(px(20.)).child(card_head().child(div().flex_1().font_weight(FontWeight::MEDIUM).child("Files")).child(aside(plural(release.downloads, "download", "downloads")))).children(release.files.iter().map(|file| file_line(&file.name, format!("{}, {}", size(file.size), grouped(file.downloads as f64)), cx))))
                }),
        ))
    }

    // --- A new one

    pub(super) fn fill_release(&mut self, release: Option<NewRelease>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &mut self.github.open else { return };
        let Some(new) = release else { return };
        let fields = &project.fields;
        fields.tag.update(cx, |state, cx| state.set_value(new.tag.clone(), window, cx));
        fields.name.update(cx, |state, cx| state.set_value(new.title.clone(), window, cx));
        fields.notes.update(cx, |state, cx| state.set_value(new.notes.clone(), window, cx));
        project.writing = new.notes.trim().is_empty();
        (project.filled, project.typed) = (Some(new), false);
    }

    /// Something in the form was changed. It is kept once the user stops for a moment.
    pub(super) fn release_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.written_release(cx);
        let Some(project) = &mut self.github.open else { return };
        let was = project.typed;
        project.typed = now.is_some() && now != project.filled;
        cx.notify();
        if was || !project.typed {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update_in(cx, |this, window, cx| this.keep_release(window, cx)).ok();
        })
        .detach();
    }

    /// The release as it stands in the fields now.
    fn written_release(&self, cx: &App) -> Option<NewRelease> {
        let project = self.github.open.as_ref()?;
        let fields = &project.fields;
        let line = |state: &Entity<InputState>| state.read(cx).value().trim().to_owned();
        Some(NewRelease { tag: line(&fields.tag), title: line(&fields.name), notes: fields.notes.read(cx).value().to_string(), ..project.filled.clone()? })
    }

    pub(super) fn keep_release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(new) = self.written_release(cx) else { return };
        let Some(project) = self.github.open.as_mut().filter(|project| project.typed) else { return };
        (project.typed, project.filled) = (false, Some(new.clone()));
        self.save_release(new, window, cx, |_, _, _| {});
    }

    /// Changes something about the release that isn't written in a field.
    fn change_release(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut NewRelease)) {
        let Some(mut new) = self.written_release(cx) else { return };
        change(&mut new);
        if let Some(project) = &mut self.github.open {
            (project.typed, project.filled) = (false, Some(new.clone()));
        }
        self.save_release(new, window, cx, |_, _, _| {});
        cx.notify();
    }

    /// Unlike other things this may be asked for again while the last one is on its way: the newest words count.
    fn save_release(&mut self, new: NewRelease, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let Some(repo) = self.github.open.as_ref().map(|project| project.repo.clone()) else { return };
        self.with_hub(window, cx, move |hub| hub.act(&repo, Act::KeepRelease { release: Some(new) }), move |this, kept, window, cx| match kept {
            Ok(_) => {
                this.read_github(window, cx);
                then(this, window, cx);
            }
            Err(problem) => this.tell(problem.to_string(), cx),
        });
    }

    /// Makes the release from what is in the form now.
    fn send_release(&mut self, draft: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(new) = self.written_release(cx) else { return };
        if new.tag.is_empty() {
            return self.tell("Write the version first, such as v1.0.0.".into(), cx);
        }
        let Some(project) = &mut self.github.open else { return };
        (project.typed, project.filled) = (false, Some(new.clone()));
        let (repo, tag, count) = (project.repo.clone(), new.tag.clone(), new.files.len() as u64);
        self.save_release(new, window, cx, move |this, window, cx| {
            if draft {
                return this.on_github(&repo, Act::Release { draft }, "", window, cx, |_, _, _, _| {});
            }
            let files = if count == 0 { " It has no files.".to_owned() } else { format!(" It is sent with {}.", plural(count, "file", "files")) };
            this.be_sure(format!("Publish {tag}?"), format!("Everyone can see and download it on GitHub.{files}"), "Publish", &repo, Act::Release { draft }, "", window, cx);
        });
    }

    fn add_release_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Add".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = asked.await {
                this.update_in(cx, |this, window, cx| this.change_release(window, cx, |new| {
                    for path in paths {
                        let path = path.display().to_string();
                        if !new.files.contains(&path) {
                            new.files.push(path);
                        }
                    }
                })).ok();
            }
        })
        .detach();
    }

    fn release_form(&mut self, page: &Rc<Page>, new: &NewRelease, cx: &mut Context<Self>) -> Div {
        let Some(overview) = page.overview.clone() else { return div() };
        let Some(project) = &self.github.open else { return div() };
        let runs = |job: &str| page.jobs.iter().any(|one| one == job);
        let (sending, writing) = (runs("release") || self.sending("release"), runs("notes"));
        let fields = (project.fields.tag.clone(), project.fields.name.clone(), project.fields.notes.clone());
        let now = project.filled.clone().unwrap_or_else(|| new.clone());
        let as_text = project.writing;
        let failed = page.failed.get("release").or_else(|| page.failed.get("notes")).cloned();
        let tag = fields.0.read(cx).value().trim().to_owned();
        let publish = if tag.is_empty() { "Publish…".to_owned() } else { format!("Publish {tag}…") };
        let head = div().flex().flex_wrap().items_center().gap(px(8.)).child(headline("New release".into(), None).flex_1().min_w(px(130.))).map(|this| if sending {
            this.child(spinner(15.0, self.beat)).child(aside(if now.files.is_empty() { "Making the release…" } else { "Sending the files. This can take a while." })).child(quiet("stop-release", "Stop").on_click(cx.listener(|this, _, window, cx| this.on_page(Act::Stop { job: "release".into() }, "", window, cx, |_, _, _, _| {}))))
        } else {
            this.child(quiet("drop-release", "Discard").on_click(cx.listener(|this, _, window, cx| {
                // Notes and files that are in it already are worth a question.
                if let Some(new) = this.written_release(cx).filter(|new| !new.notes.trim().is_empty() || !new.files.is_empty())
                    && let Some(repo) = this.github.open.as_ref().map(|project| project.repo.clone())
                {
                    let files = if new.files.is_empty() { "" } else { " Your files stay where they are." };
                    return this.be_sure("Discard this release?", format!("Its version, title and notes are deleted here.{files} Nothing changes on GitHub."), "Discard", &repo, Act::DropRelease, "Discarded.", window, cx);
                }
                if let Some(project) = &mut this.github.open {
                    (project.typed, project.making) = (false, None);
                }
                this.on_page(Act::DropRelease, "", window, cx, |_, _, _, _| {});
            })))
            .child(quiet("save-draft", "Save draft").tooltip(tip("Puts it on GitHub with its files, where only you can see it until you publish it.")).on_click(cx.listener(|this, _, window, cx| this.send_release(true, window, cx))))
            .child(button("publish", publish.clone(), true).min_h(px(30.)).child(publish).on_click(cx.listener(|this, _, window, cx| this.send_release(false, window, cx))))
        });
        let named = |name: &'static str| div().child(aside(name).mb(px(5.)));
        let (from, branches) = (now.from.clone(), overview.branches.clone());
        let branch = self.menu(Menu::GitHub("release-from"), Anchor::TopRight, picker("release-from", from.clone()), move |_, _, cx| {
            sheet(280.).children(branches.iter().enumerate().map(|(at, name)| {
                let one = name.clone();
                Item::new(("release-branch", at), name.clone()).glyph(glyph::GIT_BRANCH).chosen(*name == from).on(cx, move |this, window, cx| this.change_release(window, cx, |new| new.from = one.clone()))
            })).into_any_element()
        }, cx);
        let line = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .mt(px(16.))
            .child(named("Version").w(px(130.)).flex_none().child(well(Input::new(&fields.0).aria_label("Version")).h(px(34.))))
            .child(named("Title").flex_1().min_w(px(200.)).child(well(Input::new(&fields.1).aria_label("Title")).h(px(34.))))
            .child(named("From").flex_none().child(branch));
        let about = match (&now.by, &now.since) {
            (Some(by), since) => format!("Written by {}{}", short_label(by), since.as_ref().map(|since| format!(" from {since}")).unwrap_or_default()),
            _ => String::new(),
        };
        let has = !fields.2.read(cx).value().trim().is_empty();
        let shown = fields.2.read(cx).value().to_string();
        let ask = if has { "Write again" } else { "Let an agent write them" };
        let writers = page.writers.clone();
        let writer: AnyElement = if writing { quiet("stop-notes", "Stop").on_click(cx.listener(|this, _, window, cx| this.on_page(Act::Stop { job: "notes".into() }, "", window, cx, |_, _, _, _| {}))).into_any_element() } else if writers.len() < 2 {
            quiet("write-notes", ask).on_click(cx.listener(|this, _, window, cx| this.write_notes(None, window, cx))).into_any_element()
        } else {
            self.menu(Menu::GitHub("notes"), Anchor::TopRight, quiet("write-notes", ask), move |_, _, cx| {
                sheet(290.)
                    .child(title("Who writes the notes?"))
                    .children(writers.iter().map(|id| {
                        let agent = id.clone();
                        Item::new(SharedString::from(format!("notes-{id}")), short_label(id).to_owned()).icon(mark(id, 16.0)).on(cx, move |this, window, cx| this.write_notes(Some(agent.clone()), window, cx))
                    }))
                    .child(crate::menu::words("From what was merged since the last release. You can change every word."))
                    .into_any_element()
            }, cx).into_any_element()
        };
        let notes_id = format!("new-notes-{}", page.line.repo);
        let notes = card()
            .mt(px(16.))
            .child(
                card_head()
                    .pr(px(6.))
                    .child(div().font_weight(FontWeight::MEDIUM).child("Notes"))
                    .child(div().flex().flex_1().min_w_0().items_center().gap(px(6.)).when(writing, |this| this.child(spinner(13.0, self.beat)).child(aside("An agent reads what was merged and writes them…"))).when(!writing && has, |this| this.children(now.by.as_ref().map(|by| mark(by, 13.0))).child(aside(about).min_w_0().truncate())))
                    .when(has && !writing, |this| this.child(quiet("notes-look", if as_text { "See how it looks" } else { "Edit" }).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(project) = &mut this.github.open {
                            project.writing = !project.writing;
                        }
                        cx.notify();
                    }))))
                    .child(writer),
            )
            .child(div().border_t_1().border_color(c(LINE)).map(|this| if as_text || !has { this.child(Textarea::new(&fields.2).appearance(false).bordered(false).aria_label("Notes").text_size(px(14.)).line_height(px(21.))) } else {
                let text = self.answer_text(&notes_id, &shown);
                this.px(px(15.)).py(px(13.)).child(answer(SharedString::from(notes_id), typed_lines(&text).into(), 14.5, cx))
            }));
        let rows: Vec<Div> = now.files.iter().enumerate().map(|(at, path)| {
            let known = page.release.as_ref().and_then(|kept| kept.files.iter().position(|file| file == path)).and_then(|at| page.sizes.get(at).copied());
            let words = match known {
                Some(Some(bytes)) => size(bytes),
                Some(None) => "No longer there".into(),
                None => String::new(),
            };
            let gone = path.clone();
            file_line(&file_name(path), words, cx).pr(px(8.)).child(icon_button(("drop-file", at), glyph::X, "Leave this file out").on_click(cx.listener(move |this, _, window, cx| {
                let gone = gone.clone();
                this.change_release(window, cx, move |new| new.files.retain(|file| *file != gone));
            })))
        }).collect();
        let sums = !now.files.is_empty() && !now.files.iter().any(|file| file_name(file) == "SHA256SUMS.txt");
        let files = card()
            .mt(px(16.))
            .child(card_head().pr(px(6.)).child(div().flex_1().font_weight(FontWeight::MEDIUM).child("Files")).child(quiet("add-files", "Add files").on_click(cx.listener(|this, _, window, cx| this.add_release_files(window, cx)))))
            .when(rows.is_empty(), |this| this.child(card_line().py(px(9.)).child(aside("The files people download, such as a zip or an installer. Without any, GitHub still offers the source code.").flex_1().min_w_0())))
            .children(rows)
            .when(sums, |this| this.child(file_line("SHA256SUMS.txt", "Made when you publish".into(), cx)));
        let latest = overview.releases.iter().find(|release| release.latest).map(|release| release.tag.clone());
        let pre = now.pre;
        let early = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .mt(px(16.))
            .child(pressable("pre-release", "Pre-release").role(Role::Switch).child(switch(pre, false)).on_click(cx.listener(|this, _, window, cx| this.change_release(window, cx, |new| new.pre = !new.pre))))
            .child(div().flex_1().min_w_0().child(div().child("Pre-release")).child(aside(match (pre, latest) {
                (true, Some(latest)) => format!("{latest} stays the latest version for everyone else."),
                (true, None) => "It is marked as not finished yet.".into(),
                (false, _) => "It becomes the latest version for everyone.".into(),
            })));
        div().flex_1().min_w_0().child(div().id("release-form").size_full().overflow_y_scrollbar().child(
            div()
                .px(px(28.))
                .pt(px(22.))
                .pb(px(24.))
                .child(head)
                .children(failed.map(|problem| div().mt(px(10.)).text_size(px(13.5)).line_height(px(20.)).text_color(c(ASKS)).child(problem)))
                .child(line)
                .child(notes)
                .child(files)
                .child(early),
        ))
    }

    fn write_notes(&mut self, agent: Option<agent_room_core::model::ProviderId>, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_release(window, cx);
        if let Some(project) = &mut self.github.open {
            project.writing = false;
        }
        self.on_page(Act::Notes { agent }, "", window, cx, |_, _, _, _| {});
    }
}

fn file_line(name: &str, about: String, cx: &App) -> Div {
    card_line().child(icon(file_glyph(name), 15.0, MUTED)).child(div().flex_1().min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(px(13.)).child(name.to_owned())).child(aside(about).flex_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn shows_names_and_sizes() {
        assert_eq!([12, 4096, 5_452_595, 369_098_752, 2_147_483_648].map(size), ["12 bytes", "4 KB", "5.2 MB", "352 MB", "2.0 GB"]);
        assert_eq!([("v0.5.1", "0.5.1: launcher fix"), ("v0.5.0", "v0.5.0 - boost"), ("v1", "Summer"), ("v2", "v2")].map(|(tag, name)| name_beside(tag, name)), ["launcher fix", "boost", "Summer", ""]);
    }
}
