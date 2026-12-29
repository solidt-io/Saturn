use super::*;
use std::fs;
use std::os::unix::fs::symlink;

fn fixture(initial:&str) -> Result<(tempfile::TempDir,profile::Store,PathBuf)>{
    let dir=tempfile::tempdir()?;
    let paths=paths::Paths {config:dir.path().join("config"), data:dir.path().join("data"),state:dir.path().join("state")};
    let root=paths.config.join("extensions/cycle-planner");
    fs::create_dir_all(root.join("migrations"))?;
    fs::create_dir_all(paths.config.join("profiles"))?;
    fs::write(paths.config.join("profiles/desktop.toml"),initial)?;
    let source=Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/rune/extensions/cycle-planner");
    for name in ["ui.rn","actions.rn","plugin.toml","migrations/001.sql"]{fs::copy(source.join(name),root.join(name))?;}
    Ok((dir,profile::Store::new(paths)?,root))
}

fn change(store:&profile::Store,profile:&Profile,op:Operation)->Result<Change>{
    let id="cycle-planner";
    let digest=match op{
        Operation::Install|Operation::Develop|Operation::Update=>store.source(id)?.0.checksum,
        Operation::Rollback=>profile.packages[id].previous.as_ref().unwrap().release()?.checksum,
        _=>String::new(),
    };
    let stamp = store.source(id).ok().and_then(|(_,stamp)|stamp);
    Ok(Change{operation:op,id:id.to_string(),revision:profile.revision,digest,stamp})
}

fn apply(store:&profile::Store,profile:&Profile,op:Operation)->Result<Profile>{
    Ok(store.apply(profile,change(store,profile,op)?)?.profile)
}

#[test]
fn desktop_approval_is_bound_to_the_source_and_the_profile()->Result<()>{
    let (_dir,store,root)=fixture("profile='minimal'")?;
    let initial=store.initialize()?;
    assert!(!initial.packages["saturn.sql"].enabled);
    let list=store.catalog(initial.clone(),Generation::build(&initial)?)?;
    assert!(list.available.contains_key("cycle-planner"));
    assert!(list.generation.panels.is_empty());
    assert!(list.generation.editors.is_empty());
    let reviewed=change(&store,&initial,Operation::Develop)?;
    let path=root.join("ui.rn");
    let script=fs::read_to_string(&path)?;
    fs::write(&path,script.replace("Cycle Planner","Sprint Planner"))?;
    assert!(store.apply(&initial,reviewed).is_err());
    let current=apply(&store,&initial,Operation::Develop)?;
    let generation=Generation::build(&current)?;
    assert_eq!(generation.panels["cycles"].name,"Sprint Planner");
    assert!(apply(&store,&initial,Operation::Develop).is_err(),"a second window lost its revision");
    let changed=fs::read_to_string(root.join("plugin.toml"))?.replace("\"ui.views\"","\"ui.views\",\"sessions.read\"");
    fs::write(root.join("plugin.toml"),changed)?;
    assert!(store.development("cycle-planner",&current.packages["cycle-planner"]).is_err());
    assert_eq!(store.load()?, current);
    Ok(())
}

#[test]
fn pin_upgrade_rollback_disable_and_uninstall_keep_external_files()->Result<()>{
    let (_dir,store,root)=fixture("profile='standard'")?;
    let initial=store.initialize()?;
    assert!(initial.packages["saturn.sql"].enabled);
    let stable=apply(&store,&initial,Operation::Install)?;
    let pinned=apply(&store,&stable,Operation::Pin)?;
    let path=root.join("ui.rn");
    fs::write(&path,"pub fn layout(){broken")?;
    assert!(apply(&store,&pinned,Operation::Update).is_err());
    let unpinned=apply(&store,&pinned,Operation::Unpin)?;
    assert!(apply(&store,&unpinned,Operation::Update).is_err());
    assert_eq!(store.load()?,unpinned);
    let original=stable.packages["cycle-planner"].release.release()?;
    fs::write(&path,original.file("ui.rn")?.replace("Cycle Planner","Updated planner"))?;
    let updated=apply(&store,&unpinned,Operation::Update)?;
    assert_eq!(Generation::build(&updated)?.panels["cycles"].name,"Updated planner");
    let reverted=apply(&store,&updated,Operation::Rollback)?;
    assert_eq!(Generation::build(&reverted)?.panels["cycles"].name,"Cycle Planner");
    assert_eq!(Generation::build(&reverted)?.panels["cycles"].checksum,Generation::build(&updated)?.panels["cycles"].checksum);
    let disabled=apply(&store,&reverted,Operation::Disable)?;
    assert!(Generation::build(&store.initialize()?)?.panels.is_empty());
    let clean=apply(&store,&disabled,Operation::Forget)?;
    assert!(!clean.packages.contains_key("cycle-planner"));
    assert!(fs::read_to_string(path)?.contains("Updated planner"));
    Ok(())
}

#[test]
fn no_discovery_grant_or_live_edits_across_replaced_directories()->Result<()>{
    let (dir,store,root)=fixture("disable=['saturn.sql']")?;
    let initial=store.initialize()?;
    assert!(!initial.packages["saturn.sql"].enabled);
    let running=apply(&store,&initial,Operation::Develop)?;
    let old=dir.path().join("replaced");
    fs::rename(&root,&old)?;
    symlink(&old,&root)?;
    assert!(store.source("cycle-planner").is_err());
    fs::remove_file(&root)?;
    fs::create_dir_all(root.join("migrations"))?;
    for name in ["ui.rn","actions.rn","plugin.toml","migrations/001.sql"]{fs::copy(old.join(name),root.join(name))?;}
    let current=&running.packages["cycle-planner"];
    assert!(store.development("cycle-planner",current).is_err());
    assert!(apply(&store,&running,Operation::Update).is_err());
    assert_eq!(Generation::build(&store.load()?)?.panels["cycles"].name,"Cycle Planner");
    fs::remove_file(root.join("ui.rn"))?;
    symlink(old.join("ui.rn"),root.join("ui.rn"))?;
    assert!(store.source("cycle-planner").is_err());
    Ok(())
}

