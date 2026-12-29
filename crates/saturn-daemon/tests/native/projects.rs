use super::*;

async fn file(path: impl AsRef<Path>, exists: bool) -> Result<()> {
    timeout(LIMIT, async {
        while path.as_ref().try_exists()? != exists {
            sleep(Duration::from_millis(32)).await
        }
        Ok(())
    })
    .await
    .with_context(|| format!("waiting for {:?}", path.as_ref()))?
}

#[tokio::test]
async fn shared_branch_runs_setup_and_reuses_checkout() -> Result<()> {
    let d = Daemon::new("worktree").await?;
    let request = json!({"projectId":d.project,"kind":"shell","branch":"feat/x"});
    let first = d.call("sessions.create", request.clone()).await?;
    assert_eq!(first["branch"], "feat/x");
    let path = Path::new(string(&first["cwd"]));
    assert!(path.starts_with(d.home.path().join("data/worktrees")));
    assert!(fs::read_to_string(path.join(".git"))?.contains("gitdir:"));
    file(path.join(".setup-ran"), true).await?;
    assert_eq!(
        d.call("sessions.create", request).await?["cwd"],
        first["cwd"]
    );
    d.stop().await
}

#[tokio::test]
async fn private_branches_preserve_dirty_checkouts_and_restore_clean_archives() -> Result<()> {
    let mut d = Daemon::new("cleanup").await?;
    let req = json!({"projectId":d.project,"agent":"echo","model":"","prompt":"Fix the login test","worktree":true});
    let a = d.call("compose.start", req.clone()).await?;
    let b = d.call("compose.start", req).await?;
    let clean = Path::new(string(&a["cwd"]));
    let dirty = Path::new(string(&b["cwd"]));
    assert_ne!(clean, dirty);
    for (tree, branch) in [
        (&a, "saturn/fix-the-login-test"),
        (&b, "saturn/fix-the-login-test-2"),
    ] {
        assert_eq!(tree["branch"], branch);
        let path = Path::new(string(&tree["cwd"]));
        assert!(path.starts_with(d.home.path().join("data/worktrees")));
        file(path.join(".setup-ran"), true).await?;
    }
    let note = dirty.join("wip.txt");
    fs::write(&note, "uncommitted")?;
    let listing = d.call("worktrees.list", json!({})).await?;
    assert_eq!(listing["cleanup"], true);
    assert_eq!(listing["idleDays"], 7);
    for (session, changed) in [(&a, false), (&b, true)] {
        let tree = rows(&listing["list"])
            .iter()
            .find(|tree| tree["path"] == session["cwd"])
            .unwrap();
        assert_eq!(tree["branch"], session["branch"]);
        assert_eq!(tree["sessions"], 1);
        assert_eq!(tree["merged"], true);
        assert_eq!(tree["dirty"], changed);
        d.call(
            "sessions.archive",
            json!({"id":session["id"],"archived":true}),
        )
        .await?;
    }
    file(clean, false).await?;
    assert_eq!(fs::read_to_string(&note)?, "uncommitted");
    d.call("sessions.restart", json!({"id":a["id"]})).await?;
    file(clean.join(".git"), true).await?;
    assert_eq!(
        d.home.git_at(clean, &["branch", "--show-current"]).await?,
        a["branch"]
    );
    let settings = json!({"cleanup":false,"idleDays":0});
    d.call("worktrees.set", settings).await?;
    d.call("sessions.archive", json!({"id":a["id"],"archived":true}))
        .await?;
    d.restart().await?;
    let listing = d.call("worktrees.list", json!({})).await?;
    assert_eq!(listing["cleanup"], false);
    assert_eq!(listing["idleDays"], 0);
    assert!(clean.is_dir() && note.is_file());
    fs::remove_file(note)?;
    let result = d.call("worktrees.clean", json!({})).await?;
    assert!(rows(&result["removed"]).contains(&b["cwd"]));
    assert!(!dirty.exists());
    d.stop().await
}

#[tokio::test]
async fn archive_and_remove_are_scoped_to_the_selected_project() -> Result<()> {
    let d = Daemon::new("projects").await?;
    let id = d.shell().await?;
    d.call("sessions.rename", json!({"id":id,"title":"mine"}))
        .await?;
    d.call("sessions.archive", json!({"id":id,"archived":true}))
        .await?;
    assert!(d.session(&id).await.is_err());
    let archive = d.call("sessions.list", json!({"archived":true})).await?;
    assert!(
        rows(&archive)
            .iter()
            .any(|s| s["id"] == id && s["title"] == "mine")
    );
    let dup = d
        .call(
            "projects.add",
            json!({"paths":[d.home.repo],"name":"demo again"}),
        )
        .await?;
    let session = d
        .call(
            "sessions.create",
            json!({"projectId":dup["id"],"kind":"shell"}),
        )
        .await?;
    let mut events = d.events("session.changed");
    assert!(
        d.call("projects.remove", json!({"id":dup["id"]}))
            .await?
            .is_null()
    );
    events
        .next(|e| e["id"] == session["id"] && e["archived"] == true)
        .await?;
    let live = d.call("projects.list", json!({})).await?;
    assert!(rows(&live).iter().any(|p| p["id"] == d.project));
    assert!(!rows(&live).iter().any(|p| p["id"] == dup["id"]));
    assert!(d.home.repo.join("src/a.js").is_file());
    d.stop().await
}

