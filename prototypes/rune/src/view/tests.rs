use super::*;
use rune_ui::{Env, Runtime};
use saturn_base::protocol::{Access, SessionView};

fn window(width: f32, height: f32) -> Runtime<State> {
    let state = State::from_options(Options {
        bundled: true,
        ..Default::default()
    });
    let mut rt = Runtime::new(
        state,
        render,
        (width, height),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    for bytes in style::FONTS {
        rt.add_static_font(bytes);
    }
    let (sans, mono) = style::FAMILIES;
    rt.set_font_families(sans, mono);
    rt.poll = Some(State::poll);
    rt.on_key = Some(State::key);
    flush(&mut rt);
    rt
}

fn flush(rt: &mut Runtime<State>) {
    rt.frame(0.02);
    rt.settle_all();
    rt.frame(0.02);
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
}

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.try_click(key)
        .unwrap_or_else(|e| panic!("click {key}: {e}"));
    flush(rt);
}

fn dispatch(rt: &mut Runtime<State>, name: &str) {
    rt.update(|s, tx| s.dispatch(name, tx));
    flush(rt);
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("Missing {key}"))
        .rect
}

#[test]
fn explicit_options_never_fall_back_to_another_profile() {
    assert!(!Options::parse([]).unwrap().live);
    let options = Options::parse(["--ui", "my file.rn", "--live"]).unwrap();
    assert!(options.live);
    assert_eq!(options.file(), Some(PathBuf::from("my file.rn")));
    assert_eq!(
        Options::parse(["--live", "--bundled"]).unwrap().file(),
        None
    );
    for args in [
        vec!["--sample", "--live"],
        vec!["--ui"],
        vec!["--ui", "--live"],
        vec!["--ui", "file", "--bundled"],
        vec!["--bundled", "--ui", "file"],
        vec!["--unknown"],
        vec!["--ui", "a", "--ui", "b"],
    ] {
        assert!(Options::parse(args).is_err());
    }
}

#[test]
fn the_main_workspace_supports_zoom_rows_and_hiding_the_editor() {
    let mut rt = window(2548., 1410.);
    assert_eq!(rect(&rt, "rail-slot"), [0., 0., 270., 1410.]);
    assert_eq!(rect(&rt, "chat-slot"), [270., 89., 1138., 1321.]);
    assert_eq!(rect(&rt, "editor-slot"), [1410., 89., 1138., 1321.]);
    click(&mut rt, "zoom");
    assert!(rt.find("chat-slot").is_none());
    click(&mut rt, "focus_chat");
    assert!(rt.find("editor-slot").is_none());
    assert_eq!(rect(&rt, "chat-slot")[2], 2278.);
    click(&mut rt, "zoom");
    click(&mut rt, "pane-layout");
    click(&mut rt, "menu-rows");
    assert_eq!(rect(&rt, "pane-divider")[2..], [2278., 2.]);
    assert!(rect(&rt, "chat-slot")[1] < rect(&rt, "editor-slot")[1]);
    click(&mut rt, "close-editor");
    assert!(rt.find("editor-code").is_none());
    dispatch(&mut rt, "focus_editor");
    assert!(rt.find("editor-code").is_some());
}

#[test]
fn artifact_is_a_docked_mode_and_design_page_remains_available() {
    let mut rt = window(1800., 1100.);
    dispatch(&mut rt, "artifact");
    assert_eq!(rt.state.page, "design");
    assert!(rt.find("artifact-slot").is_some());
    assert!(rt.find("design-page").is_some());
    assert!(rt.find("chat-slot").is_some());
    assert!(rt.find("workspace-page").is_none());
    dispatch(&mut rt, "artifact");
    assert!(rt.state.page.is_empty());
    assert!(rt.find("artifact-slot").is_none());
    dispatch(&mut rt, "design");
    assert_eq!(rt.state.page, "design");
    assert!(!rt.state.design.panel);
    assert!(rt.find("design-page").is_some());
    assert!(rt.find("artifact-slot").is_none());
}

