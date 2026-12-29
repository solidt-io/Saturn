use super::*;
use rune_ui::{Env, Key, KeyEvent, Mods, Runtime};

#[path="tests/attachments.rs"]
mod image_transfers;

fn png() -> Vec<u8> {
    use image::{ExtendedColorType, ImageEncoder};
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&[75, 126, 210, 255], 1, 1, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn window() -> Runtime<State> {
    let mut state = State::from_options(crate::Options {
        bundled: true,
        ..Default::default()
    });
    state.chat.setup(std::sync::Arc::new(|| {}));
    let mut rt = Runtime::new(
        state,
        render,
        (1138., 1290.),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    for bytes in crate::style::FONTS {
        rt.add_static_font(bytes);
    }
    let (sans, mono) = crate::style::FAMILIES;
    rt.set_font_families(sans, mono);
    rt.poll = Some(State::poll);
    rt.frame(0.);
    rt.frame(0.02);
    assert_eq!(rt.state.active.as_deref(), Some("0"));
    rt
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("Missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
}

fn enter(rt: &mut Runtime<State>, shift: bool) {
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods {
            shift,
            ..Default::default()
        },
    });
    rt.frame(0.02);
}

#[test]
fn expands_failed_groups_and_collapses_successful_work() {
    let mut rt = window();
    assert!(rt.find("chat-tool-git-rebase").is_some());
    assert!(rt.find("chat-tool-git-push").is_none());
    click(&mut rt, "chat-tool-git-status");
    assert!(rt.find("chat-output-git-status").is_some());
    click(&mut rt, "chat-group-git-status");
    assert!(rt.find("chat-tool-git-status").is_none());
    click(&mut rt, "chat-group-fix");
    assert!(rt.find("chat-tool-git-push").is_some());
    click(&mut rt, "chat-changes-pr-done");
    assert!(rt.find("chat-files-pr-done").is_some());
}

#[test]
fn queues_drafts_until_the_active_turn_is_finished() {
    let mut rt = window();
    rt.update(|s, tx| {
        event(
            s,
            "",
            "chat.status",
            &json!({"sessionId":"0","busy":true,"approvals":[]}),
            tx,
        )
    });
    rt.frame(0.02);
    click(&mut rt, INPUT);
    rt.paste("linje 1");
    enter(&mut rt, true);
    rt.paste("linje 2");
    enter(&mut rt, false);
    let thread = current(&rt.state).unwrap();
    assert_eq!(thread.queue.front().unwrap().text, "linje 1\nlinje 2");
    assert!(thread.draft.text.is_empty());
    assert!(rt.find("chat-stop").is_some());
    rt.update(|s, tx| {
        event(
            s,
            "",
            "chat.status",
            &json!({"sessionId":"0","busy":false,"approvals":[]}),
            tx,
        )
    });
    rt.frame(0.02);
    let thread = current(&rt.state).unwrap();
    assert!(thread.queue.is_empty());
    assert!(matches!(thread.items.last(),Some(Item::User{text,..}) if text=="linje 1\nlinje 2"));
}

#[test]
fn explicit_stop_holds_queue_through_idle_until_the_user_resumes_it() {
    let mut rt = window();
    rt.update(|s, tx| {
        let thread = current_mut(s);
        thread.busy = true;
        thread.queue.push_back(Queued {
        expected:None,
            text: "hold this".into(),
            plan: false,
            attachments: vec![],
        });
        pause_queue(s, "other");
        assert!(!current(s).unwrap().paused);
        pause_queue(s, "0");
        event(
            s,
            "",
            "chat.status",
            &json!({"sessionId":"0","busy":false,"approvals":[]}),
            tx,
        );
    });
    rt.frame(0.02);
    let thread = current(&rt.state).unwrap();
    assert!(thread.paused && !thread.sending && !thread.busy);
    assert_eq!(thread.queue.len(), 1);
    click(&mut rt, "chat-now-0");
    let thread = current(&rt.state).unwrap();
    assert!(!thread.paused && thread.queue.is_empty());
    assert_eq!(
        thread
            .items
            .iter()
            .filter(|item| matches!(item, Item::User { text, .. } if text == "hold this"))
            .count(),
        1
    );
}

#[test]
fn explicit_stop_during_upload_cancels_staging_and_keeps_the_draft() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), b"draft").unwrap();
    let mut rt = window();
    rt.update(|s, tx| {
        s.sample = false;
        s.memory = None;
        current_mut(s).queue.push_back(Queued {
        expected:None,
            text: "upload".into(),
            plan: false,
            attachments: vec![attachments::Attachment::File(file.path().into())],
        });
        let before = s.sequence;
        attachments::submit(s, "0");
        assert_eq!(s.sequence, before + 1);
        assert!(current(s).unwrap().sending);
        let begin = s.pending.remove(&s.sequence).unwrap();
        pause_queue(s, "0");
        begin(s, Ok(json!("token")), tx);
        assert_eq!(s.sequence, before + 2);
        let thread = current(s).unwrap();
        assert!(thread.paused && !thread.sending && !thread.held);
        assert_eq!(thread.queue.front().unwrap().attachments.len(), 1);
        flush(s, "0");
        assert_eq!(s.sequence, before + 2);
    });
}

