//! Exercise the shipped palette, binding resolution and dispatch path. This
//! fixture is independent of the current native command declarations.
use super::*;
use rune_ui::{KeyEvent, Mods};
use saturn_rune::commands::{ACTIONS, find};

fn reference() -> Value {
    serde_json::from_str::<Value>(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/parity/baseline.json"
    )))
    .unwrap()["main"]
        .take()
}

fn sample(tx: &mut Tx) -> State {
    let mut s = State::from_options(Options {
        bundled: true,
        ..Default::default()
    });
    s.drain(tx);
    assert!(s.sample && s.client.is_none() && s.active.is_some());
    s
}

fn key(spec: &str) -> KeyEvent {
    let mut parts = spec.split('+');
    let mut mods = Mods::NONE;
    let key = loop {
        let part = parts.next().unwrap();
        match part {
            "Ctrl" => mods.ctrl = true,
            "Alt" => mods.alt = true,
            "Shift" => mods.shift = true,
            "ArrowLeft" => break Key::Left,
            "ArrowRight" => break Key::Right,
            "ArrowUp" => break Key::Up,
            "ArrowDown" => break Key::Down,
            "Enter" | "enter" => break Key::Enter,
            "Tab" | "tab" => break Key::Tab,
            "escape" => break Key::Escape,
            "Space" => break Key::Text(" ".into()),
            "" if spec == "+" => break Key::Text("+".into()),
            other => break Key::Text(other.to_lowercase()),
        }
    };
    KeyEvent { key, mods }
}

#[test]
fn every_original_action_is_reachable_by_id_in_the_bundled_command_palette() {
    let reference = reference();
    let actions = reference["actions"].as_object().unwrap();
    assert_eq!(actions.len(), 52);
    for id in actions.keys() {
        let mut tx = Tx::default();
        let mut s = sample(&mut tx);
        let action = find(id).unwrap();
        assert_eq!(action.id, id);
        assert!(!action.label.trim().is_empty());
        open(&mut s, &mut tx);
        s.ui.palette.input = TextEdit::new(id);
        let rows = choices(&s);
        let matches = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.action == *id)
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), 1, "{id}");
        let (index, hit) = matches[0];
        assert!(!hit.title.is_empty(), "{id}");
        choose(&mut s, index, &mut tx);
        assert!(
            !s.error
                .as_deref()
                .is_some_and(|e| e.starts_with("Unknown workspace")),
            "{id}: {:?}",
            s.error
        );
        assert_eq!(s.ui.palette.open, id == "palette", "{id}");
        let page = match id.as_str() {
            "view.board" => "tasks",
            "view.bots" => "bots",
            "view.sessions" => "threads",
            "view.forge" => "review",
            "view.wiki" => "wiki",
            "view.settings" | "keys.help" => "settings",
            "view.usage" => "usage",
            "design" => "design",
            "view.services" => {
                assert!(s.ui.inspector);
                continue;
            }
            "composer" | "session.view" | "settle" => {
                assert!(s.ui.dialog.visible(), "{id}");
                continue;
            }
            "pane.zoom" => {
                assert!(s.ui.panes.zoom);
                continue;
            }
            "editor" => {
                assert!(!s.ui.editor_open());
                continue;
            }
            "device" => {
                assert!(s.ui.device);
                continue;
            }
            "browser" => {
                assert!(crate::browser::visible(&s));
                continue;
            }
            "prefix" | "windows" | "windows.quick" => {
                assert!(commands::feedback(&s).is_some());
                continue;
            }
            _ => continue,
        };
        assert_eq!(s.page, page, "{id}");
    }
}

#[test]
fn ordinary_shortcuts_resolve_to_the_original_action_with_correct_focus() {
    let tx = &mut Tx::default();
    let s = sample(tx);
    let reference = reference();
    let actions = reference["actions"].as_object().unwrap();
    for (id, value) in actions {
        let spec = value.as_str().unwrap();
        if spec.is_empty() {
            continue;
        }
        let actual = s.commands.binding(&key(spec), tx);
        if matches!(id.as_str(), "terminal.copy" | "terminal.paste") {
            assert!(
                actual.is_none(),
                "Terminal clipboard escaped its focus scope"
            );
            assert_eq!(s.commands.hint(id), spec);
        } else {
            assert_eq!(actual, Some(id.as_str()), "{spec} -> {id}");
        }
    }
    for i in 1..=9 {
        let action = format!("tab:{i}");
        assert_eq!(
            s.commands.binding(&key(&format!("Alt+{i}")), tx),
            Some(action.as_str())
        );
    }
    for action in ACTIONS {
        assert_eq!(
            ACTIONS
                .iter()
                .filter(|other| other.id == action.id || other.target == action.target)
                .count(),
            1,
            "{}",
            action.id
        );
    }
}

