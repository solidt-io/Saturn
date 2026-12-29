use super::*;
use crate::{
    Appearance,
    style::{c, icon, label, mono, spring},
};
use rune_ui::{Cx, El, Key, ScrollSpec, TextStyle, col, el, row, text_input};
mod library;
pub(super) mod review;

pub(super) fn line() -> El {
    row().center_y().gap(6.)
}
fn fit(node: El) -> El {
    node.min_w(0.).grow(1.).shrink()
}
fn note(t: &Appearance, text: impl Into<String>) -> El {
    label(text, 12., 400., t.muted).wrap()
}

pub(super) fn button(
    t: &Appearance,
    key: impl Into<String>,
    title: &str,
    glyph: &str,
    on: bool,
) -> El {
    let mut node = line()
        .key(key.into())
        .label(title.to_owned())
        .role("button")
        .focusable(true)
        .h(29.)
        .px(10.)
        .radius(9.)
        .center()
        .border(1., c(if on { t.ink } else { t.border }))
        .fill(c(if on { t.selected } else { t.button }))
        .hover(c(t.hover));
    if !glyph.is_empty() {
        node = node.child(icon(glyph, 14., if on { t.accent } else { t.muted }));
    }
    if !title.is_empty() {
        node = node.child(label(title, 12., 500., t.text).truncate());
    }
    node
}

fn status(t: &Appearance, title: &str, detail: &str, recording: bool) -> El {
    line()
        .child(
            el().size(8., 8.)
                .radius(4.)
                .fill(c(if recording { t.error } else { t.accent })),
        )
        .child(label(title, 13., 600., t.text))
        .child(label(detail, 12., 400., t.muted).max_w(360.).truncate())
}

fn tools(s: &State) -> El {
    let m = &s.media;
    let t = &s.theme;
    let source = m.source();
    let name = source.map_or("Choose a screen or window", |v| &v.title);
    let mut tools = line().child(
        button(t, "media-source", name, "camera", false)
            .max_w(248.)
            .on_press(|s: &mut State| s.media.sheet = Some(Sheet::Sources)),
    );
    if let Some(source) = source {
        tools = tools
            .child(
                button(t, "media-shoot", "Capture", "image", true)
                    .on_press(|s: &mut State, tx: &mut Tx| shot(s, Capture::Review, tx)),
            )
            .child(
                button(t, "media-select", "Area", "box", false)
                    .on_press(|s: &mut State, tx: &mut Tx| shot(s, Capture::Area, tx)),
            );
        if m.area.is_none() {
            let (title, mode) = if m.panel.as_ref().is_some_and(|o| o.chat(s))
                && s.preference("snap_after") != "keep"
            {
                ("Capture to draft", Capture::Attach)
            } else {
                ("Capture and keep", Capture::Keep)
            };
            tools = tools.child(
                button(t, "media-quick", title, "bolt", false)
                    .on_press(move |s: &mut State, tx: &mut Tx| shot(s, mode, tx)),
            );
        }
        if source.can_record() {
            if let Some(area) = m.area {
                tools = tools.child(
                    button(
                        t,
                        "media-clear-area",
                        &format!("{} × {}", area.w, area.h),
                        "x",
                        true,
                    )
                    .on_press(|s: &mut State| s.media.area = None),
                );
            }
            tools = tools
                .child(
                    button(
                        t,
                        "media-mic",
                        if m.mic { "Mic on" } else { "Mic off" },
                        "microphone",
                        m.mic,
                    )
                    .on_press(|s: &mut State| s.media.mic ^= true),
                )
                .child(
                    button(t, "media-record", "Record", "record", false)
                        .on_press(|s: &mut State| s.media.sheet = Some(Sheet::Record(false))),
                );
            if m.panel.as_ref().is_some_and(|o| o.chat(s)) {
                tools = tools.child(
                    button(t, "media-record-send", "Record for chat", "chat", false)
                        .on_press(|s: &mut State| s.media.sheet = Some(Sheet::Record(true))),
                );
            }
        }
    }
    let count = m.history.as_ref().map_or(0, |h| h.rows.len());
    tools = tools.child(
        button(
            t,
            "media-history",
            &format!("History · {count}"),
            "history",
            false,
        )
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.media.sheet = Some(Sheet::History);
            if let Some(owner) = s.media.panel.clone() {
                history::load(s, owner, tx);
            }
        }),
    );
    if !s.sample {
        tools = tools.child(button(t, "media-import", "Import", "folder", false).on_press(import));
    }
    #[cfg(target_os = "linux")]
    if !s.sample {
        tools = tools.child(
            button(
                t,
                "media-shortcuts",
                m.keys
                    .as_ref()
                    .map_or("Global controls", |keys| keys.label.as_str()),
                "keyboard",
                m.keys.is_some(),
            )
            .max_w(278.)
            .on_press(|s: &mut State| {
                if s.media.keys.take().is_none() {
                    s.media.keys = Some(portal::Keys::request(s.media.wake.clone()));
                }
            }),
        );
    }
    tools
        .child(spring())
        .child(
            button(t, "media-settings", "", "gear", false)
                .label("Snapshot settings")
                .on_press(|s: &mut State, tx: &mut Tx| crate::settings::open(s, "snapshots", tx)),
        )
        .child(
            button(t, "media-close", "", "x", false)
                .label("Close snapshots")
                .on_press(close),
        )
}

