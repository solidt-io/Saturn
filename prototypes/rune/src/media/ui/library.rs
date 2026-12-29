use super::*;

pub(super) fn confirm(s: &State, owner: &Owner, name: &str, send: Option<bool>) -> El {
    let t = &s.theme;
    let message = match send {
        Some(true) => {
            "Send sampled frames and the transcribed microphone track to the agent in this thread. The video stays in Snapshots."
        }
        Some(false) => {
            "Send sampled frames to the agent in this thread. No narration is transcribed. The video stays in Snapshots."
        }
        None => {
            "This permanently removes the file from this thread’s snapshots. Previous chat messages are unchanged."
        }
    };
    let unconfirmed =
        send.is_some() && history::clip(s, owner, name).is_some_and(|c| c.unconfirmed.is_some());
    let owner = owner.clone();
    let name = name.to_owned();
    let mut body = col()
        .w_full()
        .gap(10.)
        .child(label(owner.title(s), 14., 600., t.text).truncate())
        .child(mono(&name, 12., t.muted).truncate());
    if unconfirmed {
        body = body.child(label("Delivery was not confirmed. Check this chat before sending again to avoid a duplicate message.", 12., 500., t.waiting).wrap());
    }
    body.child(note(t, message)).child(
        line().w_full().child(spring()).child(
            button(
                t,
                "media-confirm",
                if unconfirmed {
                    "Send again"
                } else if send.is_some() {
                    "Send to chat"
                } else {
                    "Delete file"
                },
                if send.is_some() { "chat" } else { "trash" },
                true,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if let Some(microphone) = send {
                    history::send(s, owner.clone(), name.clone(), microphone, false, tx);
                } else {
                    history::remove(s, owner.clone(), name.clone(), tx);
                }
            }),
        ),
    )
}

fn row_for(s: &State, owner: &Owner, item: &Snapshot, index: usize) -> El {
    let t = &s.theme;
    let kind = if item.kind == SnapshotKind::Image {
        "image"
    } else {
        "record"
    };
    let when = chrono::DateTime::from_timestamp_millis(item.at)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%d %b %Y · %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let meta = format!("{when} · {} KiB", item.size.div_ceil(1024));
    let mut entry = col()
        .w_full()
        .gap(8.)
        .padding(12.)
        .radius(10.)
        .fill(c(t.panel))
        .border(1., c(t.divider))
        .child(
            line()
                .w_full()
                .child(icon(kind, 17., t.muted))
                .child(fit(label(&item.name, 13., 550., t.text).truncate()))
                .child(label(meta, 11., 450., t.muted)),
        );
    let mut bar = line().w_full().flex_wrap();
    if item.kind == SnapshotKind::Image {
        let item = item.clone();
        let owner = owner.clone();
        bar = bar.child(
            button(t, format!("media-review-{index}"), "Review", "image", true).on_press(
                move |s: &mut State, tx: &mut Tx| history::read(s, owner.clone(), &item, tx),
            ),
        );
    } else {
        let clip = history::clip(s, owner, &item.name);
        let audio_issue = clip.and_then(|c| c.audio_issue);
        if let Some(issue) = audio_issue {
            entry = entry.child(label(issue.message(), 12., 500., t.waiting).wrap());
        }
        if clip.is_some_and(|c| c.unconfirmed.is_some()) {
            entry = entry.child(
                label(
                    "Delivery unconfirmed · Check chat before sending again.",
                    12.,
                    500.,
                    t.waiting,
                )
                .wrap(),
            );
        }
        if voice::can_play(s, owner, item) {
            let item = item.clone();
            let owner = owner.clone();
            bar = bar.child(
                button(t, format!("media-play-{index}"), "Play", "play", true)
                    .on_press(move |s: &mut State| voice::play(s, owner.clone(), &item)),
            );
        }
        if owner.chat(s) {
            for (mic, kind, title) in [
                (false, "frames", "Send frames"),
                (true, "narrate", "Frames and narration"),
            ] {
                if mic && audio_issue == Some(platform::AudioIssue::Missing) {
                    continue;
                }
                let name = item.name.clone();
                let owner = owner.clone();
                bar = bar.child(
                    button(t, format!("media-{kind}-{index}"), title, "chat", false).on_press(
                        move |s: &mut State| {
                            s.media.sheet = Some(Sheet::Send(owner.clone(), name.clone(), mic))
                        },
                    ),
                );
            }
        }
    }
    let path = item.path.clone();
    bar = bar.child(
        button(t, format!("media-copy-{index}"), "Copy path", "copy", false)
            .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(&path)),
    );
    if owner.current(s) {
        let path = item.path.clone();
        let target = owner.clone();
        if owner.chat(s) {
            bar = bar.child(
                button(
                    t,
                    format!("media-path-{index}"),
                    "Add path to draft",
                    "plus",
                    false,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if !target.current(s) || !target.chat(s) {
                        return;
                    }
                    s.media.dismiss();
                    crate::chat::insert(s, &path, tx);
                }),
            );
        } else {
            bar = bar.child(
                button(
                    t,
                    format!("media-path-{index}"),
                    "Paste path",
                    "terminal",
                    false,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if !target.current(s) {
                        return;
                    }
                    s.media.dismiss();
                    if let Err(e) =
                        crate::terminal::paste_snapshot(s, &target.host, &target.id, &path, tx)
                    {
                        s.error = Some(e);
                    }
                }),
            );
        }
    }
    let name = item.name.clone();
    let owner = owner.clone();
    entry.child(
        bar.child(spring()).child(
            button(t, format!("media-remove-{index}"), "", "trash", false)
                .label("Delete snapshot")
                .on_press(move |s: &mut State| {
                    s.media.sheet = Some(Sheet::Remove(owner.clone(), name.clone()))
                }),
        ),
    )
}

