//! A synthetic pre-migration installation. No host paths or accounts are read.
use super::chat::texts;
use super::*;
use rusqlite::{Connection, params};
use std::os::unix::fs::symlink;

const AT: &str = "2026-11-10T10:00:00.000Z";
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

struct Legacy {
    file: PathBuf,
    shop: PathBuf,
    files: PathBuf,
}

impl Legacy {
    fn new(home: &Home) -> Result<Self> {
        let root = home.path().join(".t3/userdata");
        let file = root.join("statev2.sqlite");
        let shop = home.path().join("shop");
        let files = root.join("attachments");
        fs::create_dir_all(&shop)?;
        fs::create_dir_all(&files)?;
        fs::write(files.join("pic1.png"), saturn_base::images::decode_b64(PNG))?;
        let native = json!({"type":"user","uuid":"u1","message":{"role":"user","content":"from claude's own file"}});
        fs::write(
            home.path().join("claude/projects/demo/ref-1.jsonl"),
            format!("{native}\n"),
        )?;
        let db = Connection::open(&file)?;
        db.execute_batch(
            "create table projection_projects (project_id text, title text, workspace_root text);
             create table orchestration_v2_projection_threads (thread_id text, created_at text, payload_json text);
             create table orchestration_v2_projection_provider_threads (provider_thread_id text, payload_json text);
             create table orchestration_v2_projection_messages (message_id text, thread_id text, created_at text, payload_json text);"
        )?;
        db.execute(
            "insert into projection_projects values ('p','Shop',?)",
            [shop.to_str().unwrap()],
        )?;
        let legacy = Self { file, shop, files };
        for id in ["live", "done", "lost", "other", "child"] {
            legacy.thread(&db, id, json!({}), if id == "other" {
                json!([{"type":"image","id":"pic1","name":"a.png"},{"type":"image","id":"lost1","name":"b.png"}])
            } else {json!([])})?;
        }
        Ok(legacy)
    }

    fn thread(&self, db: &Connection, id: &str, extra: Value, attachments: Value) -> Result<()> {
        let driver = if id == "other" {
            "antigravity"
        } else {
            "claudeAgent"
        };
        let settled = matches!(id, "done" | "other");
        let run = format!("run-{id}");
        let mut thread = json!({
            "id":id, "projectId":"p", "title":format!("Thread {id}"),
            "modelSelection":{"instanceId":driver, "model":"m", "options":[{"id":"effort","value":"high"}]},
            "runtimeMode":"full-access","branch":"main",
            "worktreePath":(id=="done").then(|| self.shop.join("removed")),
            "activeProviderThreadId":run, "lineage":{"relationshipToParent":(id=="child").then_some("subagent")},
            "createdAt":AT,"updatedAt":AT,"settledAt":settled.then_some(AT),
            "settledOverride":settled.then_some("settled")
        });
        thread
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        db.execute(
            "insert into orchestration_v2_projection_threads values (?,?,?)",
            params![id, AT, thread.to_string()],
        )?;
        let native = if id == "live" {
            "ref-1".to_string()
        } else {
            format!("gone-{id}")
        };
        let provider = json!({"driver":driver, "nativeThreadRef":{"nativeId":native}});
        db.execute(
            "insert into orchestration_v2_projection_provider_threads values (?,?)",
            params![run, provider.to_string()],
        )?;
        for (role, word) in [("user", "ask"), ("assistant", "papaya")] {
            let mid = format!("{id}-{role}");
            let m = json!({"id":mid,"role":role,"text":format!("{word} {id}"),"attachments":(role=="user").then_some(&attachments)});
            db.execute(
                "insert into orchestration_v2_projection_messages values (?,?,?,?)",
                params![mid, id, AT, m.to_string()],
            )?;
        }
        Ok(())
    }
}

