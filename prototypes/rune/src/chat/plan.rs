//! Proposed plans are daemon turn records. An assistant's Markdown heading
//! alone must never promote a message to an executable plan.
mod text;
use super::*;
use anyhow::{Context, Result, ensure};
use std::io::Write;
use std::path::Path;
use text::Document;

#[derive(Default)]
pub(super) struct Plans {
    manual: bool,
    confirm: Option<Save>,
    saving: Option<String>,
    query: u64,
}

impl Plans {
    pub(super) fn clear_confirmation(&mut self) {
        self.confirm = None;
    }
}

struct Save {
    item: String,
    filename: String,
    text: String,
    directory: String,
}

pub(super) fn allowed(s: &State) -> bool {
    s.active().is_some_and(|session| {
        !session.archived
            && session.access != Access::Readonly
            && matches!(
                session.driver,
                Some(ChatDriver::Claude | ChatDriver::Pi | ChatDriver::Codex)
            )
    })
}

pub(super) fn set(thread: &mut Thread, value: bool) {
    thread.plan = value;
    thread.plans.manual = true;
}

/// New planning conversations can start producing events before the first
/// completed turn has made it into chat.turns.
pub(crate) fn started(s: &mut State, id: &str) {
    if s.active.as_deref() == Some(id)
        && allowed(s)
        && let Some(thread) = s.chat.threads.get_mut(id)
    {
        thread.plan = true;
    }
}

pub(super) fn turns(s: &mut State) {
    let ticket = s.sequence;
    current_mut(s).plans.query = ticket;
    request(s, "chat.turns", json!({}), move |s, v, _| {
        let Some(rows) = v.as_array() else {
            return;
        };
        let can_plan = allowed(s);
        let thread = current_mut(s);
        if thread.busy || thread.plans.query != ticket {
            return;
        }
        if !thread.plans.manual
            && let Some(last) = rows.last()
        {
            thread.plan = can_plan && last["plan"] == true;
        }
        thread.turn_order=rows.iter().filter_map(|row|row["id"].as_str().map(str::to_owned)).collect();
        thread.turns = rows
            .iter()
            .filter_map(|record| Some((record["id"].as_str()?.to_owned(), record.clone())))
            .collect();
    });
}

fn source<'a>(s: &'a State, item: &str) -> Option<&'a str> {
    let thread = current(s)?;
    if thread.turns.get(item)?["plan"] != true {
        return None;
    }
    thread.items.iter().find_map(|it| match it {
        Item::Assistant { id, text } if id == item => Some(text.as_str()),
        _ => None,
    })
}

fn prepare(s: &mut State, item: &str, revise: bool, tx: &mut Tx) {
    if revise && !allowed(s) {
        return;
    }
    let Some(text) = source(s, item) else {
        return;
    };
    let value = if revise {
        format!("Revise this plan:\n\n{text}\n\nRequested changes:\n")
    } else {
        format!("PLEASE IMPLEMENT THIS PLAN:\n{text}")
    };
    s.chat.menu = None;
    let thread = current_mut(s);
    set(thread, revise);
    thread.preview = false;
    let before = thread.draft.text.trim_end();
    let draft = if before.is_empty() {
        value
    } else {
        format!("{before}\n\n{value}")
    };
    thread.draft.replace_text_recorded(draft);
    thread.recalled=None;
    tx.focus_when_shown(INPUT, false);
}

fn confirm(s: &mut State, item: &str) {
    let Some(text) = source(s, item) else {
        return;
    };
    let Some(session) = s
        .active()
        .filter(|row| !row.archived && row.access != Access::Readonly)
    else {
        return;
    };
    let save = Save {
        filename: Document::parse(text, false).filename(),
        item: item.into(),
        text: text::export(text),
        directory: session.cwd.clone(),
    };
    let thread = current_mut(s);
    if save.text.trim().is_empty() || save.text.len() > 512 * 1024 {
        thread.warning = Some("Save a nonempty plan up to 512 KiB.".into());
    } else if thread.plans.saving.is_none() {
        thread.plans.confirm = Some(save);
    }
}

