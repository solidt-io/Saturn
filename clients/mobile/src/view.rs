//! Bundled phone navigation and tablet split layout.
mod capture;
mod chat;
mod models;
mod release;
mod review;
mod tools;
use super::*;
use rune_ui::{
    Color, Cx, El, Icon, ScrollSpec, TextStyle, col, el, icon, row, secret_input, text, text_input,
};

#[derive(Clone, Copy)]
struct Ink {
    bg: Color,
    panel: Color,
    raised: Color,
    code: Color,
    text: Color,
    muted: Color,
    accent: Color,
    on_accent: Color,
    green: Color,
    amber: Color,
    red: Color,
}

impl Ink {
    fn new(dark: bool) -> Self {
        let c = |d, l| Color::srgb(if dark { d } else { l });
        Self {
            bg: c(0x101117, 0xfafafd),
            panel: c(0x191a23, 0xffffff),
            raised: c(0x232531, 0xeeeef6),
            code: c(0x0b0c11, 0xf3f4f9),
            text: c(0xf6f5fc, 0x171724),
            muted: c(0xa6a7bb, 0x565971),
            accent: c(0xb7afff, 0x5949c8),
            on_accent: c(0x1e1846, 0xffffff),
            green: c(0x67daba, 0x057854),
            amber: c(0xffbf84, 0x985100),
            red: c(0xff92a2, 0xb32c43),
        }
    }
}