#[tokio::test]
async fn preview_import_twice_resume_and_search_without_touching_source() -> Result<()> {
    let home = Home::new("migration").await?;
    let old = Legacy::new(&home)?;
    let before = fs::read(&old.file)?;
    let mut d = home.open().await?;
    let projects = d.call("projects.list", json!({})).await?;
    let preview = d.call("import.t3", json!({"dryRun":true})).await?;
    assert_eq!(preview["source"], json!(old.file));
    let flags: Vec<_> = rows(&preview["threads"])
        .iter()
        .map(|t| json!([t["id"], t["settled"], t["resumes"]]))
        .collect();
    assert_eq!(
        json!(flags),
        json!([
            ["t3-live", false, true],
            ["t3-done", true, false],
            ["t3-lost", false, false],
            ["t3-other", true, false]
        ])
    );
    assert_eq!(d.call("projects.list", json!({})).await?, projects);
    assert!(!d.home.path().join("data/imported").exists());
    assert!(!d.home.path().join("data/chats/t3-lost.json").exists());
    let args = json!({"path":old.file});
    let (a, b) = tokio::join!(
        d.call("import.t3", args.clone()),
        d.call("import.t3", args.clone())
    );
    let (a, b) = (a?, b?);
    let (done, repeated) = if a["existing"] == 0 { (a, b) } else { (b, a) };
    assert_eq!(done["threads"], preview["threads"]);
    assert_eq!(done["projects"][0]["name"], "Shop");
    assert_eq!(repeated["existing"], 4);
    assert_eq!(repeated["threads"], json!([]));
    assert_eq!(repeated["projects"], json!([]));

    d.restart().await?;
    let open = d.call("sessions.list", json!({})).await?;
    let mut ids = rows(&open)
        .iter()
        .map(|s| string(&s["id"]))
        .collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, ["t3-live", "t3-lost"]);
    let live = d.session(&json!("t3-live")).await?;
    for (field, expected) in json!({
        "projectId":done["projects"][0]["id"],"cwd":old.shop, "ref":"ref-1",
        "agent":"claude","driver":"claude","effort":"high","access":"full","view":"chat",
        "title":"Thread live","createdAt":chrono::DateTime::parse_from_rfc3339(AT)?.timestamp_millis()
    }).as_object().unwrap() {
        assert_eq!(&live[field],expected,"{field}");
    }
    assert_eq!(
        texts(&d.state(&json!("t3-live")).await?),
        ["from claude's own file"]
    );
    let other = json!("t3-other");
    let state = d.state(&other).await?;
    assert_eq!(
        texts(&state),
        ["ask other\n\n[attached: b.png]", "papaya other"]
    );
    let images = rows(&state["items"][0]["images"]);
    assert_eq!(images.len(), 1);
    assert_eq!(
        d.call("images.get", json!({"id":images[0]})).await?,
        json!({"mediaType":"image/png","data":PNG})
    );
    let hits = d
        .call(
            "sessions.search",
            json!({"query":"papaya","settledOnly":true}),
        )
        .await?;
    let mut settled = rows(&hits)
        .iter()
        .map(|h| &h["session"])
        .collect::<Vec<_>>();
    settled.sort_by_key(|s| string(&s["id"]));
    assert_eq!(
        settled.iter().map(|s| string(&s["id"])).collect::<Vec<_>>(),
        ["t3-done", "t3-other"]
    );
    assert_eq!(settled[0]["cwd"], json!(old.shop));
    assert!(fs::read_to_string(string(&settled[0]["summaryPath"]))?.contains("papaya done"));

    let lost = json!("t3-lost");
    d.send(&lost, "go on").await?;
    d.answer(&lost, "go on").await?;
    d.send(&lost, "and more").await?;
    let sent = texts(&d.answer(&lost, "and more").await?);
    assert_eq!(&sent[..2], ["ask lost", "papaya lost"]);
    let prompts = sent
        .iter()
        .filter(|s| s.starts_with("go on") || s.starts_with("and more"))
        .collect::<Vec<_>>();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[0].contains("read it first") && prompts[0].contains("data/imported/t3"));
    assert_eq!(prompts[1], "and more");
    let reopened = d
        .call("sessions.archive", json!({"id":other,"archived":false}))
        .await?;
    assert!(reopened["driver"].is_null());
    d.call("chat.switch", json!({"id":other,"agent":"claude"}))
        .await?;
    assert!(
        texts(&d.state(&other).await?)
            .iter()
            .any(|t| t.contains("papaya other"))
    );
    let again = d.call("import.t3", args).await?;
    assert_eq!(again["existing"], 4);
    assert_eq!(again["projects"], json!([]));
    assert_eq!(again["threads"], json!([]));
    assert_eq!(fs::read(&old.file)?, before);
    assert_eq!(
        fs::read(old.files.join("pic1.png"))?,
        saturn_base::images::decode_b64(PNG)
    );
    d.denied(
        "import.t3",
        json!({"path":d.home.path().join("absent")}),
        "cannot open",
    )
    .await?;
    d.stop().await
}