#[test]
fn deltas_and_resets_stay_with_their_own_machine() {
    let mut rt = window();
    rt.update(|s, tx| {
        event(
            s,
            "",
            "chat.item",
            &json!({"sessionId":"0","item":{"id":"last","kind":"assistant","text":"H"}}),
            tx,
        );
        event(
            s,
            "elsewhere",
            "chat.delta",
            &json!({"sessionId":"0","itemId":"last","text":"X"}),
            tx,
        );
        event(
            s,
            "",
            "chat.delta",
            &json!({"sessionId":"0","itemId":"last","text":"ej"}),
            tx,
        );
    });
    let last = current(&rt.state).unwrap().items.last();
    assert!(matches!(last,Some(Item::Assistant{text,..}) if text=="Hej"));
}

#[test]
fn prompts_survive_session_changes_and_virtualized_history() {
    let mut rt = window();
    click(&mut rt, INPUT);
    rt.paste("kladde");
    rt.frame(0.02);
    assert_eq!(current(&rt.state).unwrap().draft.text, "kladde");
    rt.update(|s, tx| {
        let id = s
            .sessions
            .iter()
            .find(|x| x.id != "0" && x.view == SessionView::Chat)
            .unwrap()
            .id
            .clone();
        s.open(&id, tx);
    });
    rt.frame(0.02);
    assert!(current(&rt.state).unwrap().draft.text.is_empty());
    rt.update(|s, tx| s.open("0", tx));
    rt.frame(0.02);
    assert_eq!(current(&rt.state).unwrap().draft.text, "kladde");
    rt.update(|s, tx| {
        let thread = current_mut(s);
        thread.items = (0..10_000)
            .map(|i| Item::Assistant {
                id: i.to_string(),
                text: format!("Reply {i}"),
            })
            .collect();
        scroll_to_end(tx);
    });
    rt.frame(0.02);
    rt.frame(0.02);
    assert!(rt.find("chat-message-9999").is_some());
    assert!(rt.find("chat-message-0").is_none());
}

#[test]
fn approval_answers_follow_the_prompt_and_clear_when_resolved() {
    let mut rt = window();
    rt.update(|s,tx|event(s,"","chat.status",&json!({
        "sessionId":"0","busy":true,"approvals":[
            {"id":"approval","title":"Choose options","detail":"", "questions":[
                {"id":"one","header":"First","question":"Which?", "options":[{"label":"A"},{"label":"B"}]},
                {"id":"key","header":"Second","question":"Value?","secret":true}
            ]}
        ]
    }),tx));
    rt.frame(0.02);
    click(&mut rt, "chat-option-approval-one-1");
    let thread = current(&rt.state).unwrap();
    assert!(
        thread.answers[&("approval".into(), "key".into())]
            .input
            .is_secure()
    );
    assert_eq!(
        thread.answers[&("approval".into(), "one".into())].values(false),
        ["B"]
    );
    rt.update(|s, tx| {
        event(
            s,
            "",
            "chat.status",
            &json!({"sessionId":"0","busy":false,"approvals":[]}),
            tx,
        )
    });
    rt.frame(0.02);
    assert!(current(&rt.state).unwrap().answers.is_empty());
}

