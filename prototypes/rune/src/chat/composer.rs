use super::*;


#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Resume,
    Compact,
    Suggestions,
    Access,
    Model,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Send,
    Queue,
    StopAndSend,
    Steer,
}

impl Action {
    fn for_draft(s: &State, thread: &Thread) -> Self {
        if thread.held || thread.paused {
            return Self::Queue;
        }
        if !thread.busy {
            return if thread.queue.is_empty() {
                Self::Send
            } else {
                Self::Queue
            };
        }
        if s.preference("while_busy") != "steer" {
            return Self::Queue;
        }
        if models::can_steer(s) {
            if thread.queue.is_empty() && !thread.plan {
                Self::Steer
            } else {
                Self::Queue
            }
        } else {
            Self::StopAndSend
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::Queue => "Queue",
            Self::StopAndSend => "Stop and send",
            Self::Steer => "Steer",
        }
    }

    fn run(self, s: &mut State, id: &str) {
        match self {
            Self::Send => flush(s, id),
            Self::Queue => {}
            Self::StopAndSend => tell(s, "chat.interrupt", json!({})),
            Self::Steer => attachments::submit(s, id),
        }
    }
}

pub(super) fn submit(s: &mut State, tx: &mut Tx) {
    submit_inner(s,None,tx)
}

fn submit_inner(s:&mut State,expanded:Option<String>,tx:&mut Tx){
    let Some(id) = s.active.clone() else {
        return;
    };
    let Some(thread) = current(s) else {
        return;
    };
    if thread.sending || (thread.draft.text.trim().is_empty() && thread.citations.is_empty() && thread.attachments.is_empty()) {
        return;
    }
    if !s.sample && !s.machines.iter().any(|m|m.key==s.machine(&id) && m.online){
        current_mut(s).warning=Some("Machine offline. Your draft is still here.".into());
        return;
    }
    if expanded.is_none() && handoff::main_chat(s).is_some() && handoff::command(&thread.draft.text).is_some(){
        if !thread.attachments.is_empty() || !thread.citations.is_empty(){
            current_mut(s).warning=Some("Handoff only transfers text. Remove attachments first.".into());
            return;
        }
        let command=thread.draft.text.clone();
        handoff::open(s,Some(command),tx);
        return;
    }
    if thread.pending_choice.is_some(){models::hold(s);return;}
    if thread.plan && !plan::allowed(s) {
        current_mut(s).warning=Some("Choose Claude, Codex or Pi in a writable chat for planning.".into());
        return;
    }
    let draft=conversation::compose(thread);
    if expanded.is_none() && links::candidate(&draft){
        let Some(row)=s.active() else{return};
        let identity=(s.chat.generation,row.created_at,row.agent.clone(),row.model.clone(),row.access,thread.plan,thread.fresh);
        let attachments=thread.attachments.clone();
        let machine=s.machine(&id).to_owned();
        let name=format!("{} · {}",if machine.is_empty(){"Local"}else{&machine},row.title);
        return links::review(s,draft.clone(),name,tx,move |s,prompt,tx|{
            let valid=s.active().zip(current(s)).is_some_and(|(row,t)|{
                row.id==id && s.machine(&id)==machine && conversation::compose(t)==draft
                && attachments::same(&t.attachments,&attachments)
                && identity==(s.chat.generation,row.created_at,row.agent.clone(),row.model.clone(),row.access,t.plan,t.fresh)
            });
            if valid{submit_inner(s,Some(prompt),tx);}else{s.error=Some("The destination chat changed. Review the draft again.".into());}
        });
    }
    if thread.fresh {
        fresh::submit(s,expanded.unwrap_or_else(||draft.clone()),draft,tx);
        return;
    }
    let action = Action::for_draft(s, thread);
    let expected=s.active().map(ChatTarget::from);
    s.chat.menu = None;
    let thread = current_mut(s);
    thread.queue.push_back(Queued {
        expected,
        text: expanded.unwrap_or(draft),
        plan: thread.plan,
        attachments: std::mem::take(&mut thread.attachments),
    });
    thread.draft.replace_text("");
    thread.citations.clear();
    thread.reattach=false;
    thread.recalled = None;
    thread.preview = false;
    conversation::reset(s);
    action.run(s, &id);
    scroll_to_end(tx);
    focus(tx);
}