#[test]
fn artifact_and_browser_replace_each_other_in_the_dock() {
    let mut rt = window(1800., 1100.);
    dispatch(&mut rt, "browser");
    assert!(crate::browser::visible(&rt.state));
    dispatch(&mut rt, "artifact");
    assert!(design::panel::visible(&rt.state));
    assert!(!crate::browser::visible(&rt.state));
    assert!(rt.find("artifact-slot").is_some());
    assert!(rt.find("browser-slot").is_none());
    dispatch(&mut rt, "browser");
    assert!(crate::browser::visible(&rt.state));
    assert!(!design::panel::visible(&rt.state));
    assert!(rt.find("browser-slot").is_some());
    assert!(rt.find("artifact-slot").is_none());
    dispatch(&mut rt, "artifact");
    assert!(design::panel::visible(&rt.state));
    dispatch(&mut rt, "artifact");
    assert!(crate::browser::visible(&rt.state));
    assert!(rt.find("browser-slot").is_some());
    dispatch(&mut rt, "browser");
}

#[test]
fn artifact_overlay_stays_reachable_on_a_narrow_window() {
    let mut rt = window(460., 740.);
    dispatch(&mut rt, "artifact");
    assert!(design::panel::visible(&rt.state));
    assert!(rt.find("artifact-slot").is_some());
    assert!(rt.find("artifact-close").is_some());
    dispatch(&mut rt, "artifact");
    assert!(!design::panel::visible(&rt.state));
    assert!(rt.find("artifact-slot").is_none());
}

#[test]
fn compact_navigation_overlays_the_pane_and_closes_on_choice() {
    let mut rt = window(460., 740.);
    assert!(rt.find("rail-slot").is_none());
    let before = rect(&rt, "editor-slot");
    click(&mut rt, "space-icon");
    assert_eq!(rect(&rt, "rail-slot"), [0., 0., 270., 740.]);
    assert_eq!(rect(&rt, "editor-slot"), before);
    click(&mut rt, "rail-thread-0");
    assert!(rt.find("rail-slot").is_none());
    click(&mut rt, "focus_chat");
    assert_eq!(rect(&rt, "chat-slot")[2], 460.);
    click(&mut rt, "space-icon");
    click(&mut rt, "rail-link-0");
    assert_eq!(rt.state.page, "tasks");
    assert!(rt.find("rail-slot").is_none());
}

#[test]
fn flat_layout_mounts_one_page_even_when_the_rail_separates_views() {
    let mut rt = window(1600., 900.);
    let scene = Scene::compile(
        r#"pub fn layout() {
        ui::row([ui::slot("chat"), ui::slot("sidebar"), ui::slot("editor")])
    }"#,
    )
    .unwrap();
    rt.update(|s, _| s.install(scene));
    dispatch(&mut rt, "settings");
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| e.key.as_deref() == Some("workspace-page") && !e.exiting)
            .count(),
        1
    );
    dispatch(&mut rt, "focus_input");
    assert!(rt.find("chat-input").is_some());
    assert!(rt.find("editor-slot").is_some());
}

#[test]
fn a_cancelled_thread_keeps_its_draft_and_side_chat_returns_to_its_parent() {
    let mut rt = window(1500., 1050.);
    dispatch(&mut rt, "new_thread");
    rt.paste("Verify visual parity");
    click(&mut rt, "dialog-cancel");
    assert_eq!(rt.state.active.as_deref(), Some("0"));
    dispatch(&mut rt, "new_thread");
    click(&mut rt, "dialog-accept");
    let parent = rt.state.active().unwrap().clone();
    assert_eq!(parent.title, "Verify visual parity");
    dispatch(&mut rt, "side_chat:Explain selection");
    click(&mut rt, "dialog-accept");
    let child = rt.state.active().unwrap();
    assert_ne!(child.id, parent.id);
    assert_eq!(child.title, "Explain selection");
    assert_eq!(child.access, Access::Readonly);
    click(&mut rt, "parent-thread");
    assert_eq!(rt.state.active.as_deref(), Some(parent.id.as_str()));
}