fn strip(t: &Appearance, key: &str, node: El) -> El {
    line()
        .key(key.to_string())
        .w_full()
        .h(46.)
        .px(12.)
        .scroll_x()
        .fill(c(t.elevated))
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(node)
}

fn band(t: &Appearance, key: &str) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .px(12.)
        .py(8.)
        .gap(4.)
        .fill(c(t.elevated))
        .border_sides([0., 0., 1., 0.], c(t.divider))
}

fn recording_bar(s: &State, record: &Recording, width: f32) -> El {
    let t = &s.theme;
    let state = if record.stopping {
        "Finishing recording…".into()
    } else if let Some(duration) = record.elapsed() {
        let elapsed = duration.as_secs();
        format!("Recording · {:02}:{:02}", elapsed / 60, elapsed % 60)
    } else {
        "Starting recording…".into()
    };
    let title = format!(
        "{} · {} · {}",
        if record.microphone {
            "Mic on"
        } else {
            "Mic off"
        },
        record.owner.title(s),
        record.source
    );
    let mut info = line()
        .w_full()
        .h(29.)
        .child(el().size(8., 8.).radius(4.).fill(c(t.error)))
        .child(label(state, 13., 600., t.text))
        .child(fit(label(title, 12., 400., t.muted).truncate()));
    let mut bar = band(t, "media-recording-bar");
    if record.stopping {
        return bar.child(info);
    }
    let shortcut = s.commands.hint("recording.stop");
    if !shortcut.is_empty() && (width >= 1040. || (480.0..820.0).contains(&width)) {
        info = info.child(mono(shortcut, 11., t.muted).max_w(136.).truncate());
    }
    // Keep Stop visible even if the user scrolled the source toolbar. On
    // narrow windows the controls wrap below the timer and the destination.
    let mut actions = line().child(
        button(
            t,
            "media-stop",
            if record.deliver {
                "Stop and send"
            } else {
                "Stop and save"
            },
            "stop",
            true,
        )
        .on_press(|s: &mut State| stop(s, false)),
    );
    if record.deliver {
        actions = actions.child(
            button(t, "media-stop-keep", "Keep only", "archive", false)
                .on_press(|s: &mut State| stop(s, true)),
        );
    }
    #[cfg(target_os = "linux")]
    {
        actions = actions.child(ink::button(s));
    }
    actions = actions
        .child(
            button(
                t,
                "media-mark",
                &format!("Mark · {}", record.marks.len()),
                "pin",
                false,
            )
            .on_press(mark),
        )
        .child(
            button(
                t,
                "media-discard-recording",
                if width < 550. { "" } else { "Discard" },
                "trash",
                false,
            )
            .label("Discard recording")
            .on_press(discard),
        );
    if width < 820. {
        bar = bar.child(info);
        info = actions.w_full().flex_wrap();
    } else {
        info = info.child(actions);
    }
    bar.child(info)
}