fn edit_queued(s:&mut State,i:usize,tx:&mut Tx) {
    let thread=current_mut(s);
    if thread.sending {return;}
    if !thread.draft.text.is_empty() || !thread.citations.is_empty() || !thread.attachments.is_empty() {
        thread.warning=Some("Save or send your current draft before editing the queued message.".into());
        return;
    }
    let Some(message)=thread.queue.remove(i) else{return};
    thread.draft.replace_text(visible_prompt(&message.text));
    thread.plan=message.plan;
    thread.attachments=message.attachments;
    thread.preview=false;
    thread.recalled=None;
    thread.reattach=false;
    thread.held=false;
    thread.paused=!thread.queue.is_empty();
    thread.warning=None;
    focus(tx);
}

fn send_now(s: &mut State, index: usize) {
    let Some(id) = s.active.clone() else {
        return;
    };
    let steer = models::can_steer(s);
    let thread = current_mut(s);
    if thread.sending {
        return;
    }
    let Some(msg) = thread.queue.remove(index) else {
        return;
    };
    let action = if !thread.busy {
        Action::Send
    } else if steer && !msg.plan {
        Action::Steer
    } else {
        Action::StopAndSend
    };
    thread.queue.push_front(msg);
    thread.held = false;
    thread.paused = false;
    action.run(s, &id);
}

fn show(which: Menu) -> impl Fn(&mut State, &mut Tx) {
    move |s, tx| {
        s.chat.menu = (s.chat.menu != Some(which)).then_some(which);
        if s.chat.menu == Some(Menu::Model) {
            models::open(s,tx);
        }
    }
}

fn popup(s: &State, thread: &Thread, which: Menu) -> El {
    let t = &s.theme;
    let right = matches!(which, Menu::Resume | Menu::Model);
    let offset = if matches!(which, Menu::Resume | Menu::Compact) {
        151.
    } else {
        45.
    };
    let mut menu = col()
        .key("chat-popup")
        .on_key_preview(|s: &mut State, key: &rune_ui::KeyEvent, tx: &mut Tx| {
            if key.key == rune_ui::Key::Escape {
                s.chat.menu = None;
                focus(tx);
                true
            } else {
                false
            }
        })
        .pin(
            (!right).then_some(0.),
            None,
            right.then_some(0.),
            Some(offset),
        )
        .w(257.)
        .max_w_full()
        .padding(7.)
        .gap(2.)
        .radius(11.)
        .fill(c(t.panel))
        .border(1., c(t.border));
    let entry = |id: &str, title: &str| {
        button(format!("chat-menu-{id}"), title, t)
            .justify_start()
            .w_full()
            .child(label(title, t.small_font, 400., t.text).shrink().truncate())
    };
    let hint = |value: &str| label(value, t.small_font, 400., t.muted).wrap().padding(6.);
    match which {
        Menu::Resume => {
            for (value, title) in [
                ("off", "Auto-resume off"),
                ("once", "Resume once"),
                ("night", "Night mode · repeat"),
            ] {
                menu = menu.child(entry(value, title).on_press(move |s: &mut State| {
                    s.chat.menu = None;
                    limits::resume(s,Some(value));
                }));
            }
        }
        Menu::Compact => {
            menu = menu
                .child(hint(
                    "Summarize earlier messages? This uses tokens and may omit details.",
                ))
                .child(
                    entry("compact", "Compact context").on_press(|s: &mut State| {
                        s.chat.menu = None;
                        if current(s).is_some_and(|thread|!thread.busy) && models::available(s,"compact") {
                            tell(s, "chat.compact", json!({}));
                        }
                    }),
                )
                .child(entry("cancel", "Cancel").on_press(|s:&mut State|s.chat.menu=None))
        }
        Menu::Suggestions => {
            menu = menu
                .child(hint(
                    "Use extra agent quota to suggest a follow-up after each reply?",
                ))
                .child(
                    entry(
                        "suggestions",
                        if thread.hints {
                            "Turn off suggestions"
                        } else {
                            "Enable suggestions"
                        },
                    )
                    .on_press(|s: &mut State| {
                        s.chat.menu = None;
                        let enabled = !current_mut(s).hints;
                        request(
                            s,
                            "chat.suggestions",
                            json!({"enabled":enabled}),
                            move |s, _, _| current_mut(s).hints = enabled,
                        );
                    }),
                )
        }
        Menu::Access => {
            for (value, title) in [
                ("ask", "Ask before commands"),
                ("auto", "Auto · use agent review"),
                ("full", "Full access · never ask"),
            ] {
                if !models::can_access(s,value){continue;}
                menu = menu.child(entry(value, title).on_press(move |s: &mut State,tx:&mut Tx| {
                    models::change(s,"chat.access",json!({"access":value}),tx);
                }));
            }
        }
        Menu::Model => return models::render(s,menu),
    }
    menu
}

