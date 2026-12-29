use anyhow::Result;
use saturn_base::paths::{Paths, ensure_dirs};
use saturn_daemon::{core::Core, server::start_daemon};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

struct Fixture {
    _dir: tempfile::TempDir,
    paths: Paths,
    plugin: PathBuf,
    project: PathBuf,
}

fn fixture() -> Result<Fixture> {
    let dir = tempfile::tempdir()?;
    let paths = Paths {
        config: dir.path().join("config"),
        state: dir.path().join("state"),
        data: dir.path().join("data"),
    };
    ensure_dirs(&paths)?;
    let plugin = paths.config.join("extensions/cycle-planner");
    let project = dir.path().join("demo");
    fs::create_dir(&project)?;
    fs::create_dir_all(plugin.join("migrations"))?;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/rune/extensions/cycle-planner");
    for file in ["plugin.toml", "actions.rn", "ui.rn", "migrations/001.sql"] {
        fs::copy(source.join(file), plugin.join(file))?;
    }
    Ok(Fixture {
        _dir: dir,
        paths,
        plugin,
        project,
    })
}

async fn change(c: &Arc<Core>, mut v: Value) -> Result<Value> {
    let p = c.clone().handle("packages.preview", v.clone()).await?;
    assert!(p["approval"].is_string());
    v["approval"] = p["approval"].clone();
    c.clone().handle("packages.apply", v).await
}

async fn invoke(c: &Arc<Core>, id: &str, project: &str, cmd: &str, args: Value) -> Result<Value> {
    c.clone()
        .handle(
            "packages.run",
            json!({"id":id,"workspace":project,"command":cmd,"args":args}),
        )
        .await
}

async fn list(c: &Arc<Core>) -> Result<Value> {
    c.clone().handle("packages.list", json!({})).await
}

async fn wait_for(c: &Arc<Core>, test: impl Fn(&Value) -> bool) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let state = list(c).await?;
            if test(&state) {
                return Ok(state);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?
}