#[test]
fn model_picker_keeps_the_composer_draft() {
    let mut rt = window();
    click(&mut rt, INPUT);
    rt.paste("draft");
    rt.frame(0.02);
    click(&mut rt, "chat-model");
    assert!(rt.find("chat-model-id").is_some());
    click(&mut rt, "chat-menu-high");
    assert!(rt.find("chat-model-id").is_none());
    assert_eq!(current(&rt.state).unwrap().draft.text, "draft");
    assert_eq!(rt.state.active().unwrap().effort.unwrap().as_str(), "high");
}

#[test]
fn device_capture_is_staged_without_a_path_or_request() {
    let mut rt = window();
    let before = rt.state.sequence;
    rt.update(|s, _| attach_png(s, "screen.png".to_owned(), png()));
    rt.frame(0.02);
    assert_eq!(rt.state.sequence, before);
    assert_eq!(
        current(&rt.state).unwrap().attachments[0].name(),
        "screen.png"
    );
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    click(&mut rt, "chat-remove-0");
    assert!(current(&rt.state).unwrap().attachments.is_empty());
}

#[test]
fn command_enter_setting_leaves_unmodified_enter_for_line_breaks() {
    let mut rt = window();
    rt.update(|s, _| crate::settings::apply(s, &json!({"send_key":"mod-enter"})));
    rt.frame(0.02);
    click(&mut rt, INPUT);
    rt.paste("one");
    enter(&mut rt, false);
    rt.paste("two");
    rt.frame(0.02);
    assert_eq!(current(&rt.state).unwrap().draft.text, "one\ntwo");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods {
            cmd: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Default::default()
        },
    });
    rt.frame(0.02);
    let thread = current(&rt.state).unwrap();
    assert!(thread.draft.text.is_empty());
    assert!(matches!(thread.items.last(),Some(Item::User{text,..}) if text=="one\ntwo"));
}

#[test]
fn steer_interrupts_codex_and_delivers_directly_to_pi() {
    for driver in [ChatDriver::Codex, ChatDriver::Pi] {
        let mut rt = window();
        rt.update(move |s, tx| {
            crate::settings::apply(s, &json!({"while_busy":"steer"}));
            s.sessions
                .iter_mut()
                .find(|row| row.id == "0")
                .unwrap()
                .driver = Some(driver);
            event(
                s,
                "",
                "chat.status",
                &json!({"sessionId":"0","busy":true,"approvals":[]}),
                tx,
            );
        });
        rt.frame(0.02);
        click(&mut rt, INPUT);
        rt.paste("adjust");
        enter(&mut rt, false);
        rt.frame(0.02);
        let thread = current(&rt.state).unwrap();
        assert_eq!(thread.busy, driver == ChatDriver::Pi);
        assert!(thread.queue.is_empty());
        assert!(matches!(thread.items.last(),Some(Item::User{text,..}) if text=="adjust"));
    }
}

#[test]
fn queued_plan_keeps_its_attachment_when_the_draft_changes() {
    let mut rt = window();
    rt.update(|s, tx| {
        event(
            s,
            "",
            "chat.status",
            &json!({"sessionId":"0","busy":true,"approvals":[]}),
            tx,
        );
        current_mut(s).plan = true;
        attach_png(s, "screen.png".into(), png());
    });
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    click(&mut rt, INPUT);
    rt.paste("describe");
    enter(&mut rt, false);
    let queued = current(&rt.state).unwrap().queue.front().unwrap();
    assert!(queued.plan);
    assert_eq!(queued.attachments[0].name(), "screen.png");
    rt.update(|s, tx| {
        let thread = current_mut(s);
        thread.plan = false;
        thread.draft.insert("keep this");
        event(
            s,
            "",
            "chat.status",
            &json!({"sessionId":"0","busy":false,"approvals":[]}),
            tx,
        );
    });
    rt.frame(0.02);
    let thread = current(&rt.state).unwrap();
    assert!(thread.queue.is_empty());
    assert!(
        matches!(thread.items.last(),Some(Item::User{text,images:Some(images),..}) if text=="describe" && !images.is_empty())
    );
    assert_eq!(thread.draft.text, "keep this");
}

