use super::*;
use std::fs;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::Duration;

const SESSION: &str = "session-status";

fn host(dir: &Path) -> Host {
    let mut host = Host::new(true, false);
    host.root = dir.join("extensions");
    host.profile_path = dir.join("state/desktop-extensions.toml");
    host.refresh();
    assert!(host.error.is_none(), "{:?}", host.error);
    host
}

fn plugin(root: &Path, id: &str, version: u8, slot: &str, body: &str) -> Result<()> {
    let dir = root.join(id);
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("plugin.toml"),
        format!("api = 1\nname = 'Local status'\nversion = '{version}'\nslot = '{slot}'\n"),
    )?;
    fs::write(dir.join("ui.rn"), format!("pub fn layout() {{ {body} }}"))?;
    Ok(())
}

#[test]
fn creating_from_the_sample_cannot_reuse_an_old_live_grant() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut live = host(dir.path());
    let code = r#"pub fn layout() { ui::row([ui::text("One")]) }"#;
    live.create("test", Slot::Toolbar, code)?;
    live.toggle("test", false);
    live.toggle("test", true);
    assert!(live.node(Slot::Toolbar).is_some());
    fs::remove_dir_all(live.root.join("test"))?;
    let mut sample = Host::new(false, false);
    sample.root = live.root.clone();
    sample.profile_path = live.profile_path.clone();
    sample.refresh();
    assert!(sample.current(Slot::Toolbar).is_none());
    assert!(sample.create("test", Slot::Toolbar, code).is_err());
    assert!(!live.root.join("test").exists());
    live.forget("test");
    sample.create("test", Slot::Toolbar, code)?;
    live.refresh();
    assert!(live.node(Slot::Toolbar).is_none());
    Ok(())
}

#[test]
fn layout_consent_only_applies_to_the_exact_local_path_and_keeps_plugin_choices() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ui.rn");
    let mut live = host(dir.path());
    live.toggle(SESSION, false);
    assert!(!live.trusts_layout(&path));
    let mut other = host(dir.path());
    live.prefer_layout(Some(&path))?;
    assert!(!path.exists());
    assert!(other.prefer_layout(None).is_err());
    let mut reloaded = host(dir.path());
    assert!(reloaded.trusts_layout(&path));
    assert!(!reloaded.trusts_layout(&dir.path().join("other/ui.rn")));
    assert_eq!(reloaded.current(Slot::Statusbar), Some(SESSION));
    for (live, bundled) in [(true, true), (false, false)] {
        let mut window = Host::new(live, bundled);
        window.profile_path = reloaded.profile_path.clone();
        assert!(!window.trusts_layout(&path));
        assert!(window.prefer_layout(Some(&path)).is_err());
    }
    reloaded.prefer_layout(None)?;
    assert!(!host(dir.path()).trusts_layout(&path));
    assert_eq!(host(dir.path()).current(Slot::Statusbar), Some(SESSION));
    Ok(())
}

#[test]
fn permissions_are_local_versioned_and_revocable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut first = host(dir.path());
    assert!(first.node(Slot::Statusbar).is_none());
    first.toggle(SESSION, false);
    assert_eq!(first.node(Slot::Statusbar).unwrap().0, SESSION);
    let restored = host(dir.path());
    assert_eq!(restored.node(Slot::Statusbar), first.node(Slot::Statusbar));

    plugin(
        &first.root,
        SESSION,
        1,
        "statusbar",
        r#"ui::row([ui::text("Local")])"#,
    )?;
    first.refresh();
    assert!(first.node(Slot::Statusbar).is_none());
    assert_eq!(first.unmounted().collect::<Vec<_>>(), [SESSION]);
    // A package taking the name of a built-in does not inherit approval.
    first.toggle(SESSION, false);
    assert!(first.pending.is_some());
    assert!(first.node(Slot::Statusbar).is_none());
    first.toggle(SESSION, true);
    assert!(first.node(Slot::Statusbar).is_some());
    let mut second = host(dir.path());
    assert_eq!(second.node(Slot::Statusbar), first.node(Slot::Statusbar));
    plugin(
        &first.root,
        SESSION,
        2,
        "statusbar",
        r#"ui::row([ui::text("New")])"#,
    )?;
    second.refresh();
    assert!(second.node(Slot::Statusbar).is_none());
    assert!(host(dir.path()).node(Slot::Statusbar).is_none());
    second.forget(SESSION);
    let fresh = host(dir.path());
    assert!(fresh.unmounted().next().is_none());
    assert!(fresh.node(Slot::Statusbar).is_none());
    Ok(())
}