pub(super) fn render(s: &State, _width: f32) -> El {
    let t = &s.theme;
    let Some(history) = &s.media.history else {
        return note(t, "The sample has no saved snapshots.");
    };
    let mut options = line().w_full().scroll_x().key("media-project-threads");
    let active = s.active.as_deref();
    let mut threads = s
        .sessions
        .iter()
        .filter(|row| {
            row.project_id == history.owner.project
                && !row.archived
                && row.settled_at.is_none()
                && s.machine(&row.id) == history.owner.host
        })
        .collect::<Vec<_>>();
    threads.sort_by_key(|row| {
        (
            Some(row.id.as_str()) != active,
            std::cmp::Reverse(row.last_activity),
        )
    });
    for (i, row) in threads.into_iter().enumerate() {
        let target = Owner::new(s, row);
        let id = format!("media-thread-{i}");
        let title = if Some(row.id.as_str()) == active {
            "This thread"
        } else {
            &row.title
        };
        options = options.child(
            button(t, id, title, "chat", history.owner == target)
                .max_w(218.)
                .on_press(move |s: &mut State, tx: &mut Tx| history::load(s, target.clone(), tx)),
        );
    }
    let mut body=col().w_full().gap(10.)
        .child(note(t,"Select a thread in this project. Saved files live on the thread’s machine and are removed when the thread is settled."))
        .child(options).child(line().w_full()
            .child(fit(label(history.owner.title(s),14.,550.,t.text).truncate()))
            .child(label(history.owner.machine(s),11.,450.,t.dim))
            .child(button(t,"media-history-refresh","","refresh",false).label("Refresh snapshots")
                .on_press(|s:&mut State,tx:&mut Tx|if let Some(h)=&s.media.history{history::load(s,h.owner.clone(),tx);})));
    if let Some(error) = &history.error {
        body = body.child(label(error, 12., 500., t.error).wrap());
    }
    if history.loading || s.media.reading.is_some() {
        body = body.child(note(t, "Loading snapshots…"));
    } else if history.rows.is_empty() {
        body = body.child(note(t, "No snapshots saved for this thread."));
    }
    for (i, item) in history.rows.iter().enumerate() {
        body = body.child(row_for(s, &history.owner, item, i));
    }
    body
}