const PLANNER: &str = "cycle-planner";
#[tokio::test]
async fn cycle_planner_install_edit_upgrade_restore_and_cleanup() -> Result<()> {
    let f = fixture()?;
    fs::create_dir_all(f.paths.config.join("profiles"))?;
    fs::write(
        f.paths.config.join("profiles/daemon.toml"),
        "profile='minimal'",
    )?;
    let daemon = start_daemon(f.paths.clone(), "127.0.0.1", 0).await?;
    let c = &daemon.core;
    let project = c
        .clone()
        .handle("projects.add", json!({"paths":[f.project],"name":"demo"}))
        .await?;
    let project = project["id"].as_str().unwrap();
    let other = f.project.join("other");
    fs::create_dir_all(&other)?;
    let second = c
        .clone()
        .handle("projects.add", json!({"paths":[other],"name":"other"}))
        .await?;
    let second = second["id"].as_str().unwrap();
    assert_eq!(list(c).await?["profile"], "minimal");
    assert!(!f.paths.data.join("rune-stores").exists());
    let install = json!({"op":"install","id":PLANNER,"workspace":project,"editable":true});
    assert!(
        c.clone()
            .handle("packages.apply", install.clone())
            .await
            .is_err()
    );
    let preview = c
        .clone()
        .handle("packages.preview", install.clone())
        .await?;
    assert_eq!(
        preview["manifest"]["grants"],
        json!(["commands.publish", "storage.sqlite","ui.views"])
    );
    let entry = f.plugin.join("actions.rn");
    let code = fs::read_to_string(&entry)?;
    fs::write(&entry, format!("{code}\n// local edit\n"))?;
    let mut stale = install.clone();
    stale["approval"] = preview["approval"].clone();
    assert!(c.clone().handle("packages.apply", stale).await.is_err());
    assert!(!f.paths.data.join("rune-stores").exists());
    change(c, install).await?;
    assert!(
        invoke(c, PLANNER, second, "cycles", json!({}))
            .await
            .is_err()
    );
    let read = |command:&str|c.clone().handle("packages.read",json!({"id":PLANNER,"workspace":project,"command":command,"args":{"name":"forbidden"}}));
    assert!(read("create").await.is_err());
    assert_eq!(read("cycles").await?,json!([]));
    for name in ["Basis", "Frigivelse"] {
        invoke(c, PLANNER, project, "create", json!({"name":name})).await?;
    }
    let title = "O'Reilly · 🚲 / DROP TABLE cards";
    let card = invoke(c, PLANNER, project, "add", json!({"cycle":1,"title":title})).await?;
    assert!(
        invoke(
            c,
            PLANNER,
            project,
            "move",
            json!({"id":card,"cycle":44,"position":1})
        )
        .await
        .is_err()
    );
    assert_eq!(
        invoke(
            c,
            PLANNER,
            project,
            "move",
            json!({"id":card,"cycle":2,"position":1})
        )
        .await?,
        1
    );
    let records = invoke(c, PLANNER, project, "cycles", json!({})).await?;
    assert_eq!(
        records,
        json!([
            [1, "Basis", null, null, null],
            [2, "Frigivelse", card, title, 1]
        ])
    );
    let old = list(c).await?["revision"].as_u64().unwrap();
    fs::write(&entry, code.replace("Show cycles", "View cycles"))?;
    wait_for(c, |s| s["revision"].as_u64().unwrap() > old).await?;
    fs::write(&entry, "pub fn setup( {")?;
    wait_for(c, |s| s["error"].is_string()).await?;
    assert_eq!(
        invoke(c, PLANNER, project, "cycles", json!({})).await?,
        records
    );
    fs::write(&entry, &code)?;
    wait_for(c, |s| s["error"].is_null()).await?;
    daemon.close().await;

    let daemon = start_daemon(f.paths.clone(), "127.0.0.1", 0).await?;
    let c = &daemon.core;
    assert_eq!(
        invoke(c, PLANNER, project, "cycles", json!({})).await?,
        records
    );
    let config = f.plugin.join("plugin.toml");
    let original = fs::read_to_string(&config)?;
    let next = original
        .replace("1.0.0", "1.1.0")
        .replace("001.sql\"", "001.sql\", \"migrations/002.sql\"");
    fs::write(&config, &next)?;
    fs::write(
        f.plugin.join("migrations/002.sql"),
        include_str!("../../../examples/rune/upgrades/cycle-planner/002.sql"),
    )?;
    change(c, json!({"op":"upgrade","id":PLANNER})).await?;
    let stores = c.clone().handle("storage.list", json!({})).await?;
    assert_eq!(stores[0]["version"], 2);
    assert!(!stores[0]["backups"].as_array().unwrap().is_empty());
    let store = stores[0]["id"].clone();
    fs::write(
        &config,
        next.replace("1.1.0", "2.0.0")
            .replace("002.sql\"", "002.sql\", \"migrations/003.sql\""),
    )?;
    fs::write(
        f.plugin.join("migrations/003.sql"),
        "DROP TABLE cards; THIS IS INVALID;",
    )?;
    assert!(
        change(c, json!({"op":"upgrade","id":PLANNER}))
            .await
            .is_err()
    );
    assert_eq!(
        invoke(c, PLANNER, project, "cycles", json!({})).await?,
        records
    );
    fs::write(&config, &next)?;
    change(c, json!({"op":"enable","id":PLANNER,"workspace":second})).await?;
    assert_eq!(
        invoke(c, PLANNER, second, "cycles", json!({})).await?,
        json!([])
    );
    let twin = f.plugin.with_file_name("other-planner");
    fs::create_dir_all(twin.join("migrations"))?;
    fs::write(
        twin.join("plugin.toml"),
        original.replace(PLANNER, "other-planner"),
    )?;
    fs::copy(&entry, twin.join("actions.rn"))?;
    fs::copy(f.plugin.join("ui.rn"), twin.join("ui.rn"))?;
    fs::copy(
        f.plugin.join("migrations/001.sql"),
        twin.join("migrations/001.sql"),
    )?;
    change(
        c,
        json!({"op":"install","id":"other-planner","workspace":project}),
    )
    .await?;
    assert_eq!(
        invoke(c, "other-planner", project, "cycles", json!({})).await?,
        json!([])
    );
    change(c, json!({"op":"disable","id":PLANNER})).await?;
    assert!(
        invoke(c, PLANNER, project, "cycles", json!({}))
            .await
            .is_err()
    );
    change(c, json!({"op":"enable","id":PLANNER})).await?;
    assert_eq!(
        invoke(c, PLANNER, project, "cycles", json!({})).await?,
        records
    );
    change(c, json!({"op":"uninstall","id":PLANNER})).await?;
    let identity = list(c).await?["retained"][0]["identity"].clone();
    change(
        c,
        json!({"op":"install","id":PLANNER,"workspace":project,"reconnect":identity}),
    )
    .await?;
    assert_eq!(
        invoke(c, PLANNER, project, "cycles", json!({})).await?,
        records
    );
    change(c, json!({"op":"uninstall","id":PLANNER})).await?;
    fs::remove_dir_all(&f.plugin)?;
    let data = f.project.join("My Notes.md");
    fs::write(&data, "keep me")?;
    let preview = c
        .clone()
        .handle("storage.previewDelete", json!({"id":store}))
        .await?;
    assert_eq!(preview["store"]["workspace"], project);
    c.clone()
        .handle("storage.delete", json!({"confirmation":preview}))
        .await?;
    assert_eq!(
        c.clone()
            .handle("storage.list", json!({}))
            .await?
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(fs::read_to_string(data)?, "keep me");
    assert_eq!(
        invoke(c, "other-planner", project, "cycles", json!({})).await?,
        json!([])
    );
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn default_and_external_planners_use_the_same_actions_and_permissions() -> Result<()> {
    let f = fixture()?;
    let daemon = start_daemon(f.paths.clone(), "127.0.0.1", 0).await?;
    let c = &daemon.core;
    let project = c
        .clone()
        .handle("projects.add", json!({"paths":[f.project],"name":"demo"}))
        .await?;
    let project = &project["id"];
    let draft = json!({"project":project,"title":"Read the wiki","subtasks":["Notes","Review"]});
    let original = c.clone().handle("board.create", draft.clone()).await?;
    assert_eq!(original["status"], "backlog");
    let task = &original["ref"];
    c.clone()
        .handle("board.update", json!({"ref":task,"status":"ready"}))
        .await?;
    let page=c.clone().handle("board.docs",json!({"project":project,"request":{"action":"save","page":{
        "id":0,"version":0,"parent":null,"task":task,"title":"Shared design","body":"## First revision"
    }}})).await?;
    let local = page["page"]["id"].clone();
    assert!(local.is_number());
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/rune/tasks");
    let target = f.paths.config.join("extensions/my-planner");
    fs::create_dir_all(&target)?;
    for item in fs::read_dir(&source)? {
        let item=item?;
        if item.file_type()?.is_file(){fs::copy(item.path(),target.join(item.file_name()))?;}
    }
    let config = fs::read_to_string(source.join("plugin.toml"))?
        .replace("id = \"tasks\"", "id = \"my-planner\"");
    fs::write(target.join("plugin.toml"), &config)?;
    let code = fs::read_to_string(source.join("actions.rn"))?.replace("\"backlog\"", "\"ready\"");
    fs::write(target.join("actions.rn"), code)?;
    let add = json!({"op":"install","id":"my-planner"});
    let conflict=change(c,add.clone()).await.unwrap_err();
    assert!(conflict.to_string().contains("Conflicting providers") || conflict.to_string().contains("Duplicate or invalid MCP tool tasks_list"),"{conflict:#}");
    change(c, json!({"op":"disable","id":"tasks"})).await?;
    assert!(c.clone().handle("board.list", json!({})).await.is_err());
    assert!(
        c.clone()
            .handle(
                "board.docs",
                json!({"project":project,"request":{"action":"list"}})
            )
            .await
            .is_err()
    );
    assert!(c.clone().handle("sessions.list", json!({})).await.is_ok());
    fs::write(
        target.join("plugin.toml"),
        config.replace("\"documents.write\", ", ""),
    )?;
    assert!(
        change(c, add.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("documents.write")
    );
    fs::write(target.join("plugin.toml"), &config)?;
    change(c, add).await?;
    let updated = c
        .clone()
        .handle(
            "board.create",
            json!({"project":project,"title":"Different rules"}),
        )
        .await?;
    assert_eq!(updated["status"], "ready");
    assert_eq!(
        c.clone().handle("board.get", json!({"ref":task})).await?["status"],
        "ready"
    );
    let get_page = json!({"project":project,"request":{"action":"read","id":local}});
    assert_eq!(
        c.clone().handle("board.docs", get_page.clone()).await?["page"]["task"],
        *task
    );
    change(c, json!({"op":"uninstall","id":"my-planner"})).await?;
    change(c, json!({"op":"enable","id":"tasks"})).await?;
    assert_eq!(
        c.clone().handle("board.docs", get_page).await?["page"]["body"],
        "## First revision"
    );
    let later = c
        .clone()
        .handle(
            "board.create",
            json!({"title":"After restoring the default","project":project}),
        )
        .await?;
    assert_eq!(later["status"], "backlog");
    assert!(Path::new(original["path"].as_str().unwrap()).is_file());
    assert!(!f.paths.data.join("rune-stores").exists());
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn config_and_remote_connections_cannot_auto_approve_an_install() -> Result<()> {
    let f = fixture()?;
    let daemon = start_daemon(f.paths.clone(), "127.0.0.1", 0).await?;
    let c = &daemon.core;
    assert!(
        list(c).await?["packages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == PLANNER && p["installed"] == false)
    );
    for method in [
        "packages.list",
        "packages.preview",
        "packages.apply",
        "packages.run",
        "packages.read",
        "storage.list",
        "storage.delete",
    ] {
        let reply = c
            .clone()
            .handle(
                "hub.call",
                json!({"method":method,"name":"machine","params":{}}),
            )
            .await
            .unwrap_err();
        assert!(
            reply
                .to_string()
                .contains("unavailable through the mobile Hub")
        );
    }
    for invalid in [
        json!({"id":"../private","op":"install"}),
        json!({"id":PLANNER,"op":"install","code":"pub fn setup(){}"}),
        json!({"op":"install","id":PLANNER,"grants":["tests.run"]}),
    ] {
        assert!(c.clone().handle("packages.preview", invalid).await.is_err());
    }
    change(c, json!({"op":"disable","id":"tasks"})).await?;
    daemon.close().await;
    let daemon = start_daemon(f.paths.clone(), "127.0.0.1", 0).await?;
    assert!(
        daemon
            .core
            .clone()
            .handle("board.list", json!({}))
            .await
            .is_err()
    );
    assert!(
        daemon
            .core
            .clone()
            .handle("projects.list", json!({}))
            .await
            .is_ok()
    );
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn portable_records_require_a_compatible_and_current_preview() -> Result<()> {
    let f = fixture()?;
    let daemon = start_daemon(f.paths.clone(), "127.0.0.1", 0).await?;
    let c = &daemon.core;
    let project = c
        .clone()
        .handle("projects.add", json!({"paths":[f.project],"name":"demo"}))
        .await?;
    let project = project["id"].as_str().unwrap();
    let twin = f.plugin.with_file_name("new-planner");
    fs::create_dir_all(twin.join("migrations"))?;
    let original = fs::read_to_string(f.plugin.join("plugin.toml"))?;
    fs::write(
        twin.join("plugin.toml"),
        original.replace(PLANNER, "new-planner"),
    )?;
    for file in ["actions.rn", "ui.rn", "migrations/001.sql"] {
        fs::copy(f.plugin.join(file), twin.join(file))?;
    }
    for id in [PLANNER, "new-planner"] {
        change(c, json!({"op":"install","id":id,"workspace":project})).await?;
    }
    invoke(c, PLANNER, project, "create", json!({"name":"One"})).await?;
    let stores = c.clone().handle("storage.list", json!({})).await?;
    let lookup = |id: &str| {
        stores
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["plugin"] == id)
            .unwrap()["id"]
            .clone()
    };
    let source = lookup(PLANNER);
    let destination = lookup("new-planner");
    let mut params =
        json!({"id":destination,"sourceId":source,"format":"plans.cycles","version":1});
    let preview = c
        .clone()
        .handle("storage.previewImport", params.clone())
        .await?;
    assert_eq!(preview["records"], 1);
    assert_eq!(
        invoke(c, "new-planner", project, "cycles", json!({})).await?,
        json!([])
    );
    invoke(c, PLANNER, project, "create", json!({"name":"Two"})).await?;
    params["confirmation"] = preview;
    assert!(
        c.clone()
            .handle("storage.import", params.clone())
            .await
            .is_err()
    );
    change(c, json!({"op":"uninstall","id":PLANNER})).await?;
    let export = c
        .clone()
        .handle(
            "storage.export",
            json!({"id":source,"format":"plans.cycles","version":1}),
        )
        .await?;
    assert_eq!(export["rows"], json!([[1, "One"], [2, "Two"]]));
    params["confirmation"] = c
        .clone()
        .handle("storage.previewImport", params.clone())
        .await?;
    let result = c.clone().handle("storage.import", params.clone()).await?;
    assert_eq!(result["imported"], 2);
    let conflict = c
        .clone()
        .handle("storage.previewImport", params.clone())
        .await?;
    assert_eq!(conflict["conflicts"].as_array().unwrap().len(), 2);
    params["confirmation"] = conflict;
    assert!(
        c.clone()
            .handle("storage.import", params.clone())
            .await
            .is_err()
    );
    params["version"] = json!(2);
    assert!(
        c.clone()
            .handle("storage.previewImport", params)
            .await
            .is_err()
    );
    assert_eq!(
        c.clone()
            .handle(
                "storage.export",
                json!({"id":source,"format":"plans.cycles","version":1})
            )
            .await?,
        export
    );
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn independent_edits_preserve_live_selectors_and_each_providers_last_diagnostic()->Result<()>{
    let f=fixture()?;
    let daemon=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&daemon.core;
    let project=c.clone().handle("projects.add",json!({"paths":[f.project],"name":"demo"})).await?;
    let workspace=&project["id"];
    let extension=f.paths.config.join("extensions");
    let mut scripts=vec![];
    for id in ["first","second"]{
        let package=extension.join(id);
        fs::create_dir(&package)?;
        fs::write(package.join("plugin.toml"),format!("api=1\nid='{id}'\nname='{id}'\nversion='1.0.0'\ngrants=['commands.publish']\n[entry]\nactions='actions.rn'"))?;
        let path=package.join("actions.rn");
        fs::write(&path,r#"pub fn setup(){saturn::command("hello","Hello",hello);} pub fn hello(ctx){42}"#)?;
        change(c,json!({"op":"install","id":id,"editable":true})).await?;
        scripts.push(path);
    }
    change(c,json!({"op":"install","id":PLANNER,"workspace":workspace,"editable":true})).await?;
    let original=list(c).await?;
    let invalid="pub fn setup(){missing(";
    let initial=fs::read_to_string(&scripts[0])?;
    for path in &scripts{fs::write(path,invalid)?;}
    let ui=f.plugin.join("ui.rn");
    fs::write(&ui,fs::read_to_string(&ui)?.replace("Cycle Planner","Iterative planning"))?;
    let bad=wait_for(c,|v| v["error"].as_str().is_some_and(|e|e.contains("first:")&&e.contains("second:"))).await?;
    assert_eq!(bad["revision"],original["revision"]);
    assert_eq!(bad["packages"].as_array().unwrap().iter().filter(|v|v["error"].is_string()).count(),2);
    let read=json!({"id":PLANNER,"workspace":workspace,"command":"cycles","revision":bad["revision"],"args":{}});
    assert_eq!(c.clone().handle("packages.read",read).await?,json!([]));
    fs::write(&scripts[1],initial.replace("42","43"))?;
    let recovered=wait_for(c,|v|v["revision"]!=original["revision"]).await?;
    let detail=recovered["error"].as_str().unwrap();
    assert!(detail.contains("first:")&&!detail.contains("second:"));
    for (id,number) in [("first",42),("second",43)]{
        assert_eq!(invoke(c,id,workspace.as_str().unwrap(),"hello",json!({})).await?,json!(number));
    }
    fs::write(&scripts[0],initial)?;
    let clear=wait_for(c,|v|v["error"].is_null()).await?;
    assert_eq!(clear["revision"],recovered["revision"]);
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn offline_starters_are_inert_until_review_and_use_the_public_compilers()->Result<()>{
    use saturn_rune::package::Directory;
    let f=fixture()?;
    let root=f.paths.config.join("extensions");
    for (n,(kind,_)) in saturn_tools::starter::KINDS.iter().enumerate(){
        saturn_tools::starter::create(&f.paths.config,&format!("mine.{n}"),kind)?;
    }
    let daemon=start_daemon(f.paths.clone(),"127.0.0.1",0).await?;
    let c=&daemon.core;
    let project=c.clone().handle("projects.add",json!({"paths":[f.project],"name":"My project"})).await?;
    let initial=list(c).await?;
    assert!(!initial["packages"].as_array().unwrap().iter().any(|entry|entry["enabled"]==true && entry["id"].as_str().is_some_and(|id|id.starts_with("mine."))));
    for (n,(kind,_)) in saturn_tools::starter::KINDS.iter().enumerate(){
        let id=format!("mine.{n}");
        let directory=Directory::open(&root,&id)?;
        let release=directory.snapshot()?.release()?;
        if release.manifest.entry.ui.is_some(){
            saturn_rune::ui::compile_package(&release)?;
        }
        if release.manifest.entry.daemon(){
            change(c,json!({"op":"install","id":id,"workspace":project["id"]})).await?;
        }
        if *kind=="panel"{
            let stamp=directory.stamp()?;
            let source=release.file("ui.rn")?.replace("My workspace","Planning");
            assert!(directory.save_entry(&stamp,&release,"plugin.toml","bad").is_err());
            assert!(directory.save_entry("other",&release,"ui.rn","bad").is_err());
            let next=directory.save_entry(&stamp,&release,"ui.rn",&source)?;
            saturn_rune::ui::compile_package(&next)?;
            assert!(directory.save_entry(&stamp,&release,"ui.rn","stale").is_err());
            assert_eq!(directory.snapshot()?.release()?.file("ui.rn")?,source);
        }
    }
    daemon.close().await;
    Ok(())
}