#[test]
fn failed_replacement_preserves_the_working_bar_and_profile() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut current = host(dir.path());
    current.toggle(SESSION, false);
    plugin(
        &current.root,
        "mine",
        1,
        "statusbar",
        r#"ui::row([ui::button("Run", "user.run")])"#,
    )?;
    current.refresh();
    current.toggle("mine", false);
    current.toggle("mine", true);
    assert!(current.error.is_some());
    assert_eq!(current.current(Slot::Statusbar), Some(SESSION));
    assert_eq!(host(dir.path()).current(Slot::Statusbar), Some(SESSION));
    plugin(
        &current.root,
        "mine",
        1,
        "statusbar",
        r#"ui::row([ui::value("connection")])"#,
    )?;
    current.refresh();
    current.toggle("mine", false);
    current.toggle("mine", true);
    assert_eq!(current.current(Slot::Statusbar), Some("mine"));
    assert_eq!(current.mounted.len(), 1);
    current.toggle("mine", false);
    assert!(current.error.is_none(),"{:?}",current.error);
    assert!(current.node(Slot::Statusbar).is_none());
    assert!(host(dir.path()).node(Slot::Statusbar).is_none());
    Ok(())
}

#[test]
fn simultaneous_windows_cannot_overwrite_an_unseen_profile_edit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut first = host(dir.path());
    let mut other = host(dir.path());
    first.toggle(SESSION, false);
    other.toggle(SESSION, false);
    assert!(other.error.as_ref().unwrap().contains("Another window"));
    other.refresh();
    assert_eq!(other.current(Slot::Statusbar), Some(SESSION));
    Ok(())
}

#[test]
fn editing_one_provider_keeps_the_other_and_never_activates_a_new_version() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut current = host(dir.path());
    let (wake, ready) = mpsc::channel();
    current.setup(Arc::new(move || {
        let _ = wake.send(());
    }));
    current.toggle(SESSION, false);
    plugin(
        &current.root,
        "mine",
        1,
        "toolbar",
        r#"ui::row([ui::text("One")])"#,
    )?;
    current.refresh();
    current.toggle("mine", false);
    current.toggle("mine", true);
    let first = current.node(Slot::Toolbar).unwrap().1.clone();
    let update = |s: &mut Host, version, body| -> Result<()> {
        plugin(&s.root, "mine", version, "toolbar", body)?;
        ready.recv_timeout(Duration::from_secs(5))?;
        assert!(s.poll());
        assert_eq!(s.node(Slot::Statusbar).unwrap().0, SESSION);
        Ok(())
    };
    update(&mut current, 1, "fn {")?;
    assert_eq!(current.node(Slot::Toolbar).unwrap().1, &first);
    assert!(
        current
            .issue(current.packages.iter().find(|p| p.id == "mine").unwrap())
            .is_some()
    );
    update(&mut current, 1, r#"ui::row([ui::text("Two")])"#)?;
    assert_ne!(current.node(Slot::Toolbar).unwrap().1, &first);
    update(&mut current, 2, r#"ui::row([ui::text("Unapproved")])"#)?;
    assert!(current.node(Slot::Toolbar).is_none());
    current.refresh();
    assert!(current.node(Slot::Toolbar).is_none());
    Ok(())
}

#[test]
fn renewed_directory_needs_its_own_approval_even_for_the_same_version()->Result<()>{
    let dir=tempfile::tempdir()?;
    let mut live=host(dir.path());
    plugin(&live.root,"mine",1,"statusbar",r#"ui::row([ui::text("Approved")])"#)?;
    live.refresh();
    live.toggle("mine",false);
    live.toggle("mine",true);
    assert!(live.node(Slot::Statusbar).is_some());
    fs::rename(live.root.join("mine"),dir.path().join("previous"))?;
    plugin(&live.root,"mine",1,"statusbar",r#"ui::row([ui::text("Other")])"#)?;
    live.refresh();
    assert!(live.node(Slot::Statusbar).is_none());
    assert_eq!(live.unmounted().next(),Some("mine"));
    live.toggle("mine",false);
    assert!(live.node(Slot::Statusbar).is_none());
    live.toggle("mine",true);
    assert!(host(dir.path()).node(Slot::Statusbar).is_some());
    Ok(())
}