fn bar(s: &State, thread: &Thread) -> El {
    let t = &s.theme;
    let Some(session) = s.active() else {
        return el();
    };
    let access = match session.access {
        Access::Auto => "Auto",
        Access::Ask => "Ask",
        Access::Full => "Full",
        Access::Readonly => "Read only",
    };
    let name = session
        .model_label
        .as_ref()
        .or(session.model.as_ref())
        .or(session.agent.as_ref())
        .map_or("", String::as_str);
    let (model, effort) = name
        .split_once(" · ")
        .unwrap_or((name, session.effort.map_or("", |x| x.as_str())));
    let mut effort = effort.trim_end_matches(" effort").to_owned();
    if effort == "default" {
        effort.clear();
    }
    if let Some(first) = effort.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    let can_send =
        !thread.sending && (!thread.draft.text.trim().is_empty() || !thread.citations.is_empty() || !thread.attachments.is_empty());
    let pick = |id: &str, title: &str| {
        button(format!("chat-{id}"), title, t)
            .h(28.)
            .gap(6.)
            .px(9.)
            .radius(8.)
    };
    let small = |value: &str| label(value, t.small_font, 400., t.muted);
    let active = |button: El, selected| {
        if selected {
            button.fill(c(t.selected))
        } else {
            button
        }
    };
    let mut bar = row()
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(4.)
        .pt(8.)
        .border_sides([1., 0., 0., 0.], c(t.divider));
    if handoff::main_chat(s).is_some() {
        let ready = thread.ready && handoff::has_messages(thread);
        let handoff_btn = pick("handoff", "Handoff")
            .fill(c(t.selected))
            .child(label(
                "Handoff",
                t.small_font,
                550.,
                if ready { t.text } else { t.dim },
            ));
        bar = bar.child(if ready {
            handoff_btn.on_press(|s: &mut State, tx: &mut Tx| handoff::open(s, None, tx))
        } else {
            handoff_btn.inert()
        });
    }
    bar = bar
        .child(tool("chat-attach", "image", "Attach files", 16., t).on_press(attachments::choose))
        .child(tool("chat-dictate", "microphone", "Dictate", 16., t)
            .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("dictation", tx)))
        .child(
            active(
                button("chat-format", "Rich text", t)
                    .px(4.)
                    .min_w(26.),
                thread.format.enabled,
            )
            .child(label("Aa", 13., 400., t.muted))
            .on_press(prompt::toggle_chat),
        )
        .child(
            pick("stash", "Prompt stash")
                .px(7.)
                .child(icon("archive", 16., t.muted))
                .child(icon("chev-d", 12., t.muted))
                .on_press(prompt::open_stash),
        );
    if matches!(session.driver,Some(ChatDriver::Claude | ChatDriver::Codex)){
        bar=bar.child(
            button("chat-hints", "Suggest next prompt", t)
                .child(label(
                    "✦",
                    14.,
                    400.,
                    if thread.hints { t.accent } else { t.muted },
                ))
                .on_press(show(Menu::Suggestions)),
        );
    }
    if plan::allowed(s) || thread.plan {
        bar = bar.child(
            active(button("chat-plan", "Plan", t).px(7.), thread.plan)
                .child(small("Plan"))
                .on_press(|s: &mut State| {
                    let thread = current_mut(s);
                    plan::set(thread,!thread.plan);
                }),
        );
    }
    let mut access =
        pick("access", "Access").child(small(if thread.plan { "Read only" } else { access }));
    if !thread.plan && !thread.busy && thread.pending_choice.is_none() && session.access != Access::Readonly {
        access = access
            .child(icon("chev-d", 13., t.muted))
            .on_press(show(Menu::Access));
    }
    let mut picker = pick("model", "Model and reasoning")
        .min_w(0.)
        .shrink()
        .child(label(model, t.small_font, 600., t.text).shrink().truncate());
    if !effort.is_empty() {
        picker = picker.child(small(&effort));
    }
    if !thread.busy && thread.pending_choice.is_none() {
        picker = picker
            .child(icon("chev-d", 13., t.muted))
            .on_press(show(Menu::Model));
    }
    // Keep the action on the right, with its model, if the toolbar wraps.
    let mut delivery = row()
        .key("chat-delivery")
        .grow(1.)
        .min_w(175.)
        .shrink()
        .center_y()
        .justify_end()
        .gap(4.)
        .child(picker);
    if thread.busy {
        delivery = delivery.child(
            button("chat-stop", "Stop", t)
                .px(0.)
                .size(28., 28.)
                .radius(14.)
                .fill(c(t.text))
                .child(icon("stop", 14., t.background))
                .on_press(|s: &mut State| tell(s, "chat.interrupt", json!({}))),
        );
    }
    if !thread.busy || can_send {
        let send = button("chat-send", Action::for_draft(s, thread).label(), t)
            .px(0.)
            .size(28., 28.)
            .radius(14.)
            .child(icon("up", 15., if can_send { 0xffffff } else { t.dim }));
        delivery = delivery.child(if can_send {
            send.fill(c(t.space)).on_press(submit)
        } else {
            send.fill(c(0xffffff).alpha(0.086))
        });
    }
    bar.child(access).child(delivery)
}

