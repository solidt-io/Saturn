use super::*;
use crate::markdown::{self, Kind};
use saturn_client::{ChatItem, Decision};

pub fn thread(s: &State, t: Ink, split: bool, height: f32) -> El {
    let Some(target) = s.active() else {
        return surface();
    };
    if let Some(open) = &s.pictures.open
        && let Some(view) = s.pictures.show(open, (height - 66.).max(60.))
    {
        return surface().child(header("Image", t)).child(
            view.key("full-image")
                .on_press(|s: &mut State| s.pictures.open = None),
        );
    }
    let machine = s.current();
    let session = machine.and_then(|m| m.sessions.get(&target.session));
    let provider = s.agent_for_chat(target).filter(|a| a.provider());
    let chat = machine.and_then(|m| m.chats.get(&target.session));
    let connected = machine.is_some_and(|m| m.connection == Connection::Ready) && session.is_some();
    let busy = chat.is_some_and(|chat| chat.busy);
    let status = if !connected {
        "Offline"
    } else if s.response.is_some() {
        "Needs you"
    } else if busy {
        "Working"
    } else {
        "Ready"
    };
    let mut bar = row().w_full().h(56.).gap(6.).items_center().px(7.);
    if !split {
        bar = bar.child(glyph("back", "Back to conversations", &BACK, t, |s, tx| {
            tx.blur();
            s.close_chat();
        }));
    }
    bar = bar.child(
        col()
            .grow(1.)
            .shrink()
            .gap(2.)
            .child(
                label(
                    session.map_or("Conversation", |s| &s.title),
                    16.,
                    650.,
                    t.text,
                )
                .truncate(),
            )
            .child(
                label(
                    provider.map_or_else(
                        || format!("{}  ·  {status}", s.label(&target.machine)),
                        |a| {
                            let model = session
                                .and_then(|v| v.model.as_deref())
                                .map(|id| a.title(id))
                                .unwrap_or_default();
                            format!(
                                "{}  ·  {status}  ·  {}  {model}",
                                s.label(&target.machine),
                                a.label()
                            )
                        },
                    ),
                    12.,
                    500.,
                    if connected { t.muted } else { t.amber },
                )
                .truncate(),
            ),
    );
    if cfg!(any(target_os = "ios", target_os = "android"))
        && s.capture.voice.is_none()
        && chat.is_some_and(|c| {
            c.items
                .iter()
                .any(|i| i.kind == "assistant" && !i.content().is_empty())
        })
    {
        let (title, icon) = if s.native.speaking.is_some() {
            ("Stop reading", &STOP)
        } else {
            ("Read latest reply aloud", &SPEAKER)
        };
        bar = bar.child(glyph("read-aloud", title, icon, t, |s, _| s.read_aloud()));
    }
    bar = bar.child(glyph(
        "chat-workspace",
        "Conversation actions",
        &MORE,
        t,
        |s, tx| {
            tx.blur();
            s.workspace();
        },
    ));
    let mut timeline = surface()
        .key(format!("history-{}", target.session))
        .role("log")
        .label("Conversation")
        .w_full()
        .scroll(ScrollSpec { stick_bottom: true })
        .gap(if s.saved.preferences.compact { 7. } else { 15. })
        .padding(if s.saved.preferences.compact { 9. } else { 15. });
    if let Some(chat) = chat {
        if chat.items.len() > s.history_count {
            timeline = timeline.child(button(
                "older",
                "Show earlier messages",
                t,
                false,
                |s, _| s.history_count += 60,
            ));
        }
        for item in chat
            .items
            .iter()
            .skip(chat.items.len().saturating_sub(s.history_count))
        {
            if (item.kind == "tool" && s.saved.preferences.hide_tools)
                || (item.kind == "reasoning" && s.saved.preferences.hide_reasoning)
            {
                continue;
            }
            timeline = timeline.child(message(item, t));
            for (index, picture) in crate::pictures::sources(item).into_iter().enumerate() {
                let name = picture.name().to_owned();
                let child = if let Some(pixel) = s.pictures.show(&picture, 196.) {
                    pixel
                } else if s.pictures.loading(&picture) {
                    line("Loading image…", 14., t.muted)
                } else {
                    line(format!("Open image · {name}"), 14., t.accent).wrap_anywhere()
                };
                timeline = timeline.child(
                    press(
                        format!("picture-{}-{index}", item.id),
                        name,
                        t,
                        move |s, _| s.open_picture(picture.clone()),
                    )
                    .w_full()
                    .padding(6.)
                    .fill(t.panel)
                    .child(child),
                );
            }
        }
        if chat.suggestions
            && !busy
            && s.waiting().next().is_none()
            && s.composer.text.is_empty()
            && s.response.is_none()
            && let Some(suggestion) = chat.suggestion.as_ref().filter(|v| !v.is_empty())
        {
            let text = suggestion.clone();
            timeline = timeline.child(
                press(
                    "use-suggestion",
                    "Add suggestion to draft",
                    t,
                    move |s, tx| {
                        if s.composer.text.is_empty() {
                            s.composer = TextEdit::new(&text);
                            tx.focus("composer", false);
                        }
                    },
                )
                .padding(12.)
                .fill(t.panel)
                .child(line(suggestion, 15., t.accent)),
            );
        }
        if busy && s.response.is_none() {
            timeline = timeline.child(label("Working…", 13., 500., t.accent));
        }
    } else if connected && s.loading.as_ref() == Some(target) {
        timeline = timeline.child(line("Loading conversation…", 15., t.muted));
    } else if connected {
        let target = target.clone();
        timeline = timeline.child(button(
            "retry-history",
            "Reload history",
            t,
            false,
            move |s, _| s.open(target.clone()),
        ));
    } else {
        timeline = timeline.child(line(
            "Waiting for this machine. You can still edit your draft.",
            15.,
            t.muted,
        ));
    }
    let mut panel = surface()
        .key("conversation")
        .child(bar)
        .child(rule(t))
        .child(timeline);
    if let Some(response) = &s.response {
        panel = panel.child(approval(s, response, t, height));
    } else if let Some(voice) = &s.capture.voice {
        panel = panel.child(capture::controls(s, voice, t, height));
    } else {
        if let Some(queue) = queue(s, t, height, connected, busy) {
            panel = panel.child(queue);
        }
        panel = panel.child(composer(s, target, t, connected, busy, height));
    }
    panel
}

