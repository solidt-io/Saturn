use super::*;
use saturn_base::config::PluginsConfig;
use std::fs;

fn window() -> State {
    let mut s = State::from_options(Options {
        bundled: true,
        ..Default::default()
    });
    // Deliver replies in test order, without reading the user's config.
    s.memory = None;
    s
}

#[test]
fn the_window_keeps_only_the_selected_themes_css() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    for (id, kind) in [("nord", "theme"), ("my-plugin", "plugin")] {
        let root = dir.path().join("plugins").join(id);
        fs::create_dir_all(&root)?;
        fs::write(root.join("plugin.toml"), format!("kind = '{kind}'"))?;
        fs::write(root.join("style.css"), ":root { --content: #181918 }")?;
        fs::write(root.join("main.js"), "saturn.pane({}); throw new Error('classic only')")?;
    }
    let cfg = PluginsConfig {
        theme: Some("nord".into()),
        enabled: vec!["my-plugin".into()],
    };
    let registry = saturn_tools::plugins::state(dir.path(), &cfg);
    assert_eq!(registry.code.len(), 2);
    let mut s = window();
    changed(&mut s, json!(registry));
    let state = s.settings.plugins.installed.as_ref().unwrap();
    assert!(s.settings.plugins.item("my-plugin").unwrap().active);
    assert_eq!(s.settings.plugins.migration["my-plugin"][0].api,"pane");
    assert_eq!(state.code.len(), 1);
    assert_eq!(state.code[0].id, "nord");
    assert!(state.code[0].js.is_none());
    assert_eq!(s.theme.background, 0x181918);
    let custom = Scene::compile(
        r#"pub fn layout() {
        ui::color("ink", 0x775599);
        ui::slot("chat")
    }"#,
    )?;
    let own = custom.theme.clone();
    s.install(custom);
    assert_eq!(s.theme.ink, 0x775599);
    assert_eq!(s.theme.background, 0x181918);
    changed(
        &mut s,
        json!(saturn_tools::plugins::state(
            dir.path(),
            &PluginsConfig::default()
        )),
    );
    assert!(
        s.settings
            .plugins
            .installed
            .as_ref()
            .unwrap()
            .code
            .is_empty()
    );
    assert!(!s.settings.plugins.palettes.contains_key("nord"));
    assert_eq!(s.theme, own);
    Ok(())
}

#[test]
fn inactive_local_themes_have_previews_without_changing_the_window() -> anyhow::Result<()> {
    use saturn_tools::plugins::{create, state, with_theme_previews};
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let dusk = create(root, "dusk", PluginKind::Theme)?;
    fs::write(dusk.join("style.css"), ":root { --content: #131521 }")?;
    let mut s = window();
    let own = s.theme.clone();
    let cfg = PluginsConfig::default();
    changed(&mut s, json!(with_theme_previews(root, state(root, &cfg))));
    assert_eq!(s.settings.plugins.palettes["dusk"].background, 0x131521);
    assert_eq!(s.theme, own);
    changed(&mut s, json!(state(root, &cfg)));
    assert_eq!(s.settings.plugins.palettes["dusk"].background, 0x131521);
    fs::write(dusk.join("style.css"), ":root { --content: #181920 }")?;
    changed(&mut s, json!(with_theme_previews(root, state(root, &cfg))));
    assert_eq!(s.settings.plugins.palettes["dusk"].background, 0x181920);
    assert_eq!(s.theme, own);
    fs::remove_file(dusk.join("style.css"))?;
    changed(&mut s, json!(state(root, &cfg)));
    assert!(!s.settings.plugins.palettes.contains_key("dusk"));
    Ok(())
}

#[test]
fn events_win_over_pending_reads_and_reconnects_drop_old_replies() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let registry = |id: &str| {
        json!(saturn_tools::plugins::state(
            dir.path(),
            &PluginsConfig {
                theme: Some(id.to_owned()),
                ..Default::default()
            }
        ))
    };
    let mut s = window();
    let mut tx = Tx::default();
    let read = |s: &mut State| {
        request(s, "plugins.get", json!({}));
        s.pending.remove(&s.sequence).unwrap()
    };
    let before = read(&mut s);
    changed(&mut s, registry("nord"));
    before(&mut s, Ok(registry("paper")), &mut tx);
    assert_eq!(s.theme.background, 0x2e3440);
    assert!(!s.settings.plugins.loading);
    let stale = read(&mut s);
    disconnect(&mut s);
    let current = read(&mut s);
    stale(&mut s, Err("stale connection".into()), &mut tx);
    assert!(s.settings.plugins.loading);
    assert!(s.settings.plugins.error.is_none());
    current(&mut s, Ok(registry("paper")), &mut tx);
    assert_eq!(s.theme.background, 0x1a1815);
    assert!(!s.settings.plugins.loading);
    changed(&mut s, json!({"unexpected":true}));
    assert!(s.settings.plugins.error.is_some());
    assert_eq!(s.theme.background, 0x1a1815);
    Ok(())
}
