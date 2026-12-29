use super::*;
use rune_ui::{Env, Mods, Runtime};
use std::fs;
use std::sync::{Arc, mpsc};
use std::time::Duration;

#[test]
fn refuses_to_overwrite_an_external_edit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    write(&path, None, "first")?;
    write(&path, Some("first"), "second")?;
    assert!(write(&path, Some("first"), "third").is_err());
    assert!(write(&path, None, "third").is_err());
    assert_eq!(read(&path)?.as_deref(), Some("second"));
    Ok(())
}

#[test]
fn competing_windows_cannot_overwrite_the_same_layout_revision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    write(&path, None, "original")?;
    let start = std::sync::Barrier::new(2);
    let save = |text| {
        start.wait();
        write(&path, Some("original"), text).is_ok()
    };
    let (a, b) = std::thread::scope(|scope| {
        let first = scope.spawn(|| save("left"));
        let second = save("right");
        (first.join().unwrap(), second)
    });
    assert_ne!(a, b);
    assert_eq!(fs::read_to_string(path)?, if a { "left" } else { "right" });
    Ok(())
}

const MINIMAL: &str = r#"pub fn layout() { ui::slot("chat") }"#;
const RIGHT: &str = include_str!("../../../examples/right.rn");

fn window(path: Option<&Path>, width: f32) -> Runtime<State> {
    let state = State::from_options(Options {
        path: path.map(Path::to_owned),
        bundled: path.is_none(),
        window:None,
        profile:None,
        live: false,
    });
    let mut rt = Runtime::new(
        state,
        view::render,
        (width, 820.),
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
    assert_eq!(rt.state.error, None);
}

fn preview(rt: &mut Runtime<State>, code: &str) {
    rt.update(|s, tx| {
        load(s, false);
        choose(s, code, tx);
        save(s, false, tx);
    });
    flush(rt);
    assert!(previewing(&rt.state));
    assert!(rt.find("script-restore").is_some());
}

#[test]
fn watcher_preserves_a_preview_until_explicit_reload_of_the_same_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    fs::write(&path, RIGHT)?;
    let mut rt = window(Some(&path), 1300.);
    let (wake, ready) = mpsc::channel();
    let (path, file) = rt.state.source.take().unwrap();
    rt.state.watcher = Some(Watcher::new(
        path,
        file,
        Arc::new(move || {
            let _ = wake.send(());
        }),
    )?);
    rt.state.notice = Some("Command finished".into());
    preview(&mut rt, MINIMAL);
    ready.recv_timeout(Duration::from_secs(5))?;
    flush(&mut rt);
    assert!(previewing(&rt.state));
    rt.try_click("script-restore").unwrap();
    ready.recv_timeout(Duration::from_secs(5))?;
    flush(&mut rt);
    assert_eq!(rt.state.root, Scene::compile(RIGHT)?.root);
    assert_eq!(rt.state.settings.script.text.text, RIGHT);
    assert!(!previewing(&rt.state));
    assert_eq!(rt.state.notice.as_deref(), Some("Command finished"));
    Ok(())
}

#[test]
fn edit_can_reach_settings_from_a_sidebar_only_preview() {
    let mut rt = window(None, 1350.);
    let sidebar = r#"pub fn layout() { ui::slot("sidebar") }"#;
    preview(&mut rt, sidebar);
    rt.try_click("script-edit-preview").unwrap();
    flush(&mut rt);
    assert!(rt.find("settings-source").is_some());
    assert!(rt.find("script-restore").is_some());
    assert_eq!(rt.state.settings.script.text.text, sidebar);
}

#[test]
fn restore_click_uses_latest_file_and_resets_the_previewed_draft() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    fs::write(&path, layout::DEFAULT)?;
    let mut rt = window(Some(&path), 460.);
    preview(&mut rt, MINIMAL);
    assert_eq!(read(&path)?.as_deref(), Some(layout::DEFAULT));
    fs::write(&path, RIGHT)?;
    rt.try_click("script-restore").unwrap();
    flush(&mut rt);
    assert_eq!(rt.state.root, Scene::compile(RIGHT)?.root);
    assert!(rt.find("script-preview-bar").is_none());
    rt.update(|s, tx| settings::open(s, "layout", tx));
    flush(&mut rt);
    assert_eq!(rt.state.settings.script.text.text, RIGHT);
    assert!(!rt.state.settings.script.is_dirty());
    assert_eq!(read(&path)?.as_deref(), Some(RIGHT));
    Ok(())
}

#[test]
fn preview_shortcut_works_without_a_script_binding_and_with_focused_input() {
    let mut rt = window(None, 1350.);
    preview(&mut rt, MINIMAL);
    assert!(rt.state.commands.bindings.iter().all(|b| !b.source.contains("ui.rn")));
    assert_eq!(rt.state.commands.hint("reload"),"mod+shift+r");
    assert!(rt.find("script-save-preview").is_none());
    rt.update(|s, tx| s.dispatch("focus_input", tx));
    flush(&mut rt);
    rt.paste("keep this message");
    rt.key(KeyEvent {
        key: Key::Command('r'),
        mods: Mods::CMD | Mods::SHIFT,
    });
    flush(&mut rt);
    assert_eq!(rt.state.root, Scene::bundled().root);
    assert_eq!(rt.state.settings.script.text.text, layout::DEFAULT);
    assert!(rt.find("script-restore").is_none());
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("keep this message"))
    );
}