#[test]
fn fold_preferences_keep_failed_and_live_work_visible() {
    let mut rt = window();
    rt.update(|s,_|{
        let thread=current_mut(s);
        thread.items=serde_json::from_value(json!([
            {"kind":"user","id":"prompt","text":"read files"},
            {"kind":"reasoning","id":"plan","text":"Checking files"},
            {"kind":"tool","id":"read","status":"done","name":"read","summary":"a","detail":"file","output":"ok"},
            {"kind":"tool","id":"test","status":"error","name":"test","summary":"b","detail":"file"},
            {"kind":"tool","id":"write","status":"running","name":"write","summary":"c","detail":"file"},
            {"kind":"reasoning","id":"live","text":"Working"}
        ])).unwrap();
        thread.busy=true;
        crate::settings::apply(s,&json!({"reasoning":"hidden","tool_calls":"hidden"}));
    });
    rt.frame(0.02);
    for id in ["chat-tool-test", "chat-tool-write", "chat-thought-live"] {
        assert!(rt.find(id).is_some(), "missing {id}");
    }
    assert!(rt.find("chat-tool-read").is_none());
    assert!(rt.find("chat-thought-plan").is_none());
    rt.update(|s, _| {
        crate::settings::apply(s, &json!({"reasoning":"expanded","tool_calls":"expanded"}))
    });
    rt.frame(0.02);
    assert!(rt.find("chat-output-read").is_some());
    assert!(rt.find("chat-thought-body-plan").is_some());
}

#[test]
fn thumbnails_open_from_the_draft_then_from_the_session_machine() {
    fn settle(rt: &mut Runtime<State>) {
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
    }
    let mut rt = window();
    let before = rt.state.sequence;
    rt.update(|s, _| attach_png(s, "capture.png".into(), png()));
    settle(&mut rt);
    click(&mut rt, "chat-preview-0");
    assert_eq!(
        rt.state
            .chat
            .pictures
            .zoom
            .as_ref()
            .unwrap()
            .wait()
            .unwrap(),
        [1, 1]
    );
    assert_eq!(rt.state.sequence, before);
    settle(&mut rt);
    click(&mut rt, "chat-lightbox");
    assert!(rt.state.chat.pictures.zoom.is_none());
    click(&mut rt, "chat-send");
    settle(&mut rt);
    let last = current(&rt.state).unwrap().items.last().unwrap().id();
    let id = format!("chat-image-{last}-0");
    assert!(rt.state.sequence >= before + 2);
    click(&mut rt, &id);
    settle(&mut rt);
    assert_eq!(
        rt.state
            .chat
            .pictures
            .zoom
            .as_ref()
            .unwrap()
            .wait()
            .unwrap(),
        [1, 1]
    );
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    rt.frame(0.02);
    assert!(rt.state.chat.pictures.zoom.is_none());
}

#[test]
fn recalled_prompt_keeps_focus_for_repeated_history_steps() {
    let mut rt = window();
    click(&mut rt, INPUT);
    let mut key = |key| {
        rt.key(KeyEvent { key, mods: Mods::NONE });
        rt.frame(0.02);
        let thread = current(&rt.state).unwrap();
        (thread.draft.text.clone(), rt.state.chat.focused)
    };
    let (value, focused) = key(Key::Up);
    assert!(!value.is_empty());
    assert!(focused, "recall dropped keyboard focus");
    assert_eq!(key(Key::Down), (String::new(), true));
}