#[test]
fn broken_edits_do_not_block_other_packages_or_recompile_forever()->Result<()>{
    let (dir,store,root)=fixture("profile='minimal'")?;
    let first=apply(&store,&store.initialize()?,Operation::Develop)?;
    let other=saturn_tools::starter::create(&dir.path().join("config"),"memo","panel")?;
    let change=Change{id:"memo".into(),operation:Operation::Develop,revision:first.revision,digest:store.source("memo")?.0.checksum,stamp:store.source("memo")?.1};
    let active=store.apply(&first,change)?.profile;
    let path=root.join("ui.rn");
    let working=fs::read_to_string(&path)?;
    fs::write(&path,"pub fn layout(){broken")?;
    let other=other.join("ui.rn");
    fs::write(&other,fs::read_to_string(&other)?.replace("\"memo\", \"memo\"","\"memo\", \"My notebook\""))?;
    let mut watch=worker::Watcher::default();
    assert!(watch.tick(&store,&active)?.is_none());
    let partial=watch.tick(&store,&active)?.unwrap();
    assert_eq!(partial.profile,store.load()?);
    assert_eq!(partial.profile.revision,active.revision+1);
    assert_eq!(partial.generation.panels["memo"].name,"My notebook");
    assert_eq!(partial.generation.panels["cycles"].name,"Cycle Planner");
    assert_eq!(partial.errors.keys().map(String::as_str).collect::<Vec<_>>(),["cycle-planner"]);
    assert!(watch.tick(&store,&partial.profile)?.is_none());
    fs::write(&path,&working)?;
    assert!(watch.tick(&store,&partial.profile)?.is_none());
    let healthy=watch.tick(&store,&partial.profile)?.unwrap();
    assert!(healthy.errors.is_empty());
    assert_eq!(healthy.profile,partial.profile);
    assert!(watch.tick(&store,&healthy.profile)?.is_none());
    fs::write(&path,working.replace("Cycle Planner","Recovered"))?;
    assert!(watch.tick(&store,&healthy.profile)?.is_none());
    let fixed=watch.tick(&store,&healthy.profile)?.unwrap();
    assert_eq!(fixed.generation.panels["cycles"].name,"Recovered");
    assert_eq!(fixed.generation.panels["memo"].name,"My notebook");
    Ok(())
}

#[test]
fn a_different_renderer_only_uses_its_declared_fallbacks() -> Result<()> {
    let (_dir, store, root) = fixture("profile='minimal'")?;
    fs::write(root.join("plugin.toml"), r#"api=1
id="cycle-planner"
version="1.0.0"
name="Tablet planner"
renderers=["tablet"]
grants=["ui.replace","editor.read"]
fallback={ inspector="hidden", status="native" }
[entry]
ui="ui.rn"
editor="script.rn"
"#)?;
    // Neither incompatible entry can run on a desktop.
    fs::write(root.join("script.rn"), "invalid editor code")?;
    fs::write(root.join("ui.rn"), "invalid UI code")?;
    let profile = apply(&store, &store.initialize()?, Operation::Install)?;
    let generation = Generation::build(&profile)?;
    assert!(generation.components["inspector"].content.is_none());
    assert!(matches!(generation.components["status"].content, Some(Node::Widget(Widget::Native))));
    assert!(generation.editors.is_empty());
    assert_eq!(generation.components["status"].source, "cycle-planner · plugin.toml:7");
    assert!(generation.fallbacks["inspector"].contains("tablet"));
    let file = root.join("plugin.toml");
    let src = fs::read_to_string(&file)?;
    for change in [
        src.replace("tablet", "desktop"),
        src.replace("fallback={ inspector=\"hidden\", status=\"native\" }", ""),
        src.replace("inspector", "root"),
    ] {
        fs::write(&file, change)?;
        assert!(apply(&store, &profile, Operation::Update).is_err());
        assert_eq!(store.load()?, profile);
    }
    Ok(())
}

#[test]
fn unchanged_files_in_a_new_folder_do_not_inherit_pending_live_consent() -> Result<()> {
    let (dir, store, root) = fixture("profile='minimal'")?;
    let profile = store.initialize()?;
    let reviewed = change(&store, &profile, Operation::Develop)?;
    let old = dir.path().join("previous");
    fs::rename(&root, &old)?;
    fs::create_dir_all(root.join("migrations"))?;
    for name in ["ui.rn", "actions.rn", "plugin.toml", "migrations/001.sql"] {
        fs::copy(old.join(name), root.join(name))?;
    }
    let fresh = change(&store, &profile, Operation::Develop)?;
    assert_eq!(reviewed.digest, fresh.digest);
    assert_ne!(reviewed.stamp, fresh.stamp);
    assert!(store.apply(&profile, reviewed).is_err());
    assert_eq!(store.load()?, profile);
    assert!(store.apply(&profile, fresh)?.profile.packages["cycle-planner"].editable);
    Ok(())
}