fn message(item: &ChatItem, t: Ink) -> El {
    let key = format!("item-{}", item.id);
    let content = item.content();
    if item.kind == "user" {
        return row().key(key).w_full().pl(30.).justify_end().child(
            col()
                .shrink()
                .gap(7.)
                .radius(15.)
                .padding(13.)
                .fill(t.accent.alpha(0.19))
                .child(
                    label(content, 16., 400., t.text)
                        .wrap()
                        .wrap_anywhere()
                        .selectable(true),
                ),
        );
    }
    if item.kind == "tool" {
        let detail = item
            .summary
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Tool call");
        return col()
            .key(key)
            .w_full()
            .gap(5.)
            .padding(11.)
            .radius(12.)
            .fill(t.panel)
            .child(label(
                item.name.as_deref().unwrap_or("Tool"),
                13.,
                650.,
                t.accent,
            ))
            .child(line(detail, 14., t.muted).selectable(true));
    }
    let mut body = col().key(key).w_full().gap(9.);
    if item.kind != "assistant" {
        return body.child(line(content, 14., t.muted).selectable(true));
    }
    for block in markdown::blocks(content) {
        let line = match block.kind {
            Kind::Heading => label(&block.text, 19., 680., t.text).wrap(),
            Kind::Code => label(block.text.trim_end(), 14., 400., t.text)
                .font(TextStyle::new(14., 400.).mono())
                .padding(12.)
                .fill(t.code)
                .radius(11.)
                .wrap(),
            Kind::Quote => line(&block.text, 15., t.muted).pl(11.),
            Kind::List | Kind::Body => line(&block.text, 16., t.text),
        };
        body = body.child(line.w_full().wrap_anywhere().selectable(true));
    }
    body
}