#[test]
fn terminal_cannot_consume_the_preview_escape_shortcut() {
    let mut rt = window(None, 1350.);
    preview(&mut rt, MINIMAL);
    rt.update(|s, tx| s.dispatch("terminal", tx));
    flush(&mut rt);
    rt.try_click("terminal-grid").unwrap();
    rt.key(KeyEvent {
        key: Key::Command('r'),
        mods: Mods::CMD | Mods::SHIFT,
    });
    flush(&mut rt);
    assert!(!previewing(&rt.state));
    assert_eq!(rt.state.root, Scene::bundled().root);
    assert!(rt.find("terminal-grid").is_some());
}

#[test]
fn failure_keeps_preview_recoverable_and_removal_restores_defaults() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    fs::write(&path, RIGHT)?;
    let mut rt = window(Some(&path), 1300.);
    preview(&mut rt, MINIMAL);
    fs::write(&path, "pub fn layout() {")?;
    rt.try_click("script-restore").unwrap();
    flush(&mut rt);
    assert!(rt.state.diagnostic.is_some());
    assert_eq!(rt.state.root, Scene::compile(MINIMAL)?.root);
    assert!(rt.find("script-restore").is_some());
    fs::remove_file(&path)?;
    rt.try_click("script-restore").unwrap();
    flush(&mut rt);
    assert!(rt.state.diagnostic.is_none());
    assert!(!previewing(&rt.state));
    assert_eq!(rt.state.root, Scene::bundled().root);
    assert_eq!(rt.state.settings.script.text.text, layout::DEFAULT);
    assert_eq!(rt.state.settings.script.original, None);
    assert!(!path.exists());
    Ok(())
}

#[test]
fn preview_save_persists_the_layout_and_reports_a_stale_file_in_the_editor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    let mut rt = window(Some(&path), 1300.);
    preview(&mut rt, RIGHT);
    rt.try_click("script-save-preview").unwrap();
    flush(&mut rt);
    assert_eq!(read(&path)?.as_deref(), Some(RIGHT));
    assert!(!rt.state.settings.script.is_dirty());
    assert!(!previewing(&rt.state));
    preview(&mut rt, MINIMAL);
    fs::write(&path, layout::DEFAULT)?;
    rt.try_click("script-save-preview").unwrap();
    flush(&mut rt);
    assert!(previewing(&rt.state));
    assert_eq!(rt.state.settings.tab, "layout");
    assert!(
        rt.state
            .settings
            .script
            .error
            .as_ref()
            .unwrap()
            .contains("changed on disk")
    );
    assert_eq!(rt.state.settings.script.text.text, MINIMAL);
    assert_eq!(read(&path)?.as_deref(), Some(layout::DEFAULT));
    Ok(())
}

#[test]
fn editor_reload_uses_the_current_file_and_keeps_a_single_undo() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    fs::write(&path, layout::DEFAULT)?;
    let mut rt = window(Some(&path), 1300.);
    preview(&mut rt, RIGHT);
    rt.try_click("script-edit-preview").unwrap();
    flush(&mut rt);
    fs::write(&path, MINIMAL)?;
    rt.try_click("script-disk").unwrap();
    flush(&mut rt);
    assert!(!previewing(&rt.state));
    assert_eq!(rt.state.settings.script.text.text, MINIMAL);
    assert_eq!(rt.state.root, Scene::compile(MINIMAL)?.root);
    assert!(!rt.state.settings.script.is_dirty());
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods::CMD,
    });
    flush(&mut rt);
    assert_eq!(rt.state.settings.script.text.text, RIGHT);
    assert!(rt.state.settings.script.is_dirty());
    assert_eq!(fs::read_to_string(&path)?, MINIMAL);
    Ok(())
}

#[test]
fn unrelated_drafts_survive_restore_and_external_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    fs::write(&path, layout::DEFAULT)?;
    let mut rt = window(Some(&path), 1300.);
    preview(&mut rt, RIGHT);
    rt.try_click("script-edit-preview").unwrap();
    flush(&mut rt);
    rt.update(|s, tx| choose(s, MINIMAL, tx));
    rt.try_click("script-restore").unwrap();
    flush(&mut rt);
    assert!(!previewing(&rt.state));
    assert_eq!(rt.state.settings.script.text.text, MINIMAL);
    rt.update(reload);
    assert_eq!(rt.state.settings.script.text.text, MINIMAL);

    preview(&mut rt, RIGHT);
    rt.update(|s, tx| {
        changed(
            s,
            Ok(Snapshot {
                scene: Scene::bundled(),
                source: Some(layout::DEFAULT.to_owned()),
            }),
            tx,
        )
    });
    assert!(previewing(&rt.state));
    fs::write(&path, MINIMAL)?;
    let update = Snapshot::poll(&mut ProjectFile::new(path), true).unwrap();
    rt.update(|s, tx| changed(s, update, tx));
    flush(&mut rt);
    assert!(!previewing(&rt.state));
    assert_eq!(rt.state.root, Scene::compile(MINIMAL)?.root);
    assert_eq!(rt.state.settings.script.text.text, RIGHT);
    assert!(rt.state.settings.script.is_dirty());
    Ok(())
}