#[test]
fn preview_cancel_and_closing_a_tab_leave_its_session_running() {
    let mut rt = window(1500., 1000.);
    let count = rt.state.sessions.len();
    dispatch(&mut rt, "settle");
    assert_eq!(rt.state.active.as_deref(), Some("0"));
    click(&mut rt, "dialog-cancel");
    click(&mut rt, "show-terminal_view");
    click(&mut rt, "dialog-cancel");
    assert_eq!(rt.state.active().unwrap().view, SessionView::Chat);
    click(&mut rt, "close-session");
    assert!(rt.state.active.is_none());
    assert_eq!(rt.state.sessions.len(), count);
    dispatch(&mut rt, "open:0");
    dispatch(&mut rt, "settle");
    click(&mut rt, "dialog-accept");
    assert!(!rt.state.sessions.iter().any(|row| row.id == "0"));
    assert_eq!(rt.state.sessions.len(), count - 1);
}

#[test]
fn bundled_preview_changes_the_layout_without_writing_a_file() {
    let mut rt = window(1600., 1100.);
    dispatch(&mut rt, "settings:layout");
    assert!(rt.find("script-save").is_none());
    click(&mut rt, "script-right");
    click(&mut rt, "script-preview");
    assert_eq!(rect(&rt, "rail-slot")[0], 1260.);
    assert!(rt.find("script-button-1").is_some());
    dispatch(&mut rt, "reload");
    assert_eq!(rect(&rt, "rail-slot")[0], 0.);
    assert!(rt.find("notice").is_none());
}

#[test]
fn invalid_shortcuts_icons_and_theme_names_fail_before_installation() {
    for bad in [
        r#"ui::bind("shift+x", "search")"#,
        r#"ui::bind("mod+definitely_not_a_key", "search")"#,
        r#"ui::nav("unknown_icon", "Wiki", "wiki")"#,
        r#"ui::color("unknown_tint", 0x123456)"#,
        r#"ui::size("split", 200)"#,
    ] {
        let source = format!(r#"pub fn layout() {{ {bad}; ui::slot("chat") }}"#);
        assert!(Scene::compile(&source).is_err(), "{bad}");
    }
}

#[test]
fn split_shell_keeps_the_editor_and_chat_in_columns_rows_and_grid() {
    let mut rt = window(1800., 1200.);
    click(&mut rt, "tool-terminal");
    let id = rt.state.ui.shell.clone().unwrap();
    assert!(rt.find("editor-code").is_some());
    assert!(rt.find("terminal-grid").is_some());
    assert!(rt.find("chat-input").is_some());
    dispatch(&mut rt, "columns");
    let [x, y, w, h] = rect(&rt, "chat-slot");
    let [ex, ey, ew, eh] = rect(&rt, "editor-slot");
    let [tx, ty, tw, th] = rect(&rt, "terminal-slot");
    assert!(x < ex && ex < tx && (w - ew).abs() <= 1. && (w - tw).abs() <= 1.);
    assert_eq!([y, h], [ey, eh]);
    assert_eq!([y, h], [ty, th]);
    dispatch(&mut rt, "rows");
    assert!(rect(&rt, "editor-slot")[1] < rect(&rt, "terminal-slot")[1]);
    assert_eq!(rect(&rt, "terminal-slot")[2], 1530.);
    dispatch(&mut rt, "grid");
    assert_eq!(rect(&rt, "terminal-slot")[2], 1530.);
    assert_eq!(rect(&rt, "editor-slot")[1], rect(&rt, "chat-slot")[1]);
    assert!(rect(&rt, "chat-slot")[1] < rect(&rt, "terminal-slot")[1]);
    click(&mut rt, "focus-terminal");
    dispatch(&mut rt, "zoom");
    assert!(rt.find("editor-slot").is_none());
    assert!(rt.find("chat-slot").is_none());
    assert!(rt.find("terminal-grid").is_some());
    assert_eq!(rt.state.ui.shell.as_ref(), Some(&id));
    click(&mut rt, "close-terminal");
    assert!(rt.state.ui.shell.is_none());
    assert!(rt.state.sessions.iter().any(|session| session.id == id));
    assert!(rt.find("chat-slot").is_some());
    assert!(rt.find("editor-code").is_some());
}

#[test]
fn aliases_of_a_global_binding_are_rejected_on_the_current_platform() {
    let duplicate = if cfg!(target_os = "macos") {
        "super+b"
    } else {
        "ctrl+b"
    };
    let code = format!(
        r#"pub fn layout() {{
       ui::bind("mod+b", "search");
       ui::bind("{duplicate}", "editor");
       ui::slot("chat")
    }}"#
    );
    assert!(
        Scene::compile(&code)
            .unwrap_err()
            .to_string()
            .contains("conflicts")
    );
}