fn save(s: &mut State, item: &str, tx: &mut Tx) {
    let Some(pending) = current_mut(s).plans.confirm.take() else {
        return;
    };
    if pending.item != item
        || source(s, item).is_none_or(|text| text::export(text) != pending.text)
        || s.active().is_none_or(|row| {
            row.cwd != pending.directory || row.archived || row.access == Access::Readonly
        })
    {
        current_mut(s).warning =
            Some("The plan or its destination changed. Review it again before saving.".into());
        return;
    }
    let id = s.active.clone().unwrap();
    let machine = s.machine(&id).to_owned();
    let generation = s.chat.generation;
    let name = pending.filename;
    current_mut(s).plans.saving = Some(item.into());
    let params = json!({"id":id,"filename":name,"text":pending.text});
    s.request(
        &machine.clone(),
        "chat.savePlan",
        params,
        move |s, result, _| {
            let Some(thread) = s.chat.threads.get_mut(&id).filter(|t| t.machine == machine) else {
                return;
            };
            thread.plans.saving = None;
            match result {
                Ok(_) if s.chat.generation == generation && s.active.as_ref() == Some(&id) => {
                    s.notice = Some(if s.sample {
                        format!("Saved {name} in the sample workspace.")
                    } else {
                        format!("Saved {name}")
                    });
                }
                Ok(_) => {}
                Err(reason) => thread.warning = Some(format!("Could not save {name}. {reason}")),
            }
        },
    );
    tx.request_poll();
}

fn write(path: &Path, body: &str) -> Result<()> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .and_then(|v| v.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md")),
        "Choose a file ending in .md."
    );
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("Missing parent folder")?)?;
    tmp.write_all(body.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)
        .context("Choose a new file in an existing folder")?;
    Ok(())
}

fn download(s: &mut State, item: &str, tx: &mut Tx) {
    let Some(source) = source(s, item) else {
        return;
    };
    let text = text::export(source);
    let generation = s.chat.generation;
    let options = rune_ui::FileDialogOptions {
        title: "Download plan".into(),
        file_name: Some(Document::parse(source, false).filename()),
        ..Default::default()
    }
    .filter("Markdown", &["md"])
    .add_to_recent(false);
    tx.save_file(
        options,
        move |s: &mut State, result: rune_ui::FileDialogResult, _| {
            if generation != s.chat.generation {
                return;
            }
            match result {
                Ok(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("md");
                    }
                    match write(&path, &text) {
                        Ok(()) => s.notice = Some(format!("Downloaded {}", path.display())),
                        Err(reason) => current_mut(s).warning = Some(format!("{reason:#}")),
                    }
                }
                Ok(None) => {}
                Err(reason) => {
                    current_mut(s).warning =
                        Some(format!("Could not choose a destination. {reason}"))
                }
            }
        },
    );
}

pub(super) fn searchable(text:&str)->(String,String) {
    let doc=Document::parse(text,false);
    (doc.title,doc.body)
}