#[tokio::test]
async fn named_projects_have_private_boards_and_link_existing_workspaces() -> Result<()> {
    let d = Daemon::new("folders").await?;
    d.denied("projects.create", json!({"name":"  "}), "project name")
        .await?;
    let p = d
        .call("projects.create", json!({"name":"  Release notes  "}))
        .await?;
    assert_eq!(p["name"], "Release notes");
    let folder = d.home.path().join("data/workspaces/release-notes");
    assert_eq!(p["repos"][0]["path"], json!(folder));
    assert!(folder.is_dir());
    d.denied(
        "projects.create",
        json!({"name":"Release-Notes"}),
        "already used",
    )
    .await?;
    let task = d
        .call(
            "board.create",
            json!({"project":p["id"],"title":"First draft"}),
        )
        .await?;
    assert_eq!(task["ref"], "release-notes/first-draft");
    assert!(
        !rows(&d.call("board.list", json!({"project":d.project})).await?)
            .iter()
            .any(|v| v["ref"] == task["ref"])
    );
    d.call("board.remove", json!({"ref":task["ref"]})).await?;
    d.call("projects.remove", json!({"id":p["id"]})).await?;
    let linked = d
        .call(
            "projects.create",
            json!({"name":"Linked folder","paths":[d.home.repo]}),
        )
        .await?;
    assert_eq!(linked["repos"][0]["path"], json!(d.home.repo));
    d.stop().await
}

#[tokio::test]
async fn git_origin_and_repeat_clone_are_preserved_without_overwriting_other_repos() -> Result<()> {
    let d = Daemon::new("clones").await?;
    let root = d.home.path();
    let bare = root.join("shared.git");
    d.home
        .git(&["clone", "-q", "--bare", ".", bare.to_str().unwrap()])
        .await?;
    let url = url::Url::from_file_path(&bare).unwrap().to_string();
    let dir = root.join("clones/shared");
    let p = d
        .call("projects.clone", json!({"url":url,"dir":dir}))
        .await?;
    assert_eq!(p["name"], "shared");
    assert_eq!(p["repos"][0]["name"], "shared");
    assert_eq!(p["repos"][0]["path"], json!(dir));
    assert_eq!(p["repos"][0]["remote"], url);
    assert!(dir.join("src/a.js").is_file());
    let again = d
        .call("projects.clone", json!({"url":format!("{url}/"),"dir":dir}))
        .await?;
    assert_eq!(p["id"], again["id"]);
    let different = url::Url::from_file_path(root.join("gone.git"))
        .unwrap()
        .to_string();
    d.denied(
        "projects.clone",
        json!({"url":different,"dir":dir}),
        "is not a clone of",
    )
    .await?;
    d.denied(
        "projects.clone",
        json!({"url":"not a url"}),
        "is not a git URL",
    )
    .await?;
    let gone = root.join("clones/gone");
    d.denied(
        "projects.clone",
        json!({"url":different,"dir":gone}),
        "fatal",
    )
    .await?;
    assert!(!gone.exists());
    assert!(dir.join("src/a.js").is_file());
    d.stop().await
}

#[tokio::test]
#[ignore = "requires local Docker Compose, queries missing services without pulling or starting them"]
async fn compose_project_names_and_ports_are_scoped_per_checkout() -> Result<()> {
    let d = Daemon::new("compose").await?;
    let main = d.shell().await?;
    let wt = d
        .call(
            "sessions.create",
            json!({"projectId":d.project,"kind":"shell","branch":"svc-branch"}),
        )
        .await?;
    for dir in [d.home.repo.as_path(), Path::new(string(&wt["cwd"]))] {
        fs::write(
            dir.join("compose.yaml"),
            "services:\n  web:\n    image: saturn-it-never-pulled\n    ports:\n      - \"${WEB_PORT:-8080}:80\"\n",
        )?;
        fs::write(
            dir.join("saturn.local.toml"),
            "[services]\nports = { WEB_PORT = 18080 }\n",
        )?;
    }
    let a = d.call("services.get", json!({"sessionId":main})).await?;
    let b = d
        .call("services.get", json!({"sessionId":wt["id"]}))
        .await?;
    assert_eq!(a["compose"], json!(d.home.repo.join("compose.yaml")));
    assert_eq!(a["project"], "saturn-demo-main");
    assert_eq!(a["slot"], 0);
    assert_eq!(a["env"]["WEB_PORT"], "18080");
    assert_eq!(a["error"], Value::Null);
    assert_eq!(
        a["services"],
        json!([{"name":"web","state":"missing","status":"not created","health":null,"image":null,"ports":[],"cpu":null,"mem":null,"errors":0}])
    );
    assert_eq!(b["project"], "saturn-demo-svc-branch");
    assert_eq!(b["slot"], 1);
    assert_eq!(b["env"]["SATURN_SLOT"], "1");
    assert_eq!(b["env"]["WEB_PORT"], "18180");
    let echo=d.call("sessions.create",json!({"projectId":d.project,"branch":"svc-branch","kind":"command","command":"echo port=$WEB_PORT"})).await?;
    d.scroll(&echo["id"], "port=18180").await?;
    d.stop().await
}