#[test]
fn scripted_status_and_title_follow_the_selected_thread() {
    let mut rt = window(1600., 1050.);
    dispatch(&mut rt, "settings:layout");
    click(&mut rt, "script-focus");
    click(&mut rt, "script-preview");
    assert!(rt.find("rail-slot").is_none());
    assert!(rt.find("titlebar").is_none());
    let fields = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.text)
            .collect::<Vec<_>>()
    };
    let before = rt.state.active().unwrap().clone();
    assert!(fields(&rt).contains(&before.title));
    assert!(fields(&rt).contains(&before.branch.unwrap()));
    assert!(fields(&rt).contains(&"sample".to_owned()));
    let other = rt
        .state
        .sessions
        .iter()
        .find(|row| row.id != before.id && row.view == SessionView::Chat)
        .unwrap()
        .clone();
    let script = rt.state.root.clone();
    dispatch(&mut rt, &format!("open:{}", other.id));
    assert_eq!(rt.state.root, script);
    assert!(fields(&rt).contains(&other.title));
    assert!(!fields(&rt).contains(&before.title));
    click(&mut rt, "script-button-3");
    assert!(rt.find("settings-source").is_some());
}

#[test]
fn a_script_can_offer_a_page_from_a_toolbar_without_a_rail() {
    let mut rt = window(1350., 960.);
    let scene = Scene::compile(
        r#"pub fn layout() {
        ui::column([
            ui::row([ui::button("My tasks", "tasks")]),
            ui::slot("chat"),
        ])
    }"#,
    )
    .unwrap();
    rt.update(|s, _| s.install(scene));
    flush(&mut rt);
    click(&mut rt, "script-button-1");
    assert_eq!(rt.state.page, "tasks");
    assert!(rt.find("page-tasks").is_some());
    dispatch(&mut rt, "reload");
    assert_eq!(rt.state.page, "tasks");
    rt.update(|s, _| s.install(Scene::compile(include_str!("../../examples/focus.rn")).unwrap()));
    flush(&mut rt);
    assert!(rt.state.page.is_empty());
    assert!(rt.find("chat-input").is_some());
}

#[test]
fn split_conversations_keep_their_own_input_and_can_be_reattached() {
    let mut rt=window(1920.,1080.);
    let root=rt.state.active.clone().unwrap();
    click(&mut rt,"chat-input");
    rt.paste("main draft");flush(&mut rt);
    assert_eq!(chat::selector(&rt.state,"draft"),"main draft");
    rt.update(|s,tx|prefix(s,"v","side_chat:Verify this split",tx));flush(&mut rt);
    click(&mut rt,"dialog-accept");
    let child=rt.state.active.clone().unwrap();
    assert_ne!(root,child);
    assert_eq!(rt.state.ui.root_session.as_ref(),Some(&root));
    assert!(rt.find(&format!("conversation-{root}")).is_some());
    click(&mut rt,"chat-input");rt.paste("other draft");flush(&mut rt);
    assert_eq!(chat::selector(&rt.state,"draft"),"other draft");
    click(&mut rt,"focus_chat");
    assert_eq!(rt.state.active.as_ref(),Some(&root));
    assert_eq!(chat::selector(&rt.state,"draft"),"main draft");
    click(&mut rt,&format!("activate-chat-{child}"));
    assert_eq!(rt.state.active.as_ref(),Some(&child));
    assert_eq!(chat::selector(&rt.state,"draft"),"other draft");
    click(&mut rt,&format!("close-chat-{child}"));
    assert_eq!(rt.state.active.as_ref(),Some(&root));
    assert!(rt.find(&format!("side-chat-{child}")).is_none());
    click(&mut rt,"add-pane");
    click(&mut rt,&format!("menu-attach-{child}"));
    assert_eq!(rt.state.active.as_ref(),Some(&child));
    assert_eq!(chat::selector(&rt.state,"draft"),"other draft");
    dispatch(&mut rt,"layout.reset");
    assert_eq!(rt.state.active.as_ref(),Some(&root));
    assert_eq!(chat::selector(&rt.state,"draft"),"main draft");
    assert!(rt.state.sessions.iter().any(|session|session.id==child));
}