pub(super) fn render(s: &State, thread: &Thread, id: &str, text: &str) -> El {
    let t = &s.theme;
    let per = |action: &str| format!("chat-plan-{action}-{id}");
    let action = |key: &str, title: &str| {
        button(per(key), title, t).child(label(title, t.small_font, 500., t.muted))
    };
    let collapsed = !conversation::reveals(s,id) && s.chat.toggled.contains(&per("collapsed"));
    let doc = Document::parse(text, collapsed);
    let title = if doc.title.is_empty() {
        "Proposed plan"
    } else {
        &doc.title
    };
    let mut header = row()
        .w_full()
        .center_y()
        .gap(6.)
        .child(
            label("Plan", t.small_font, 600., t.accent)
                .px(8.)
                .py(3.)
                .radius(6.)
                .fill(c(t.selected)),
        )
        .child(
            conversation::plain(s,id,conversation::Part::Title,label(title, t.chat_font, 600., t.text))
                .key(per("title"))
                .label(title.to_owned())
                .w(0.)
                .grow(1.)
                .truncate(),
        );
    if doc.long {
        let key = per("collapsed");
        header = header.child(
            action("toggle", if collapsed { "Expand" } else { "Collapse" }).on_press(
                move |s: &mut State| {
                    if !s.chat.toggled.remove(&key) {
                        s.chat.toggled.insert(key.clone());
                    }
                },
            ),
        );
    }
    let item = id.to_owned();
    header = header.child(tool(per("copy"), "copy", "Copy plan", 14., t).on_press(
        move |s: &mut State, tx: &mut Tx| {
            if let Some(text) = source(s, &item) {
                tx.copy(text);
            }
        },
    ));
    let mut card = col()
        .key(per("card"))
        .label("Proposed plan")
        .role("group")
        .w_full()
        .min_w(0.)
        .gap(10.)
        .padding(13.)
        .radius(10.)
        .fill(c(t.side))
        .border(1., c(t.divider))
        .child(header);
    if !doc.body.is_empty() {
        card = card.child(markdown::render(&doc.body, id, s));
    }
    let writable = s
        .active()
        .is_some_and(|session| !session.archived && session.access != Access::Readonly);
    if let Some(pending) = thread.plans.confirm.as_ref().filter(|v| v.item == id) {
        let item = id.to_owned();
        card = card.child(
            col()
                .w_full()
                .gap(6.)
                .padding(10.)
                .radius(8.)
                .fill(c(t.panel))
                .child(label("Save plan to workspace?", t.chat_font, 600., t.text))
                .child(
                    label(
                        format!(
                            "Create {} in {}. Existing files are kept.",
                            pending.filename, pending.directory
                        ),
                        t.small_font,
                        400.,
                        t.muted,
                    )
                    .wrap_anywhere(),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.)
                        .child(spring())
                        .child(
                            action("cancel", "Cancel")
                                .on_press(|s: &mut State| current_mut(s).plans.confirm = None),
                        )
                        .child(
                            action("confirm", "Save plan")
                                .fill(c(t.selected))
                                .on_press(move |s: &mut State, tx: &mut Tx| save(s, &item, tx)),
                        ),
                ),
        );
    }
    let mut bar = row().w_full().center_y().flex_wrap().gap(3.);
    if writable {
        let item = id.to_owned();
        let save = action(
            "save",
            if thread.plans.saving.as_deref() == Some(id) {
                "Saving…"
            } else {
                "Save to workspace"
            },
        )
        .on_press(move |s: &mut State| confirm(s, &item));
        bar = bar.child(if thread.plans.saving.is_some() {
            save.inert()
        } else {
            save
        });
    }
    let item = id.to_owned();
    bar = bar
        .child(
            action("download", "Download .md")
                .on_press(move |s: &mut State, tx: &mut Tx| download(s, &item, tx)),
        )
        .child(spring());
    if allowed(s) {
        let item = id.to_owned();
        bar = bar.child(
            action("revise", "Revise")
                .on_press(move |s: &mut State, tx: &mut Tx| prepare(s, &item, true, tx)),
        );
    }
    if writable {
        let item = id.to_owned();
        bar = bar.child(
            button(per("implement"), "Implement plan", t)
                .fill(c(t.selected))
                .child(label("Implement plan", t.small_font, 600., t.text))
                .on_press(move |s: &mut State, tx: &mut Tx| prepare(s, &item, false, tx)),
        );
    }
    card.child(bar)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_cannot_overwrite_the_selected_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("release.md");
        write(&path, "body\n")?;
        assert!(write(&path, "overwritten").is_err());
        assert_eq!(std::fs::read_to_string(path)?, "body\n");
        assert!(write(&temp.path().join("release.txt"), "wrong").is_err());
        Ok(())
    }
}