fn pending_switch(s:&mut State,tx:&mut Tx)->(crate::Completion,saturn_base::protocol::Session) {
    s.memory=None;
    let mut row=s.active().unwrap().clone();
    row.model=Some("reviewed-model".into());
    current_mut(s).draft.replace_text("Use this model");
    models::change(s,"chat.switch",json!({"agent":row.agent,"model":row.model}),tx);
    let done=s.pending.remove(&s.sequence).unwrap();
    s.replies.clear();
    for _ in 0..2 {
        composer::submit(s,tx);
        let thread=current(s).unwrap();
        assert!(thread.pending_choice.as_ref().unwrap().send.is_some());
        assert_eq!(thread.draft.text,"Use this model");
        assert!(thread.queue.is_empty() && s.pending.is_empty());
    }
    (done,row)
}

#[test]
fn rapid_enter_waits_for_the_chosen_model_and_sends_exactly_once(){
    let mut rt=window();
    rt.update(|s,tx|{
        let (done,row)=pending_switch(s,tx);
        let expected=ChatTarget::from(&row);
        s.put_session("",row.clone());
        done(s,Ok(json!(row)),tx);
        let thread=current(s).unwrap();
        assert!(thread.pending_choice.is_none());
        assert_eq!(thread.queue.len(),1);
        assert!(thread.sending && thread.draft.text.is_empty());
        assert_eq!(thread.queue[0].expected,Some(expected));
        assert_eq!(thread.queue[0].text,"Use this model");
        assert_eq!(s.pending.len(),1);
    });
}

#[test]
fn delayed_setting_confirmation_cannot_send_another_draft_or_to_another_destination(){
    let mut rt=window();
    rt.update(|s,tx|{
        let initial=s.active().unwrap().clone();
        for kind in ["model","session","workspace","offline","edited","attachment","cancel","other-window","revisit"] {
            s.put_session("",initial.clone());
            current_mut(s).attachments.clear();
            let (done,mut row)=pending_switch(s,tx);
            match kind {
                "model"=>row.model=None,
                "session"=>row.created_at+=1,
                "workspace"=>row.cwd.push_str("/other"),
                "edited"=>{
                    current_mut(s).draft.replace_text("Another draft");
                    current_mut(s).draft.replace_text("Use this model");
                }
                "attachment"=>current_mut(s).attachments.push(attachments::Attachment::File("later.txt".into())),
                "cancel"=>current_mut(s).pending_choice.as_mut().unwrap().send=None,
                "other-window"=>{
                    let mut live=initial.clone();
                    live.access=if live.access==Access::Full{Access::Ask}else{Access::Full};
                    s.put_session("",live);
                }
                "revisit"=>s.chat.generation+=1,
                _=>{}
            }
            done(s,if kind=="offline"{Err("Disconnected".into())}else{Ok(json!(row))},tx);
            let thread=current(s).unwrap();
            assert!(thread.pending_choice.is_none(),"{kind}");
            assert!(thread.queue.is_empty() && !thread.sending && s.pending.is_empty(),"{kind}");
            assert_eq!(thread.draft.text,"Use this model","{kind}");
        }
    });
}

#[test]
fn queued_turn_waits_for_explicit_edit_after_another_window_switches_models(){
    let mut rt=window();
    rt.update(|s,tx|{
        let mut row=s.active().unwrap().clone();
        current_mut(s).busy=true;
        current_mut(s).draft.replace_text("Private details");
        composer::submit(s,tx);
        row.model=Some("a-different-model".into());
        s.put_session("",row.clone());
        current_mut(s).busy=false;
        flush(s,&row.id);
        let thread=current(s).unwrap();
        assert!(thread.held && !thread.sending);
        assert!(thread.warning.as_deref().unwrap().contains("Chat settings changed"));
        assert_eq!(thread.queue[0].text,"Private details");
        assert!(s.pending.is_empty());
    });
}