#[test]
fn a_saved_layout_cannot_open_another_project_or_another_machine() {
    let mut rt=window(1610.,1010.);
    let mut r=rt.state.active().unwrap().clone();
    r.id="other".into();
    r.project_id="unrelated".into();
    rt.update(|s,tx|{
        s.put_session("",r.clone());
        s.ui.place(&r.id,None);
        restore_connections(s,tx);
    });
    flush(&mut rt);
    assert!(!visible(&rt.state).panes.contains(&r.id));
    rt.update(|s,tx|{
        r.project_id=s.active().unwrap().project_id.clone();
        s.put_session("remote",r.clone());
        restore_connections(s,tx);
    });
    flush(&mut rt);
    assert!(!visible(&rt.state).panes.contains(&r.id));
}

#[test]
fn an_inactive_workspace_owns_its_hidden_terminal_and_restores_it_from_search() {
    let mut rt=window(1620.,1080.);
    let root=rt.state.active.clone().unwrap();
    let other=rt.state.sessions.iter().find(|r|r.id!=root && !r.archived && r.view==SessionView::Chat).unwrap().id.clone();
    click(&mut rt,"tool-terminal");
    let child=rt.state.ui.shell.clone().unwrap();
    click(&mut rt,"close-terminal");
    assert!(rt.state.ui.panes.hidden.contains(&child));
    dispatch(&mut rt,&format!("open:{other}"));
    assert_eq!(rt.state.ui.root_session.as_ref(),Some(&other));
    let tab=rt.state.sessions.iter().find(|r|r.id==child).unwrap();
    assert_eq!(owner_of(&rt.state,tab).as_ref(),Some(&root));
    dispatch(&mut rt,&format!("open:{child}"));
    assert_eq!(rt.state.ui.root_session.as_ref(),Some(&root));
    assert_eq!(rt.state.active.as_ref(),Some(&root));
    assert_eq!(rt.state.ui.shell.as_ref(),Some(&child));
    assert_eq!(visible(&rt.state).active,child);
    assert!(rt.find("terminal-grid").is_some());
}

#[test]
fn a_hidden_chat_reports_to_its_root_and_reopens_with_its_own_draft() {
    let mut rt=window(1860.,1040.);
    let root=rt.state.active.clone().unwrap();
    let other=rt.state.sessions.iter().find(|r|r.id!=root && !r.archived && r.view==SessionView::Chat).unwrap().id.clone();
    rt.update(|s,tx|prefix(s,"v","side_chat:Attached discussion",tx));flush(&mut rt);
    click(&mut rt,"dialog-accept");
    let child=rt.state.active.clone().unwrap();
    click(&mut rt,"chat-input");rt.paste("attached draft");flush(&mut rt);
    click(&mut rt,&format!("close-chat-{child}"));
    dispatch(&mut rt,&format!("open:{other}"));
    assert!(!sidebar::visible(&rt.state).contains(&child));
    let anchor=rt.state.sessions.iter().find(|r|r.id==root).unwrap();
    assert_eq!(members(&rt.state,anchor).iter().map(|r|&r.id).collect::<Vec<_>>(),[&child]);
    dispatch(&mut rt,&format!("open:{child}"));
    assert_eq!(rt.state.ui.root_session.as_ref(),Some(&root));
    assert_eq!(rt.state.active.as_ref(),Some(&child));
    assert_eq!(chat::selector(&rt.state,"draft"),"attached draft");
    dispatch(&mut rt,"layout.reset");
    assert!(sidebar::visible(&rt.state).contains(&child));
}