fn composer(s: &State, target: &Target, t: Ink, online: bool, busy: bool, height: f32) -> El {
    let sending = s.sending.contains(target);
    let waits = busy || s.waiting().next().is_some();
    let mut card = col()
        .w_full()
        .gap(3.)
        .radius(17.)
        .border(1., t.muted.alpha(0.21))
        .fill(t.panel)
        .padding(6.);
    let count = s.photos.get(target).map_or(0, Vec::len);
    if count > 0 {
        card = card.child(button(
            "remove-images",
            &format!("Remove {count} attachment(s)"),
            t,
            false,
            |s, _| {
                if let Some(target) = s.active().cloned() {
                    s.photos.remove(&target);
                }
            },
        ));
    }
    let edit = text_input(&s.composer, TextStyle::new(16., 400.))
        .key("composer")
        .label("Message draft")
        .placeholder(
            if busy && s.steer() {
                "Steer interrupts this turn…"
            } else if waits {
                "Queue the next message…"
            } else {
                "Message the agent…"
            },
            t.muted,
        )
        .color(t.text)
        .wrap()
        .wrap_anywhere()
        .w_full()
        .h(if height < 360. { 48. } else { 69. })
        .padding(10.)
        .on_edit(|s: &mut State| &mut s.composer);
    let mut tools = row().w_full().items_center().gap(5.);
    let provider = s.agent_for_chat(target).filter(|a| a.provider());
    if provider.is_none_or(|a| a.has("images")) {
        tools = tools.child(glyph("attach", "Attach a photo", &PHOTO, t, |s, tx| {
            s.pick_image(tx)
        }));
    }
    if cfg!(target_os = "android") {
        tools = tools.child(glyph("dictate", "Dictate a message", &MIC, t, |s, tx| {
            tx.blur();
            s.dictate();
        }));
    }
    if online && !waits && cfg!(any(target_os = "ios", target_os = "android", test)) {
        tools = tools.child(button("voice-offer", "Voice", t, false, |s, tx| {
            tx.blur();
            s.voice_offer();
        }));
    }
    tools = tools.child(flex());
    if !online || sending {
        tools = tools.child(
            label(
                if sending {
                    "Sending…"
                } else {
                    "Offline draft"
                },
                13.,
                500.,
                t.muted,
            )
            .pr(10.),
        );
    } else if waits {
        if !s.composer.text.trim().is_empty() && count == 0 {
            tools = tools.child(button(
                "queue-add",
                if s.steer() && busy { "Steer" } else { "Queue" },
                t,
                true,
                |s, _| s.enqueue(),
            ));
        }
        if busy && provider.is_none_or(|a| a.has("interrupt")) {
            tools = tools.child(
                glyph("interrupt", "Stop this turn", &STOP, t, |s, _| {
                    s.interrupt()
                })
                .fill(t.raised),
            );
        }
    } else if s.composer.text.trim().is_empty() && count == 0 {
        tools = tools.child(
            el().size(46., 46.)
                .center()
                .radius(23.)
                .fill(t.raised)
                .child(icon(&ARROW, 21.).color(t.muted)),
        );
    } else {
        tools = tools.child(
            press("send", "Send message", t, |s, _| s.send())
                .size(46., 46.)
                .radius(23.)
                .center()
                .fill(t.accent)
                .child(icon(&ARROW, 21.).color(t.on_accent)),
        );
    }
    col()
        .w_full()
        .padding(10.)
        .child(card.child(edit).child(tools))
}