pub(crate) fn bar(s: &State, width: f32) -> Option<El> {
    let m = &s.media;
    let t = &s.theme;
    let mut root = col().w_full();
    let capture = if let Some(record) = &m.recording {
        root = root.child(recording_bar(s, record, width));
        None
    } else if let Some(countdown) = &m.countdown {
        let seconds = countdown
            .until
            .saturating_duration_since(Instant::now())
            .as_secs()
            + 1;
        Some(
            line()
                .child(status(
                    t,
                    &format!("Capturing in {seconds} s"),
                    &countdown.source.title,
                    false,
                ))
                .child(
                    button(t, "media-cancel-countdown", "Cancel", "x", false)
                        .on_press(|s: &mut State| s.media.countdown = None),
                ),
        )
    } else if let Some(job) = &m.work {
        Some(
            line()
                .child(status(
                    t,
                    "Preparing screenshot",
                    match job.mode {
                        Capture::Keep => "Saving to thread",
                        Capture::Attach => "Adding to draft",
                        _ => "Review before sharing",
                    },
                    false,
                ))
                .child(
                    button(t, "media-cancel-shot", "Cancel", "x", false)
                        .on_press(|s: &mut State| s.media.work = None),
                ),
        )
    } else if let Some(transfer) = &m.transfer {
        Some(if let Some(e) = &transfer.error {
            let left = transfer.remaining();
            line()
                .child(button(t, "media-retry", "Retry", "refresh", true).on_press(Transfer::retry))
                .child(mono(
                    format!("Expires in {}:{:02}", left / 60, left % 60),
                    12.,
                    t.muted,
                ))
                .child(
                    button(t, "media-drop-upload", "Discard", "trash", false)
                        .on_press(|s: &mut State| s.media.transfer = None),
                )
                .child(
                    label(format!("Upload failed · {e}"), 12., 500., t.error)
                        .max_w(400.)
                        .truncate(),
                )
                .child(
                    label(transfer.owner.title(s), 12., 400., t.muted)
                        .max_w(300.)
                        .truncate(),
                )
        } else {
            status(
                t,
                &format!(
                    "Uploading · {}%",
                    100 * transfer.offset / transfer.size.max(1)
                ),
                transfer.owner.title(s),
                false,
            )
        })
    } else if let Some(owner) = &m.sending {
        Some(status(
            t,
            "Preparing recording for chat",
            owner.title(s),
            false,
        ))
    } else if m.panel.is_some() && s.page.is_empty() {
        Some(tools(s))
    } else {
        None
    };
    let mut visible = capture.is_some() || m.recording.is_some();
    if let Some(node) = capture {
        let key = if m.transfer.is_some() {
            "media-upload-bar"
        } else {
            "media-bar"
        };
        root = root.child(if width < 1220. && !m.busy() {
            band(t, key).child(node.w_full().flex_wrap())
        } else {
            strip(t, key, node)
        });
    }
    let voice = &m.voice;
    let sound = if let Some(record) = &voice.dictation {
        let message = if record.task.is_none() {
            "Transcribing".into()
        } else if record.stopping {
            "Stopping microphone".into()
        } else {
            format!(
                "Dictating · {} / 60 s",
                record.start.elapsed().as_secs().min(60)
            )
        };
        let mut bar = line()
            .child(status(
                t,
                &message,
                record.owner.title(s),
                record.task.is_some(),
            ))
            .child(spring());
        if record.task.is_some() && !record.stopping {
            bar = bar.child(
                button(t, "media-dictation-stop", "Stop dictation", "stop", true)
                    .on_press(voice::toggle),
            );
        }
        Some(
            bar.child(
                button(t, "media-dictation-discard", "Discard", "x", false)
                    .on_press(|s: &mut State| s.media.voice.dictation = None),
            ),
        )
    } else if let Some(play) = &voice.speaking {
        Some(
            line()
                .child(status(
                    t,
                    "Reading aloud",
                    &format!("{} / {}", play.current, play.count),
                    false,
                ))
                .child(spring())
                .child(
                    button(
                        t,
                        "media-speech-pause",
                        if play.paused() { "Resume" } else { "Pause" },
                        "",
                        false,
                    )
                    .on_press(voice::pause),
                )
                .child(
                    button(
                        t,
                        "media-speech-rate",
                        &format!("{}×", voice.rate()),
                        "",
                        false,
                    )
                    .on_press(voice::speed),
                )
                .child(
                    button(t, "media-speech-stop", "Stop", "stop", true)
                        .on_press(|s: &mut State| s.media.voice.speaking = None),
                ),
        )
    } else {
        voice.movie.as_ref().map(|movie| {
            line()
                .child(status(t, "Playing recording", &movie.name, false))
                .child(spring())
                .child(
                    button(t, "media-player-stop", "Stop", "stop", true)
                        .on_press(|s: &mut State| s.media.voice.movie = None),
                )
        })
    };
    if let Some(node) = sound {
        root = root.child(strip(t, "media-audio", node));
        visible = true;
    }
    visible.then_some(root)
}