#[test]
fn side_chat_handoff_reviews_snapshot_and_appends_only_selected_messages_to_main_draft() {
    let mut rt = window(1860., 1040.);
    let root = rt.state.active.clone().unwrap();
    click(&mut rt, "chat-input");
    rt.paste("Preserve my draft.");
    flush(&mut rt);
    assert_eq!(chat::selector(&rt.state, "draft"), "Preserve my draft.");

    rt.update(|s, tx| prefix(s, "v", "side_chat:Choose the blue theme", tx));
    flush(&mut rt);
    click(&mut rt, "dialog-accept");
    let child = rt.state.active.clone().unwrap();
    assert_ne!(root, child);
    assert_eq!(rt.state.ui.root_session.as_ref(), Some(&root));
    rt.update(|s, tx| {
        chat::event(
            s,
            "",
            "chat.item",
            &json!({"sessionId": child, "item": {"id": "r1", "kind": "reasoning", "text": "Hidden thought"}}),
            tx,
        );
        chat::event(
            s,
            "",
            "chat.item",
            &json!({"sessionId": child, "item": {"id": "a1", "kind": "assistant", "text": "echo: Choose the blue theme"}}),
            tx,
        );
    });
    flush(&mut rt);

    // Side chat exposes Handoff button and /handoff, not /clear.
    assert!(rt.find("chat-handoff").is_some());
    click(&mut rt, "chat-input");
    rt.paste("/clear");
    flush(&mut rt);
    assert!(rt.find("prompt-option-0").is_none());

    // Open and cancel via button.
    click(&mut rt, "chat-handoff");
    assert!(rt.find("handoff-review").is_some());
    click(&mut rt, "handoff-cancel");
    assert!(rt.find("handoff-review").is_none());

    // Attachments block /handoff command.
    rt.update(|s, _| {
        use image::{ExtendedColorType, ImageEncoder};
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&[10, 20, 30, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        chat::attach_png(s, "shot.png".into(), bytes);
    });
    flush(&mut rt);
    click(&mut rt, "chat-input");
    for _ in 0..6 {
        rt.key(rune_ui::KeyEvent { key: rune_ui::Key::Backspace, mods: rune_ui::Mods::NONE });
    }
    rt.paste("/handoff Implement the chosen theme");
    flush(&mut rt);
    click(&mut rt, "chat-send");
    assert!(rt.find("handoff-review").is_none());
    click(&mut rt, "chat-remove-0");

    // /handoff opens review with the command instruction, freezes the snapshot,
    // and appends only checked messages to the main draft without sending.
    click(&mut rt, "chat-send");
    assert!(rt.find("handoff-review").is_some());
    rt.update(|s, tx| {
        chat::event(
            s,
            "",
            "chat.item",
            &json!({"sessionId": child, "item": {"id": "late", "kind": "assistant", "text": "Late streamed reply"}}),
            tx,
        );
    });
    flush(&mut rt);
    click(&mut rt, "handoff-item-0");
    click(&mut rt, "handoff-accept");
    assert!(rt.find("handoff-review").is_none());
    assert_eq!(rt.state.active.as_ref(), Some(&root));
    let draft = chat::selector(&rt.state, "draft");
    let draft = draft.as_str().unwrap();
    assert!(draft.starts_with("Preserve my draft."), "{draft}");
    assert!(draft.contains("Implement the chosen theme"), "{draft}");
    assert!(draft.contains("> Assistant: echo: Choose the blue theme"), "{draft}");
    assert!(!draft.contains("User: Choose the blue theme"), "{draft}");
    assert!(!draft.contains("Hidden thought"), "{draft}");
    assert!(!draft.contains("Late streamed reply"), "{draft}");
    // Side chat command text was cleared after handoff.
    click(&mut rt, &format!("activate-chat-{child}"));
    assert_eq!(chat::selector(&rt.state, "draft"), "");
}