fn preserve_tree(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let path = dst.join(item.file_name());
        if item.file_type()?.is_dir() {
            preserve_tree(&item.path(), &path)?;
        } else if item.file_type()?.is_file() {
            fs::copy(item.path(), path)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn failed_sql_and_file_conflicts_do_not_publish_then_restore_a_cold_backup() -> Result<()> {
    let home = Home::new("rollback").await?;
    let old = Legacy::new(&home)?;
    let source = fs::read(&old.file)?;
    let mut d = home.open().await?;
    let original = d.chat("keep my archive").await?;
    d.answer(&original, "keep my archive").await?;
    let prior = d.call("projects.list", json!({})).await?;
    d.shutdown().await?;
    let root = d.home.path().to_path_buf();
    let db = root.join("state/saturn.db");
    let chats = root.join("data/chats");
    let backups = root.join("safety-copy");
    for folder in ["state", "data", "config", "claude"] {
        fs::create_dir_all(root.join(folder))?;
        preserve_tree(&root.join(folder), &backups.join(folder))?;
    }
    Connection::open(&db)?.execute_batch(
        "create trigger inject_failure before insert on sessions when new.id='t3-other'
         begin select raise(abort,'simulated write failure'); end;",
    )?;
    d.reopen().await?;
    let mut changed = d.events("session.changed");
    let mut projects = d.events("project.changed");
    let args = json!({"path":old.file});
    d.denied("import.t3", args.clone(), "simulated write failure")
        .await?;
    assert_eq!(d.call("projects.list", json!({})).await?, prior);
    assert_eq!(
        d.call("sessions.search", json!({"query":"papaya"})).await?,
        json!([])
    );
    let check_clean = || -> Result<()> {
        let sql = Connection::open(&db)?;
        for q in [
            "select count(*) from sessions where id like 't3-%'",
            "select count(*) from session_fts where id like 't3-%'",
            "select count(*) from kv where key like 'carry:t3-%'",
        ] {
            assert_eq!(sql.query_row(q, [], |r| r.get::<_, usize>(0))?, 0, "{q}");
        }
        assert!(!chats.join("t3-done.json").exists());
        assert!(!chats.join("t3-lost.json").exists());
        assert!(
            !fs::read_dir(root.join("data"))?
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with(".import-"))
        );
        let images = root.join("data/images");
        assert!(!images.exists() || fs::read_dir(images)?.next().is_none());
        Ok(())
    };
    check_clean()?;
    Connection::open(&db)?.execute_batch("drop trigger inject_failure")?;

    // This fails after at least one chat has been linked into its final directory.
    let docs = root.join("data/imported/t3");
    fs::create_dir_all(&docs)?;
    let existing = docs.join("thread-done-done.md");
    fs::write(&existing, "my local notes")?;
    d.denied("import.t3", args.clone(), "Will not replace")
        .await?;
    check_clean()?;
    assert_eq!(fs::read_to_string(&existing)?, "my local notes");
    assert_eq!(fs::read_dir(&docs)?.count(), 1);
    assert_eq!(d.call("projects.list", json!({})).await?, prior);
    while let Ok(event) = changed.rx.try_recv() {
        assert!(!string(&event["id"]).starts_with("t3-"));
    }
    while let Ok(event) = projects.rx.try_recv() {
        assert_ne!(event["name"], "Shop");
    }
    fs::rename(existing, root.join("renamed-notes.md"))?;
    let migrated = d.call("import.t3", args.clone()).await?;
    assert_eq!(rows(&migrated["threads"]).len(), 4);
    d.shutdown().await?;

    // Exercise operator rollback on a completely stopped installation. Keep
    // both copies, including the original upload and the migrated database.
    for folder in ["state", "data", "config", "claude"] {
        fs::rename(root.join(folder), root.join(format!("upgraded-{folder}")))?;
        preserve_tree(&backups.join(folder), &root.join(folder))?;
    }
    d.reopen().await?;
    assert_eq!(d.call("projects.list", json!({})).await?, prior);
    assert_eq!(
        d.call("sessions.search", json!({"query":"papaya"})).await?,
        json!([])
    );
    assert!(
        texts(&d.state(&original).await?)
            .iter()
            .any(|s| s.contains("keep my archive"))
    );
    check_clean()?;
    assert_eq!(fs::read(&old.file)?, source);
    assert_eq!(
        rows(
            &d.call("import.t3", json!({"path":old.file,"dryRun":true}))
                .await?["threads"]
        )
        .len(),
        4
    );
    assert!(
        root.join("upgraded-data/imported/t3/thread-done-done.md")
            .is_file()
    );
    d.stop().await
}

#[tokio::test]
async fn skip_unsafe_ids_or_external_images_and_do_not_copy_duplicate_attachments() -> Result<()> {
    let home = Home::new("boundaries").await?;
    let old = Legacy::new(&home)?;
    let outside = old.file.with_file_name("private.png");
    fs::write(&outside, b"private contents")?;
    symlink(&outside, old.files.join("shortcut.png"))?;
    {
        let db = Connection::open(&old.file)?;
        let pictures = json!([
            {"id":"../private","name":"outside.png","type":"image"},
            {"id":"shortcut","name":"link.png","type":"image"}
        ]);
        old.thread(
            &db,
            "boundary",
            json!({"settledAt":AT,"unsettledAt":AT}),
            pictures,
        )?;
        for (id, extra) in [
            ("../unsafe", json!({})),
            ("bad/path", json!({})),
            ("bad\\name", json!({})),
            ("deleted", json!({"deletedAt":AT})),
            ("orphan", json!({"projectId":"absent"})),
        ] {
            old.thread(&db, id, extra, json!([]))?;
        }
        db.execute_batch("insert into orchestration_v2_projection_threads select * from orchestration_v2_projection_threads where thread_id='boundary'; insert into orchestration_v2_projection_messages select * from orchestration_v2_projection_messages where thread_id='boundary'")?;
    }
    let before = fs::read(&old.file)?;
    let d = home.open().await?;
    let preview = d.call("import.t3", json!({"dryRun":true})).await?;
    let imported = d.call("import.t3", json!({})).await?;
    assert_eq!(preview["threads"], imported["threads"]);
    assert_eq!(preview["existing"], 1);
    assert_eq!(imported["existing"], 1);
    assert_eq!(rows(&imported["threads"]).len(), 5);
    let id = json!("t3-boundary");
    assert_eq!(d.session(&id).await?["archived"], false);
    let state = d.state(&id).await?;
    assert_eq!(
        state["items"][0]["text"],
        "ask boundary\n\n[attached: outside.png]\n\n[attached: link.png]"
    );
    assert!(state["items"][0]["images"].is_null());
    assert_eq!(rows(&state["items"]).len(), 2);
    assert_eq!(fs::read(&old.file)?, before);
    fs::write(old.files.join("pic1.png"), b"replaced after import")?;
    let again = d.call("import.t3", json!({})).await?;
    assert_eq!(again["threads"], json!([]));
    assert_eq!(fs::read_dir(d.home.path().join("data/images"))?.count(), 1);
    assert_eq!(fs::read(&outside)?, b"private contents");
    d.stop().await
}
