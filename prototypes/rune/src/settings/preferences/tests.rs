use super::*;

fn sample() -> (State, Tx) {
    let mut s = State::from_options(Options {
        bundled: true,
        ..Default::default()
    });
    let mut tx = Tx::default();
    s.drain(&mut tx);
    (s, tx)
}

#[test]
fn legacy_config_uses_typed_defaults_and_keeps_unrecognized_entries() {
    let raw = json!({"appearance":"unknown","while_busy":"steer","machine_icons":{"bad":true},"agent_cards":"hidden",
        "sync_to":["host",2],"browser_zoom":125,"future":42,"default_agent":"codex","snap_limit":-1,"sound_input":"true"});
    let resolved = clean(&raw);
    assert_eq!(resolved["sound_input"], false);
    assert_eq!(resolved["appearance"], "dark");
    assert_eq!(resolved["snap_limit"], 5);
    assert_eq!(resolved["machine_icons"], json!({}));
    assert_eq!(resolved["sync_to"], json!([]));
    assert_eq!(resolved["while_busy"], "steer");
    assert_eq!(resolved["browser_zoom"], 125);
    assert_eq!(resolved["agent_cards"], "hidden");
    assert_eq!(resolved["future"], 42);
    assert!(
        sparse(defaults().clone())
            .as_object()
            .unwrap()
            .values()
            .all(Value::is_null)
    );
}

#[test]
fn native_controls_follow_system_appearance_and_reset_to_the_script() {
    let (mut s, mut tx) = sample();
    let original = s.theme.background;
    apply(&mut s, &json!({"appearance":"system"}));
    s.settings.preferences.host.set(Some((true, true)));
    tick(&mut s, &mut tx);
    assert_eq!(s.theme.background, 0xffffff);
    assert_eq!(s.theme.text, 0x1d1d1f);
    s.settings.preferences.host.set(Some((false, true)));
    tick(&mut s, &mut tx);
    assert_eq!(s.theme.background, original);
    apply(&mut s, &json!({"appearance":"light","chat_width":"narrow"}));
    assert_eq!(s.theme.message_width, 600.);
    assert_eq!(s.theme.background, 0xffffff);
    apply(&mut s, &json!({}));
    assert_eq!(s.theme.background, original);
    assert_eq!(s.theme.message_width, s.settings.script_width);
}

#[test]
fn queued_edits_are_visible_and_late_snapshots_do_not_revert_them() {
    let (mut s, mut tx) = sample();
    patch(&mut s, "chat_width", json!("wide"), &mut tx);
    patch(&mut s, "chat_width", json!("narrow"), &mut tx);
    patch(&mut s, "confirm_archive", json!(false), &mut tx);
    apply(&mut s, &json!({"chat_width":"wide"}));
    assert_eq!(s.preference("chat_width"), "narrow");
    assert!(!s.flag("confirm_archive"));
    s.drain(&mut tx);
    s.drain(&mut tx);
    assert_eq!(s.preference("chat_width"), "narrow");
    assert!(!s.flag("confirm_archive"));
    patch(&mut s, "confirm_archive", json!(true), &mut tx);
    s.drain(&mut tx);
    assert!(s.flag("confirm_archive"));
}