macro_rules! symbol {
    ($name:ident, $body:literal) => {
        static $name: Icon = Icon {name:stringify!($name), view:24.,
            body:concat!(r#"<g stroke="currentColor" stroke-width="1.7" fill="none" stroke-linecap="round" stroke-linejoin="round">"#,$body,"</g>")};
    };
}
symbol!(
    SATURN,
    r#"<circle cx="12" cy="12" r="7"/><path d="M5 11C-6 22 12 16 19 10C25 5 21 5 16 6"/>"#
);
symbol!(
    MORE,
    r#"<circle cx="5" cy="12" r="1.25"/><circle cx="12" cy="12" r="1.25"/><circle cx="19" cy="12" r="1.25"/>"#
);
symbol!(BACK, r#"<path d="M15 5l-7 7 7 7"/>"#);
symbol!(
    COMPOSE,
    r#"<path d="M11 5H5a2 2 0 00-2 2v12a2 2 0 002 2h12a2 2 0 002-2v-6M9 15l4-1 8-8-3-3-8 8-1 4Z"/>"#
);
symbol!(
    COMPUTER,
    r#"<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8M12 17v4"/>"#
);
symbol!(ARROW, r#"<path d="M12 19V5M5 12l7-7 7 7"/>"#);
symbol!(
    MIC,
    r#"<rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 11a7 7 0 0014 0M12 18v4M9 22h6"/>"#
);
symbol!(
    SPEAKER,
    r#"<path d="M3 9h4l5-5v16l-5-5H3zM16 8a6 6 0 010 8M19 5a10 10 0 010 14"/>"#
);
symbol!(
    STOP,
    r#"<rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor"/>"#
);
symbol!(
    PHOTO,
    r#"<rect x="3" y="4" width="18" height="16" rx="3"/><circle cx="9" cy="9" r="1.4"/><path d="M4 17l5-4 3 2 4-5 5 6"/>"#
);

fn label(value: impl Into<String>, size: f32, weight: f32, color: Color) -> El {
    text(value.into())
        .font(TextStyle::new(size, weight))
        .color(color)
}
fn line(value: impl Into<String>, size: f32, color: Color) -> El {
    label(value, size, 400., color)
        .w_full()
        .wrap()
        .wrap_anywhere()
}
fn flex() -> El {
    el().grow(1.)
}
fn rule(t: Ink) -> El {
    el().h(1.).w_full().fill(t.muted.alpha(0.13))
}
fn surface() -> El {
    col().grow(1.).min_h(0.).min_w(0.).shrink()
}
fn scroll(key: &str) -> El {
    surface()
        .key(key.to_string())
        .w_full()
        .scroll(ScrollSpec::default())
}
fn press(
    key: impl Into<String>,
    title: impl Into<String>,
    t: Ink,
    tap: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key.into())
        .label(title.into())
        .role("button")
        .focusable(true)
        .items_center()
        .min_h(46.)
        .radius(12.)
        .hover(t.accent.alpha(0.11))
        .on_press(tap)
}
fn button(
    key: &str,
    title: &str,
    t: Ink,
    primary: bool,
    tap: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    press(key, title, t, tap)
        .px(14.)
        .center()
        .fill(if primary { t.accent } else { t.raised })
        .child(label(
            title,
            15.,
            600.,
            if primary { t.on_accent } else { t.text },
        ))
}
fn glyph(
    key: &str,
    title: &str,
    image: &'static Icon,
    t: Ink,
    tap: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    press(key, title, t, tap)
        .w(46.)
        .center()
        .child(icon(image, 21.).color(t.accent))
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    let t = Ink::new(match s.saved.preferences.theme.as_str() {
        "light" => false,
        "dark" => true,
        _ => cx.system_dark(),
    });
    let [top, right, bottom, left] = cx.safe_area();
    let (width, height) = cx.window_size();
    let available = (
        width - left - right,
        height - top - bottom.max(cx.keyboard_inset()),
    );
    let split = available.0 >= 740. && matches!(s.page, Page::Sessions | Page::Chat);
    let mut root = col()
        .key("saturn")
        .w_full()
        .h_full()
        .fill(t.bg)
        .pt(top)
        .pr(right)
        .pb(bottom.max(cx.keyboard_inset()))
        .pl(left);
    if let Some(error) = s.storage_error {
        root = root.child(line(error, 14., t.red).padding(10.));
    }
    if let Some(message) = &s.message {
        root = root.child(
            press("dismiss", "Dismiss message", t, |s, _| s.message = None)
                .w_full()
                .padding(10.)
                .fill(t.raised)
                .child(line(message, 14., t.amber)),
        );
    }
    if !s.unlocked {
        if s.storage_error.is_some() && s.jobs.is_some() {
            return root.child(surface().center().child(button(
                "retry-unlock",
                "Retry secure storage",
                t,
                true,
                |s, _| {
                    if let Some(jobs) = &s.jobs {
                        s.storage_error = None;
                        jobs.retry();
                    }
                },
            )));
        }
        return root.child(
            surface()
                .center()
                .child(label("Opening Saturn…", 16., 500., t.muted)),
        );
    }
    let body = if split {
        let detail = if s.page == Page::Chat {
            chat::thread(s, t, true, available.1)
        } else {
            surface()
                .key("choose")
                .center()
                .gap(12.)
                .child(icon(&SATURN, 44.).color(t.accent))
                .child(label("Select a conversation", 19., 600., t.text))
        };
        row()
            .key("tablet")
            .w_full()
            .grow(1.)
            .min_h(0.)
            .shrink()
            .child(col().w(310.).h_full().fill(t.panel).child(sessions(s, t)))
            .child(el().w(1.).h_full().fill(t.muted.alpha(0.15)))
            .child(detail)
    } else {
        match s.page {
            Page::Sessions => sessions(s, t),
            Page::Workspace => tools::render(s, t, available.0),
            Page::Chat => chat::thread(s, t, false, available.1),
            Page::Machines => machines(s, t),
            Page::Connect => connect(s, t),
            Page::New => new_chat(s, t),
            Page::Review => review::board(s, t, available.0),
        }
    };
    root.child(body)
}

fn header(title: &str, t: Ink) -> El {
    row()
        .w_full()
        .min_h(56.)
        .items_center()
        .gap(3.)
        .px(6.)
        .child(glyph("back", "Back", &BACK, t, |s, tx| {
            tx.blur();
            s.back();
        }))
        .child(label(title, 19., 650., t.text).shrink().truncate())
}

fn sessions(s: &State, t: Ink) -> El {
    let connected = s
        .current()
        .is_some_and(|m| m.connection == Connection::Ready);
    let machine = s.machine.as_ref().map_or("Machines", |m| s.label(m));
    let head = row()
        .items_center()
        .w_full()
        .px(10.)
        .h(60.)
        .child(
            press("machines", "Choose machine", t, |s, _| {
                s.page = Page::Machines
            })
            .gap(9.)
            .px(6.)
            .shrink()
            .min_w(0.)
            .child(icon(&SATURN, 28.).color(t.accent))
            .child(
                col()
                    .gap(1.)
                    .shrink()
                    .min_w(0.)
                    .child(label("Saturn", 18., 680., t.text))
                    .child(
                        label(
                            machine,
                            12.,
                            500.,
                            if connected { t.green } else { t.amber },
                        )
                        .shrink()
                        .truncate(),
                    ),
            ),
        )
        .child(flex())
        .child(glyph("workspace", "Workspace", &MORE, t, |s, _| {
            s.workspace()
        }))
        .child(glyph("new", "New conversation", &COMPOSE, t, |s, _| {
            s.new_chat()
        }));
    let mut panel = surface()
        .key("sessions")
        .w_full()
        .child(head)
        .child(rule(t));
    let mut list = scroll("session-list").padding(12.).gap(6.);
    if !connected {
        list = list.child(
            line(
                "Offline · Saved drafts remain on this device.",
                14.,
                t.amber,
            )
            .padding(8.),
        );
    }
    if let Some(state) = s.current() {
        let mut threads: Vec<_> = state
            .sessions
            .values()
            .filter(|v| v.view == "chat" && !v.archived)
            .collect();
        threads.sort_by_key(|session| std::cmp::Reverse(session.last_activity));
        let waiting = threads
            .iter()
            .filter(|session| {
                state
                    .live
                    .get(&session.id)
                    .is_some_and(|status| !status.approvals.is_empty())
            })
            .count();
        let working = threads
            .iter()
            .filter(|session| {
                state
                    .live
                    .get(&session.id)
                    .is_some_and(|status| status.busy && status.approvals.is_empty())
            })
            .count();
        list = list.child(
            row()
                .gap(12.)
                .py(8.)
                .px(5.)
                .child(label(format!("{waiting} need you"), 13., 600., t.amber))
                .child(label(format!("{working} working"), 13., 600., t.green)),
        );
        if threads.is_empty() && connected {
            list =
                list.child(line("Start a conversation to see it here.", 15., t.muted).padding(8.));
        }
        for thread in threads {
            let target = state.machine.session(&thread.id);
            let name = state
                .projects
                .get(&thread.project_id)
                .map_or("Project", |p| &p.name);
            let status = state.live.get(&thread.id);
            let (badge, color) = if status.is_some_and(|v| !v.approvals.is_empty()) {
                ("Needs you", t.amber)
            } else if status.is_some_and(|v| v.busy) {
                ("Working", t.green)
            } else if !s.saved.draft(&target).is_empty() {
                ("Draft", t.accent)
            } else {
                ("Idle", t.muted)
            };
            let active = s.active() == Some(&target);
            let detail = thread
                .branch
                .as_deref()
                .or(thread.agent.as_deref())
                .unwrap_or("Chat");
            let title = format!("{} · {} · {badge}", name, thread.title);
            list = list.child(
                press(format!("thread-{}", thread.id), title, t, move |s, tx| {
                    tx.blur();
                    s.open(target.clone())
                })
                .w_full()
                .padding(13.)
                .fill(if active {
                    t.accent.alpha(0.16)
                } else {
                    t.panel
                })
                .child(
                    col()
                        .w_full()
                        .gap(6.)
                        .child(
                            row()
                                .w_full()
                                .gap(8.)
                                .items_center()
                                .child(label(name, 12., 600., t.accent).shrink().truncate())
                                .child(flex())
                                .child(el().size(6., 6.).radius(3.).fill(color))
                                .child(label(badge, 12., 550., color)),
                        )
                        .child(label(&thread.title, 16., 590., t.text).w_full().truncate())
                        .child(label(detail, 13., 400., t.muted).w_full().truncate()),
                ),
            );
        }
    }
    if connected && s.current().is_some_and(|m| !m.projects.is_empty()) {
        list = list.child(
            button("review-project", "Project design", t, false, |s, tx| {
                tx.blur();
                s.open_review();
            })
            .w_full(),
        );
    }
    panel = panel.child(list);
    panel
}

fn machines(s: &State, t: Ink) -> El {
    use crate::alerts::Mode;
    let mut list = scroll("paired-machines").padding(16.).gap(9.);
    for machine in &s.machines {
        let id = machine.machine.clone();
        let label_text = s.label(&machine.machine);
        let connects = id.environment.is_some();
        let remove = id.pairing.clone();
        let active = machine.connection == Connection::Ready;
        let detail = if connects {
            s.saved
                .profiles
                .iter()
                .find(|p| p.id == remove)
                .map(|p| format!("Via {}", p.name))
                .unwrap_or_default()
        } else {
            format!("{:?}", machine.connection)
        };
        let mut entry = row().w_full().items_center().gap(8.).child(
            press(format!("route-{id:?}"), label_text, t, move |s, _| {
                s.switch(id.clone())
            })
            .grow(1.)
            .shrink()
            .gap(11.)
            .padding(10.)
            .fill(t.panel)
            .child(icon(&COMPUTER, 22.).color(if active { t.green } else { t.muted }))
            .child(
                col()
                    .gap(3.)
                    .shrink()
                    .child(label(label_text, 16., 600., t.text).truncate())
                    .child(label(detail, 13., 400., t.muted).truncate()),
            ),
        );
        if !connects {
            let confirm = s.forget.as_ref() == Some(&remove);
            entry = entry.child(button(
                &format!("forget-{remove}"),
                if confirm { "Confirm" } else { "Forget" },
                t,
                false,
                move |s, _| s.remove(&remove),
            ));
        }
        list = list.child(entry);
    }
    if s.forget.is_some() {
        list=list.child(line("Forgetting removes this pairing and its local drafts. Remote conversations keep running.",14.,t.amber));
    }
    if cfg!(any(target_os = "android", target_os = "ios", test)) {
        list = list.child(rule(t)).child(label("Notifications", 18., 650., t.text))
            .child(line("Receive alerts for paired machines and their linked environments. Previews are off by default.", 14., t.muted));
        if s.alerts.pending.is_some() {
            list = list.child(line("Waiting for permission…", 14., t.muted));
        } else if s.saved.mode == Mode::Off {
            if cfg!(target_os = "android") {
                list = list
                    .child(button(
                        "direct",
                        "Use a direct connection",
                        t,
                        false,
                        |s, _| s.enable_alerts(Mode::Direct),
                    ))
                    .child(line(
                        "Keeps a connection open while Saturn is in the task list.",
                        13.,
                        t.muted,
                    ))
                    .child(button("push", "Set up UnifiedPush", t, false, |s, _| {
                        s.enable_alerts(Mode::Unified)
                    }));
            } else {
                list = list.child(button(
                    "apns",
                    "Enable Apple notifications",
                    t,
                    false,
                    |s, _| s.enable_alerts(Mode::Apple),
                ));
            }
        } else {
            let detail = match s.saved.mode {
                Mode::Direct => "Direct connection enabled".to_owned(),
                _ => format!(
                    "Registered on {} of {} paired machines",
                    s.saved.registrations.len(),
                    s.clients.len()
                ),
            };
            let policy = s.saved.preferences.alerts;
            let name = s
                .machine
                .as_ref()
                .and_then(|m| s.saved.profiles.iter().find(|p| p.id == m.pairing))
                .map_or("selected machine", |p| p.name.as_str());
            list = list
                .child(line(detail, 14., t.muted))
                .child(button(
                    "approval-alerts",
                    "Waiting for approval",
                    t,
                    policy.approvals,
                    |s, _| s.set_alert_policy(|p| p.approvals ^= true),
                ))
                .child(button(
                    "done-alerts",
                    "Completed turns",
                    t,
                    policy.done,
                    |s, _| s.set_alert_policy(|p| p.done ^= true),
                ))
                .child(button(
                    "alert-previews",
                    if policy.previews {
                        "Hide previews"
                    } else {
                        "Show message previews"
                    },
                    t,
                    policy.previews,
                    |s, _| {
                        if s.saved.preferences.alerts.previews {
                            s.set_alert_policy(|p| p.previews = false);
                        } else {
                            s.alerts.confirm_previews = true;
                        }
                    },
                ));
            if s.alerts.confirm_previews {
                list=list.child(line("Message excerpts can appear on the lock screen and pass through the selected delivery service.",14.,t.amber))
                    .child(button("confirm-previews","Enable previews",t,true,|s,_|s.set_alert_policy(|p|p.previews=true)))
                    .child(button("cancel-previews","Keep private",t,false,|s,_|s.alerts.confirm_previews=false));
            }
            list = list
                .child(button(
                    "test-alert",
                    &format!("Send test · {name}"),
                    t,
                    false,
                    |s, _| s.test_alert(),
                ))
                .child(button(
                    "disable-alerts",
                    "Turn off notifications",
                    t,
                    false,
                    |s, _| s.enable_alerts(Mode::Off),
                ));
        }
    }
    if cfg!(target_os = "android") {
        list = release::controls(s, t, list);
    }
    surface()
        .child(header("Machines", t))
        .child(
            list.child(button("pair", "Pair a machine", t, true, |s, _| {
                s.page = Page::Connect
            })),
        )
}

fn connect(s: &State, t: Ink) -> El {
    let mut panel = surface().key("pairing");
    if !s.clients.is_empty() {
        panel = panel.child(header("Pair a machine", t));
    }
    let mut form = col()
        .key(if s.capture.scanner.is_some() {
            "camera-form"
        } else if s.offer.is_some() {
            "pair-review"
        } else {
            "pair-form"
        })
        .w_full()
        .max_w(470.)
        .gap(14.)
        .padding(22.)
        .child(icon(&SATURN, 54.).color(t.accent))
        .child(label("Connect to Saturn", 26., 680., t.text));
    if let Some(scanner) = &s.capture.scanner {
        form = form.child(capture::scanner(scanner, t));
    } else if let Some(offer) = &s.offer {
        form = form
            .child(line("Only connect to a machine you trust.", 16., t.muted))
            .child(
                line(offer.endpoint(), 16., t.text)
                    .padding(14.)
                    .radius(12.)
                    .fill(t.panel),
            )
            .child(button("confirm-pair", "Connect", t, true, |s, _| {
                s.confirm_pairing()
            }))
            .child(button("cancel-pair", "Cancel", t, false, |s, _| {
                s.offer = None
            }));
    } else {
        form=form.child(line("Run saturn pair on your computer. Scan the code with your phone’s camera or paste the private link below.",16.,t.muted))
            .child(secret_input(&s.pair_text,TextStyle::new(16.,400.)).key("pair-input")
                .label("Private pairing link").placeholder("saturn://pair?…",t.muted).color(t.text)
                .w_full().h(54.).padding(14.).fill(t.raised).radius(13.)
                .on_secret_edit(|s:&mut State| &mut s.pair_text))
            .child(button("preview-pair","Review machine",t,true,|s,tx|{tx.blur();s.preview_pairing()}))
            .child(button("scan-pair","Scan QR from a photo",t,false,|s,tx|s.pick_code(tx)));
        if cfg!(any(target_os = "android", target_os = "ios", test)) {
            form = form.child(button(
                "camera-open",
                "Scan with camera",
                t,
                false,
                |s, tx| {
                    tx.blur();
                    s.camera();
                },
            ));
        }
        if cfg!(target_os = "android") && s.clients.is_empty() {
            form = form.child(button(
                "recover",
                if s.native.recovery.is_some() {
                    "Recovering…"
                } else {
                    "Recover saved machines"
                },
                t,
                false,
                |s, _| s.recover(),
            ));
        }
    }
    panel.child(scroll("pair-scroll").pt(22.).items_center().child(form))
}

fn new_chat(s: &State, t: Ink) -> El {
    let mut form = scroll("new-form").padding(16.).gap(11.);
    if let Some(m) = s.current() {
        form = form.child(label("Project", 14., 600., t.muted));
        if let Some(summary) = &s.new.summary {
            form = form.child(line(
                format!(
                    "Summary attached · {}",
                    summary["title"].as_str().unwrap_or_default()
                ),
                14.,
                t.accent,
            ));
        }
        for project in m.projects.values() {
            if s.new.summary.is_some() && s.new.project != project.id {
                continue;
            }
            let id = project.id.clone();
            form = form.child(button(
                &format!("project-{id}"),
                &project.name,
                t,
                s.new.project == id,
                move |s, _| s.new.project = id.clone(),
            ));
        }
        form = models::editor(s, m, t, form);
    }
    form = form
        .child(
            text_input(&s.new.model, TextStyle::new(16., 400.))
                .key("model")
                .label("Model")
                .single_line()
                .placeholder("Default model", t.muted)
                .color(t.text)
                .padding(12.)
                .fill(t.panel)
                .radius(12.)
                .h(48.)
                .on_edit(|s: &mut State| &mut s.new.model),
        )
        .child(
            text_input(&s.new.prompt, TextStyle::new(16., 400.))
                .key("prompt")
                .label("Initial prompt")
                .wrap()
                .placeholder("What should the agent work on?", t.muted)
                .color(t.text)
                .padding(12.)
                .fill(t.panel)
                .radius(12.)
                .h(120.)
                .on_edit(|s: &mut State| &mut s.new.prompt),
        );
    let mut access = row().key("access-levels").w_full().gap(6.).scroll_x();
    for (value, label) in [
        ("", "Ask first"),
        ("readonly", "Read only"),
        ("auto", "Auto"),
        ("full", "Full access"),
    ] {
        if !s.selected_agent().is_some_and(|agent| agent.access(value)) {
            continue;
        }
        access = access.child(button(
            &format!("access-{value}"),
            label,
            t,
            s.new.access == value,
            move |s, _| s.new.access = value.into(),
        ));
    }
    form=form.child(access).child(line(match s.new.access.as_str(){
        "readonly"=>"The agent can inspect the workspace without editing it.",
        "full"=>"Full access allows commands without individual approval. Only choose this for trusted work.",
        "auto"=>"The agent decides when to request additional approval.",
        _=>"Review requests from the agent before granting access.",
    },14.,t.muted).key("access-help"));
    if s.check_access().is_ok() && !s.new.project.is_empty() {
        form = form.child(button(
            "start",
            if s.new.busy {
                "Starting…"
            } else {
                "Start chat"
            },
            t,
            true,
            |s, tx| {
                tx.blur();
                s.create()
            },
        ));
    } else {
        form = form.child(
            line(
                s.check_access()
                    .err()
                    .unwrap_or("Select a project and an installed chat agent."),
                14.,
                t.amber,
            )
            .key("new-chat-problem"),
        );
    }
    surface().child(header("New conversation", t)).child(form)
}