fn dismiss(s: &mut State, _tx: &mut Tx) {
    s.media.dismiss();
}

fn sources(s: &State) -> El {
    let t = &s.theme;
    let m = &s.media;
    let mut body=col().w_full().gap(9.)
        .child(note(t,"Select a local source. Everything visible in the selected area may appear, including notifications and other windows. Review your screenshot before sharing it."));
    if m.discover.is_some() {
        body = body.child(note(t, "Checking available sources…"));
    }
    if let Some(e) = &m.error {
        body = body.child(label(e, 12., 500., t.error).wrap());
    }
    for (i, source) in m.sources.iter().enumerate() {
        let selected = m.target == Some(i);
        let description = if source.can_record() {
            "Image and video"
        } else {
            "Screenshot"
        };
        let item = line()
            .key(format!("media-source-{i}"))
            .w_full()
            .h(44.)
            .px(12.)
            .focusable(true)
            .role("button")
            .label(source.title.clone())
            .radius(9.)
            .fill(c(if selected { t.selected } else { t.button }))
            .hover(c(t.hover))
            .child(icon(
                if selected { "check" } else { "camera" },
                16.,
                t.muted,
            ))
            .child(fit(label(&source.title, 13., 500., t.text).truncate()))
            .child(label(description, 11., 450., t.dim))
            .on_press(move |s: &mut State| {
                s.media.target = Some(i);
                s.media.area = None;
                s.media.dismiss();
            });
        body = body.child(item);
    }
    if !s.sample {
        body = body.child(
            line()
                .w_full()
                .child(
                    button(t, "media-refresh", "Refresh sources", "refresh", false)
                        .on_press(discover),
                )
                .child(spring())
                .child(
                    button(t, "media-open-image", "Import a picture", "folder", false)
                        .on_press(import),
                ),
        );
    }
    body
}

fn dictation(s: &State, owner: &Owner) -> El {
    let t = &s.theme;
    let host = if s.media.voice.remote {
        owner.host.as_str()
    } else {
        ""
    };
    let name = s
        .machines
        .iter()
        .find(|m| m.key == host)
        .map_or("Primary daemon", |m| m.name.as_str());
    let mut body=col().w_full().gap(12.)
        .child(note(t,format!("Record up to one minute from this computer’s microphone. On stop, audio goes to {name} for transcription. Review the text in the draft before sending it.")))
        .child(label(owner.title(s),14.,550.,t.text).truncate());
    if !owner.host.is_empty() {
        body = body.child(
            line()
                .w_full()
                .flex_wrap()
                .child(
                    button(
                        t,
                        "media-primary",
                        "Primary daemon",
                        "laptop",
                        !s.media.voice.remote,
                    )
                    .on_press(|s: &mut State| s.media.voice.remote = false),
                )
                .child(
                    button(
                        t,
                        "media-remote",
                        owner.machine(s),
                        "globe",
                        s.media.voice.remote,
                    )
                    .on_press(|s: &mut State| s.media.voice.remote = true),
                ),
        );
    }
    body.child(
        line().w_full().child(spring()).child(
            button(
                t,
                "media-dictation-start",
                "Start dictation",
                "microphone",
                true,
            )
            .on_press(voice::start),
        ),
    )
}

