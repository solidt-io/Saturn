use super::*;
use crate::capture::{Input, Phase, Scanner, Voice};

pub(super) fn scanner(state: &Scanner, t: Ink) -> El {
    let mut body=col().w_full().gap(12.).child(label("Scan pairing code",21.,650.,t.text))
        .child(line("Hold one Saturn code in the frame. The camera stays local and stops before you review the machine.",15.,t.muted));
    if state.size.is_some() {
        body = body.child(
            el().w_full()
                .h(282.)
                .radius(14.)
                .fill(t.panel)
                .pixels_fit(&state.preview, rune_ui::SurfaceFit::Fit)
                .label("Camera preview"),
        );
    } else {
        body = body.child(line("Opening camera…", 15., t.accent));
    }
    body.child(button("camera-close", "Cancel scan", t, false, |s, _| {
        s.cancel_scan()
    }))
}

pub(super) fn controls(s: &State, v: &Voice, t: Ink, h: f32) -> El {
    let mut body = col()
        .key("voice-controls")
        .w_full()
        .max_h((h * 0.68).max(130.))
        .scroll(ScrollSpec::default())
        .gap(9.)
        .padding(14.)
        .radius(14.)
        .fill(t.panel);
    let name = match v.input {
        Input::Device => "this phone",
        Input::PhoneService => "the phone speech service",
        Input::Server => s.label(&v.transcriber),
    };
    let title = match v.phase {
        Phase::Offer => "Voice input".into(),
        Phase::Opening => "Opening microphone…".into(),
        Phase::Listening => format!("Listening · {} s", v.elapsed()),
        Phase::Stopping => "Stopping microphone…".into(),
        Phase::Transcribing => format!("Transcribing on {name}…"),
        Phase::Sending => "Sending this turn…".into(),
        Phase::Waiting => "Waiting for the agent…".into(),
        Phase::Speaking => "Reading the reply…".into(),
    };
    body = body.child(label(title, 17., 650., t.text));
    if v.phase == Phase::Offer {
        let mut sources = row().key("recognition-source").gap(6.).w_full().scroll_x();
        for (id, title, kind) in [
            ("paired", "Paired", Input::Server),
            ("device", "On device", Input::Device),
            ("online", "Phone service", Input::PhoneService),
        ] {
            sources = sources.child(button(
                &format!("recognition-{id}"),
                title,
                t,
                v.input == kind,
                move |s, _| s.voice_input(kind),
            ));
        }
        body = body.child(sources);
        if v.input == Input::Server
            && v.target
                .as_ref()
                .is_some_and(|target| target.machine.environment.is_some())
        {
            let direct = v.transcriber.environment.is_none();
            body = body.child(
                row()
                    .gap(8.)
                    .w_full()
                    .scroll_x()
                    .child(button("transcribe-hub", "Hub", t, direct, |s, _| {
                        s.voice_destination(true)
                    }))
                    .child(button(
                        "transcribe-linked",
                        "Session machine",
                        t,
                        !direct,
                        |s, _| s.voice_destination(false),
                    )),
            );
        }
        let note = match v.input {
            Input::Device => {
                "Requires an installed language. Audio stays on the phone.".to_string()
            }
            Input::PhoneService => {
                "Your phone’s speech provider may receive microphone audio for this conversation."
                    .into()
            }
            Input::Server => {
                format!("Up to one minute of microphone audio goes to {name} for transcription.")
            }
        };
        body = body
            .child(line(
                note,
                14.,
                if v.input == Input::PhoneService {
                    t.amber
                } else {
                    t.muted
                },
            ))
            .child(button(
                "dictate-daemon",
                "Dictate to draft",
                t,
                true,
                |s, _| s.begin_voice(false),
            ));
        if let Some(target) = &v.target {
            body=body.child(line(format!("Conversation mode sends spoken turns to this chat on {}, reads replies aloud, then listens again. Stop before leaving the phone unattended.",s.label(&target.machine)),14.,t.amber))
                .child(button("start-voice","Start hands-free conversation",t,false,|s,_|s.begin_voice(true)));
        }
    } else {
        if !v.heard.is_empty() {
            body = body.child(line(&v.heard, 15., t.muted).wrap_anywhere());
        }
        if v.phase == Phase::Listening {
            body = body.child(button(
                "end-voice",
                if v.hands_free {
                    "Send spoken turn"
                } else {
                    "Stop and transcribe"
                },
                t,
                true,
                |s, _| s.end_voice(),
            ));
        }
        if matches!(v.phase, Phase::Waiting | Phase::Speaking) {
            body = body.child(button("cut-in", "Interrupt and talk", t, false, |s, _| {
                s.cut_in()
            }));
        }
    }
    body.child(button(
        "close-voice",
        if v.hands_free {
            "End conversation"
        } else {
            "Cancel"
        },
        t,
        false,
        |s, _| s.cancel_voice(),
    ))
}