#[test]
fn clear_can_cancel_or_start_a_fresh_chat_without_sharing_earlier_turns() {
    let mut rt = window();
    let original = rt.state.active().unwrap().clone();
    let original_items = current(&rt.state).unwrap().items.len();
    click(&mut rt, INPUT);
    rt.paste("/clear");
    rt.frame(0.02);
    assert!(rt.find("prompt-option-0").is_some());
    click(&mut rt, "prompt-option-0");
    assert!(current(&rt.state).unwrap().fresh);
    assert!(rt.find("chat-fresh").is_some());
    click(&mut rt, "chat-fresh-cancel");
    assert!(!current(&rt.state).unwrap().fresh);
    assert!(rt.find("chat-fresh").is_none());

    click(&mut rt, INPUT);
    rt.paste("/clear");
    rt.frame(0.02);
    click(&mut rt, "prompt-option-0");
    assert!(current(&rt.state).unwrap().fresh);
    rt.paste("fresh session example");
    enter(&mut rt, false);
    for _ in 0..5 {
        rt.frame(0.02);
    }
    let created = rt.state.active().unwrap().clone();
    assert_ne!(created.id, original.id);
    assert_eq!(created.cwd, original.cwd);
    assert_eq!(created.title, "fresh session example");
    let fresh_items = &current(&rt.state).unwrap().items;
    assert_eq!(fresh_items.len(), 1);
    assert!(matches!(&fresh_items[0], Item::User { text, .. } if text == "fresh session example"));

    rt.update(|s, tx| s.open(&original.id, tx));
    rt.frame(0.02);
    let old = current(&rt.state).unwrap();
    assert!(!old.fresh);
    assert!(old.draft.text.is_empty());
    assert_eq!(old.items.len(), original_items);
}

#[test]
fn clear_guards_busy_errors_and_older_daemons() {
    let mut rt = window();
    rt.update(|s, tx| {
        s.sample = false;
        s.memory = None;
        let thread = current_mut(s);
        thread.items = vec![
            Item::Assistant {
                id: "greet".into(),
                text: "Welcome".into(),
            },
            Item::User {
                id: "u1".into(),
                text: "First prompt".into(),
                images: None,
            },
        ];
        // Without chat.fresh capability, a leading assistant message blocks /clear.
        assert!(!fresh::available(s, current(s).unwrap()));
        capabilities(s, "", &json!({"capabilities": {"chat.fresh": 1}}));
        assert!(fresh::available(s, current(s).unwrap()));

        // Busy thread refuses fresh start and preserves the draft.
        let thread = current_mut(s);
        thread.fresh = true;
        thread.busy = true;
        thread.draft.replace_text("keep draft");
        composer::submit(s, tx);
        assert!(s.pending.is_empty());
        assert_eq!(current(s).unwrap().draft.text, "keep draft");
        assert!(current(s).unwrap().fresh);

        // Failed chat.branch restores sending=false and keeps draft and fresh=true.
        current_mut(s).busy = false;
        composer::submit(s, tx);
        assert!(current(s).unwrap().sending);
        let done = s.pending.remove(&s.sequence).unwrap();
        done(s, Err("Branch rejected".into()), tx);
        let thread = current(s).unwrap();
        assert!(!thread.sending && thread.fresh);
        assert_eq!(thread.draft.text, "keep draft");
        assert!(thread.warning.as_deref().unwrap().contains("Branch rejected"));

        // Older daemon without chat.fresh falls back to chat.branch + sessions.rename.
        capabilities(s, "", &json!({"capabilities": {}}));
        current_mut(s).items.remove(0);
        assert!(fresh::available(s, current(s).unwrap()));
        composer::submit(s, tx);
        let branch_done = s.pending.remove(&s.sequence).unwrap();
        let mut created = s.active().unwrap().clone();
        created.id = "fresh-legacy".into();
        created.created_at += 10;
        created.title = "Rewind · old".into();
        let before = s.sequence;
        branch_done(s, Ok(json!(created)), tx);
        assert_eq!(s.sequence, before + 1);
        let rename_done = s.pending.remove(&s.sequence).unwrap();
        created.title = "keep draft".into();
        rename_done(s, Ok(json!(created)), tx);
        assert_eq!(s.active.as_deref(), Some("fresh-legacy"));
        assert_eq!(current(s).unwrap().queue.len(), 1);
        assert_eq!(current(s).unwrap().queue[0].text, "keep draft");
        assert!(s.chat.threads["0"].draft.text.is_empty());
        assert!(!s.chat.threads["0"].fresh);
    });
}