fn approval(s: &State, response: &Response, t: Ink, height: f32) -> El {
    let pending = &response.prompt;
    let request = pending.approval();
    let mut details = col()
        .key("approval")
        .role("group")
        .label(&request.title)
        .w_full()
        .max_h((height - 84.).clamp(150., 395.))
        .shrink()
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .fill(t.panel)
        .padding(15.)
        .gap(10.)
        .child(label(&request.title, 17., 650., t.amber).w_full().wrap());
    if !request.detail.is_empty() {
        details = details.child(line(&request.detail, 15., t.text).selectable(true));
    }
    if s.deciding.is_some() {
        return details.child(line("Submitting…", 14., t.muted));
    }
    if request.questions.is_empty() {
        let yes = pending.clone();
        let no = pending.clone();
        return details.child(
            row()
                .gap(10.)
                .w_full()
                .child(
                    button("deny", "Deny", t, false, move |s, _| {
                        s.resolve(no.clone(), Some(Decision::Deny))
                    })
                    .grow(1.),
                )
                .child(
                    button("allow", "Allow once", t, true, move |s, _| {
                        s.resolve(yes.clone(), Some(Decision::Allow))
                    })
                    .grow(1.),
                ),
        );
    }
    for q in &request.questions {
        details = details.child(line(&q.question, 16., t.text));
        for (index, option) in q.options.iter().enumerate() {
            let id = q.id.clone();
            let label = option.label.clone();
            let multi = q.multi;
            let chosen = response
                .choices
                .get(&id)
                .is_some_and(|options| options.contains(&label));
            details = details.child(button(
                &format!("choice-{id}-{index}"),
                &option.label,
                t,
                chosen,
                move |s, _| {
                    let Some(r) = &mut s.response else { return };
                    let selected = r.choices.entry(id.clone()).or_default();
                    if !multi {
                        selected.clear();
                    }
                    if !chosen {
                        selected.insert(label.clone());
                    } else {
                        selected.remove(&label);
                    }
                },
            ));
            if !option.description.is_empty() {
                details = details.child(line(&option.description, 13., t.muted));
            }
        }
        let id = q.id.clone();
        let field = if let Some(value) = response.secrets.get(&id) {
            secret_input(value, TextStyle::new(16., 400.))
                .on_secret_edit_opt(move |s: &mut State| s.response.as_mut()?.secrets.get_mut(&id))
        } else if let Some(value) = response.fields.get(&id) {
            text_input(value, TextStyle::new(16., 400.))
                .on_edit_opt(move |s: &mut State| s.response.as_mut()?.fields.get_mut(&id))
        } else {
            continue;
        };
        details = details.child(
            field
                .key(format!("answer-{}", q.id))
                .label(&q.question)
                .w_full()
                .h(52.)
                .padding(11.)
                .fill(t.raised)
                .radius(11.)
                .color(t.text),
        );
    }
    let request = pending.clone();
    details.child(button("answer", "Submit answers", t, true, move |s, tx| {
        tx.blur();
        s.resolve(request.clone(), None);
    }))
}

fn queue(s: &State, t: Ink, height: f32, connected: bool, busy: bool) -> Option<El> {
    use crate::outbox::Change;
    let first = s.waiting().next()?;
    let count = s.waiting().count();
    let sending = s.sending.contains(&first.target);
    let status = if sending {
        "Sending"
    } else if s.outbox.running() {
        "Waiting"
    } else {
        "Paused"
    };
    let mut bar = row().w_full().gap(6.).items_center().child(
        press("queue-toggle", "Queued messages", t, |s, tx| {
            tx.blur();
            s.outbox.expanded ^= true;
        })
        .grow(1.)
        .shrink()
        .px(9.)
        .child(
            label(
                format!("{count} · {status}   {}", first.text),
                14.,
                550.,
                t.text,
            )
            .truncate(),
        ),
    );
    if !sending && connected && !first.uncertain {
        let running = s.outbox.running();
        let name = if running {
            "Pause"
        } else if busy {
            "Resume"
        } else {
            "Send next"
        };
        bar = bar.child(button("queue-resume", name, t, false, move |s, _| {
            if running {
                s.outbox.pause()
            } else {
                s.resume_queue()
            }
        }));
    }
    let mut panel = col().key("outbox").w_full().px(10.).gap(5.).child(bar);
    if s.outbox.expanded {
        let mut entries = col()
            .key("queued-messages")
            .w_full()
            .min_h(0.)
            .shrink()
            .max_h((height * 0.3).clamp(100., 300.))
            .gap(7.)
            .scroll(ScrollSpec::default());
        for (index, item) in s.waiting().enumerate() {
            let mut card = col()
                .key(format!("entry-{}", item.id))
                .gap(5.)
                .padding(10.)
                .radius(12.)
                .w_full()
                .fill(t.panel)
                .child(line(&item.text, 15., t.text).selectable(true));
            if !sending {
                if item.uncertain {
                    card = card.child(line(
                        "Delivery unconfirmed. Check the conversation before resending.",
                        13.,
                        t.amber,
                    ));
                }
                let mut actions = row().gap(6.).w_full();
                for (key, name, action) in [
                    ("edit", "Edit", Change::Take),
                    ("remove", "Remove", Change::Remove),
                    ("earlier", "Earlier", Change::Earlier),
                ] {
                    if index == 0 && matches!(action, Change::Earlier) {
                        continue;
                    }
                    let id = item.id.clone();
                    actions = actions.child(button(
                        &format!("queue-{key}-{index}"),
                        name,
                        t,
                        false,
                        move |s, _| s.queue_change(&id, action),
                    ));
                }
                card = card.child(actions);
            }
            entries = entries.child(card);
        }
        panel = panel.child(entries);
    }
    Some(panel)
}