#[test]
fn plain_keys_keep_window_mode_until_leave_and_prefix_consumes_one_action() {
    let reference = reference();
    for (keys, action) in reference["windowKeys"].as_object().unwrap() {
        let mut tx = Tx::default();
        let mut s = sample(&mut tx);
        assert!(commands::preview(&mut s, &key("Ctrl+Shift+Space"), &mut tx));
        assert!(commands::feedback(&s).is_some());
        let keys = if keys == "1…9" { "1" } else { keys };
        assert!(commands::preview(&mut s, &key(keys), &mut tx), "{keys}");
        assert_eq!(
            commands::feedback(&s).is_none(),
            action == "leave",
            "{keys}"
        );
        match action.as_str().unwrap() {
            "zoom" => assert!(s.ui.panes.zoom),
            "editor" | "close" => assert!(!s.ui.editor_open()),
            "resize 5" | "resize -5" | "layout" => assert!(s.ui.adjusted, "{keys}"),
            "pane by index" | "focus Left" => assert_eq!(s.ui.panes.active, MAIN),
            _ => {}
        }
    }
    for spec in reference["sessionPrefix"].as_array().unwrap() {
        let mut tx = Tx::default();
        let mut s = sample(&mut tx);
        let name = spec.as_str().unwrap();
        assert!(commands::preview(&mut s, &key("Ctrl+A"), &mut tx));
        assert!(commands::feedback(&s).is_some());
        assert!(commands::preview(
            &mut s,
            &key(if name == "1…9" { "1" } else { name }),
            &mut tx
        ));
        if matches!(name, "v" | "-" | "%") {
            assert!(commands::feedback(&s).is_some());
            assert!(commands::preview(&mut s, &key("t"), &mut tx));
        }
        assert!(commands::feedback(&s).is_none(), "{name}");
        if matches!(name, "s" | ",") {
            assert!(s.ui.dialog.visible(), "{name}");
        }
    }
}

#[test]
fn explicit_action_id_wins_over_the_same_title_from_the_repository() {
    let tx = &mut Tx::default();
    let mut s = sample(tx);
    open(&mut s, tx);
    s.ui.palette.input.text = "view.board".into();
    s.ui.palette.repository.rows.push(repository::Run {
        kind: "command",
        name: "view.board".into(),
        detail: "checkout action".into(),
    });
    let items = choices(&s);
    assert!(items.iter().any(|r| r.action == "repo-run:0"));
    assert_eq!(items[0].action, "view.board");
    choose(&mut s, 0, tx);
    assert_eq!(s.page, "tasks");
}

#[test]
fn command_prefix_is_explicit_and_only_the_global_finder_switches() {
    let mut tx = Tx::default();
    let mut s = sample(&mut tx);
    for mode in [
        "find.tasks",
        "find.docs",
        "find.files",
        "find.threads",
        "find.projects",
        "find.all",
    ] {
        find::open(&mut s, mode, &mut tx);
        s.ui.palette.input = TextEdit::new("view.settings");
        assert!(!choices(&s).iter().any(|row| row.action == "view.settings"));
        s.ui.palette.input = TextEdit::new(">view.settings");
        let matches = choices(&s);
        if mode == "find.all" {
            assert_eq!(matches.first().unwrap().action, "view.settings");
            choose(&mut s, 0, &mut tx);
            assert_eq!(s.page, "settings");
        } else {
            assert!(!matches.iter().any(|row| row.action == "view.settings"));
        }
    }
}

#[test]
fn keyboard_highlight_survives_late_results_and_does_not_run_a_replacement() {
    let choice = |action: &str| Choice {
        group: "Projects",
        title: action.into(),
        hint: String::new(),
        action: action.into(),
        rank: 1,
    };
    let mut p = Palette {
        selected: Some("project:second".into()),
        ..Default::default()
    };
    let mut rows = vec![choice("project:first"), choice("project:second")];
    assert_eq!(p.highlighted(&rows), Some(1));
    rows.insert(0, choice("result:0"));
    assert_eq!(p.highlighted(&rows), Some(2));
    rows.pop();
    assert_eq!(p.highlighted(&rows), None);
    p.input.text = "other".into();
    assert_eq!(p.highlighted(&rows), Some(0));
}