fn preview_record(s: &State, send: bool) -> El {
    let t = &s.theme;
    let Some(owner) = &s.media.panel else {
        return el();
    };
    let description = if send {
        "Stopping will send sampled frames and any requested narration to the agent in this thread. Saturn removes the video after delivery. Use Keep only to save without sending."
    } else {
        "Stopping will save the video with this thread’s snapshots. You can decide whether to share frames with the agent later."
    };
    let area = s.media.area.map_or("Full target".into(), |region| {
        format!("{} × {} px selected", region.w, region.h)
    });
    let source = s
        .media
        .source()
        .map_or("Unavailable", |source| source.title.as_str());
    let mut body=col().w_full().gap(12.)
        .child(label(source,13.,600.,t.text).wrap())
        .child(note(t,format!("{area} · {} fps · up to {} min · {}",s.number_preference("snap_fps",30),s.number_preference("snap_limit",5),if s.media.mic{"Microphone on"}else{"No microphone"})))
        .child(note(t,format!("{} · {}",owner.title(s),owner.machine(s))))
        .child(note(t,description))
        .child(label("Keep the selected area visible. Other windows and notifications may appear in the recording.",12.,500.,t.waiting).wrap());
    if s.media.voice.dictation.is_some() {
        return body.child(note(t, "Finish dictation before recording your screen."));
    }
    let shortcut = s.commands.hint("recording.stop");
    if !shortcut.is_empty() {
        body = body.child(note(
            t,
            format!("Press {shortcut} in Saturn to stop recording."),
        ));
    }
    body = body.child(
        line().w_full().child(spring()).child(
            button(
                t,
                "media-start-recording",
                "Start recording",
                "record",
                true,
            )
            .on_press(start_recording),
        ),
    );
    body
}

pub(crate) fn overlay(s: &State, cx: &Cx<State>) -> Option<El> {
    let (w, h) = cx.window_size();
    let t = &s.theme;
    let (title, glyph, width, content) = if let Some(owner) = &s.media.voice.prompt {
        ("Dictation", "microphone", 520., dictation(s, owner))
    } else {
        match s.media.sheet.as_ref()? {
            #[cfg(target_os = "linux")]
            Sheet::Drawing => ("Draw on recording", "pencil", 1200., ink::preview(s, w, h)),
            Sheet::Review(item) => (
                "Review screenshot",
                "image",
                1200.,
                review::render(s, item, w, h),
            ),
            Sheet::Sources => ("Snapshots", "camera", 620., sources(s)),
            Sheet::History => ("Snapshot history", "history", 840., library::render(s, w)),
            Sheet::Remove(owner, name) => (
                "Delete snapshot?",
                "trash",
                530.,
                library::confirm(s, owner, name, None),
            ),
            Sheet::Send(owner, name, mic) => (
                "Send recording to chat?",
                "chat",
                530.,
                library::confirm(s, owner, name, Some(*mic)),
            ),
            Sheet::Record(send) => (
                "Record the screen",
                "record",
                552.,
                preview_record(s, *send),
            ),
        }
    };
    let close = button(t, "media-dismiss", "", "x", false)
        .label("Cancel")
        .on_press(dismiss);
    let head = line()
        .w_full()
        .child(icon(glyph, 18., t.accent))
        .child(label(title, 17., 600., t.text))
        .child(spring())
        .child(close);
    let panel = col()
        .key("media-dialog")
        .role("dialog")
        .label(title)
        .modal_tx(true, dismiss)
        .on_key_preview(|s: &mut State, event, tx| {
            if event.key == Key::Escape {
                dismiss(s, tx);
                return true;
            }
            #[cfg(target_os = "linux")]
            if matches!(s.media.sheet, Some(Sheet::Drawing)) {
                return ink::key(s, event, tx);
            }
            if event.is_command('z')
                && tx.focused() != Some("media-note")
                && let Some(review) = s.media.review()
            {
                if event.mods.shift {
                    review.mark.redo();
                } else {
                    review.mark.undo();
                }
                return true;
            }
            false
        })
        .w((w - 32.).min(width))
        .max_h(h - 26.)
        .scroll(ScrollSpec::default())
        .padding(16.)
        .gap(14.)
        .radius(14.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(head)
        .child(content);
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(c(0x000000).alpha(0.58))
            .child(panel),
    )
}