fn queue(s: &State, thread: &Thread) -> El {
    let t = &s.theme;
    let mut list = col().w_full().gap(4.);
    for (i, msg) in thread.queue.iter().enumerate() {
        let mut text = if msg.plan {
            format!("Plan · {}", visible_prompt(&msg.text))
        } else {
            visible_prompt(&msg.text).to_owned()
        };
        for item in &msg.attachments {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(&item.name());
        }
        let status = match (i, thread.sending, thread.held) {
            (0, true, _) => "Sending",
            (0, _, true) => "Not confirmed",
            (0, _, _) if thread.paused => "Paused",
            _ => "Queued",
        };
        let mut item = row()
            .w_full()
            .center_y()
            .gap(8.)
            .padding(6.)
            .radius(9.)
            .fill(c(0xffffff).alpha(0.04))
            .child(label(status, t.small_font, 400., t.muted))
            .child(
                label(text, t.small_font, 400., t.text)
                    .grow(1.)
                    .shrink()
                    .truncate(),
            );
        if i==0 && let Some(progress)=thread.transfer.as_ref().and_then(attachments::Transfer::progress) {
            item=item.child(label(&progress,t.small_font,500.,t.muted).key("chat-progress").role("status").label(progress))
                .child(button("chat-stop-upload","Cancel upload",t)
                    .child(label("Cancel",t.small_font,500.,t.text))
                    .on_press(attachments::cancel));
        }
        if !thread.sending {
            if !msg.attachments.is_empty() || thread.held || thread.paused {
                item=item.child(button(format!("chat-edit-queued-{i}"),"Move to draft",t)
                    .child(label("Edit",t.small_font,400.,t.muted))
                    .on_press(move|s:&mut State,tx:&mut Tx|edit_queued(s,i,tx)));
            }
            item = item
                .child(
                    button(format!("chat-now-{i}"), "Send now", t)
                        .child(label("Send now", t.small_font, 400., t.muted))
                        .on_press(move |s: &mut State| send_now(s, i)),
                )
                .child(
                    tool(
                        format!("chat-unqueue-{i}"),
                        "x",
                        "Remove from queue",
                        14.,
                        t,
                    )
                    .on_press(move |s: &mut State| {
                        let thread = current_mut(s);
                        thread.queue.remove(i);
                        if thread.queue.is_empty() {
                            thread.held = false;
                            thread.paused = false;
                            thread.warning = None;
                        }
                    }),
                );
        }
        list = list.child(item);
    }
    col()
        .key("chat-queue")
        .max_h(250.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
}

pub(super) fn render(s: &State, thread: &Thread) -> El {
    let t = &s.theme;
    let agent = s
        .active()
        .and_then(|x| x.agent.as_deref())
        .unwrap_or("the agent");
    let placeholder = if !thread.approvals.is_empty() {
        "The agent is waiting on your answer above…".into()
    } else if thread.busy {
        "The agent is working. Your message waits until it is done…".into()
    } else {
        t.placeholder
            .replacen("Message codex", &format!("Message {agent}"), 1)
    };
    let mut outer = col().w_full().max_w(t.message_width + 2.).min_w(0.).gap(5.);
    if let Some(wait)=models::status(thread,t){outer=outer.child(wait);}
    if let Some(agents)=crate::inspector::tasks::summary(s){outer=outer.child(agents);}
    if thread.reattach && !thread.draft.text.is_empty(){
        outer=outer.child(label("Recovered text only. Reattach any files before sending.",t.small_font,500.,t.muted).wrap());
    }
    if let Some(warning) = &thread.warning {
        outer = outer.child(
            row()
                .key("chat-draft-warning")
                .w_full()
                .center_y()
                .child(
                    label(warning, t.small_font, 400., t.error)
                        .grow(1.)
                        .shrink()
                        .wrap(),
                )
                .child(
                    tool("chat-dismiss", "x", "Dismiss", 14., t)
                        .on_press(|s: &mut State| current_mut(s).warning = None),
                ),
        );
    }
    if let Some(suggestion) = thread
        .suggestion
        .as_ref()
        .filter(|x| !x.is_empty() && thread.hints && !thread.busy)
    {
        let text = suggestion.clone();
        outer = outer.child(
            button("chat-suggestion", "Use suggestion", t)
                .child(
                    label(suggestion, t.small_font, 400., t.muted)
                        .shrink()
                        .truncate(),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| insert(s, &text, tx)),
        );
    }
    if models::available(s,"usage") && let Some(budget)=crate::usage::composer(s) {
        outer=outer.child(budget);
    }
    if let Some(caption) = limits::caption(s,thread) {
        outer = outer.child(label(&caption,t.small_font,500.,t.waiting)
            .key("chat-limited").role("status").label(caption).wrap());
    }
    if !thread.usage.is_null() || !thread.resume.is_null() {
        let mut info = row().key("chat-context-row").w_full().center_y().h(25.);
        if let Some(used) = thread.usage["used"].as_u64() {
            let value = match thread.usage["limit"].as_u64().filter(|&n| n > 0) {
                Some(limit) => format!("{:.0}% context", used as f64 * 100. / limit as f64),
                None => format!("{used} tokens"),
            };
            let warn=thread.usage["limit"].as_u64().is_some_and(|limit|limit>0 && used as f64 / limit as f64 >= 0.85);
            let can_compact = models::available(s,"compact");
            let value = if warn && can_compact {format!("{value} · Compact")} else {value};
            let context=button("chat-context", &value, t).h(25.).px(0.)
                    .child(label(value, t.small_font, 400., if warn {t.waiting} else {t.muted}));
            info=info.child(if can_compact && !thread.busy {context.on_press(show(Menu::Compact))}else{context.inert()});
        }
        info = info.child(spring());
        if let Some(mode) = thread.resume["mode"].as_str() {
            let value = match mode {
                "once" => "Resume once",
                "night" => "Night mode · repeat",
                _ => "Auto-resume off",
            };
            info = info.child(
                button("chat-resume", "Auto-resume", t)
                    .size(128., 25.)
                    .px(6.)
                    .justify_start()
                    .border(1., c(t.divider))
                    .radius(6.)
                    .child(label(value, t.small_font, 400., t.muted))
                    .on_press(show(Menu::Resume)),
            );
        }
        outer = outer.child(info);
    }
    if let Some(banner) = fresh::banner(thread, t) {
        outer = outer.child(banner);
    }
    if !thread.queue.is_empty() {
        outer = outer.child(queue(s, thread));
    }
    if let Some(menu)=prompt::chat_menu(s){outer=outer.child(menu);}
    let mut field = col()
        .w_full()
        .radius(t.input_radius)
        .fill(c(t.panel))
        .border(1., c(if s.chat.focused { t.space } else { t.border }))
        .pt(11.)
        .pl(10.)
        .pr(13.)
        .pb(10.)
        .gap(8.);
    field=crate::sidebar::composer(s,field);
    if let Some(tools)=prompt::chat_tools(s){field=field.child(tools);}
    if let Some(citations)=conversation::drafts(s,thread) {field=field.child(citations);}
    if let Some(strip)=attachments::chat_strip(s) {
        field=field.child(strip);
    }
    field = field
        .child(if thread.preview {
            col()
                .key("chat-previewer")
                .min_h(59.)
                .max_h(240.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(markdown::render(&thread.draft.text, "chat-preview-text", s))
        } else {
            let field = thread.format.field(
                &thread.draft,
                TextStyle::new(t.chat_font, 400.).lh(t.chat_font * 1.5),t,
            )
            .key(INPUT)
            .label("Message")
            .w_full()
            .min_h(59.)
            .wrap_anywhere()
            .reveal_caret_on_focus(true)
            .pl(7.)
            .pt(12.)
            .pb(8.)
            .color(c(t.text))
            .placeholder(placeholder, c(t.dim))
            .return_inserts_newline(thread.format.enabled || s.preference("send_key") == "mod-enter")
            .on_input_paste(attachments::chat_paste)
            .on_input_change(prompt::chat_changed)
            .on_key_preview(prompt::chat_key)
            .on_edit_opt(|s: &mut State| {
                Some(&mut s.chat.threads.get_mut(s.active.as_deref()?)?.draft)
            })
            .on_focus_change(|s: &mut State, focused, _| {
                s.chat.focused = focused;
                if focused {
                    s.chat.menu = None;
                }
            })
            .on_submit(submit);
            col()
                .key("chat-input-viewport")
                .w_full()
                .min_h(59.)
                .max_h(230.)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(field)
        })
        .child(bar(s, thread));
    if let Some(which) = s.chat.menu {
        field = field.child(popup(s, thread, which));
    }
    row()
        .key("chat-compose-row")
        .w_full()
        .justify_center()
        .px(t.composer_padding)
        .pt(6.)
        .pb(13.)
        .child(outer.child(field))
}
