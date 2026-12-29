use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

const MIB: usize = 1024 * 1024;

impl Daemon {
    async fn upload(&self, name: &str, data: &[u8]) -> Result<Value> {
        let upload = self
            .call(
                "upload.begin",
                json!({"files":[{"name":name,"size":data.len()}]}),
            )
            .await?;
        for (index, chunk) in data.chunks(2 * MIB).enumerate() {
            self.call("upload.chunk",json!({"upload":upload,"index":0,"offset":index*2*MIB,"data":STANDARD.encode(chunk)})).await?;
        }
        Ok(upload)
    }
}

#[tokio::test]
async fn chunked_and_inline_attachments_are_complete_size_limited_and_scoped() -> Result<()> {
    let d = Daemon::new("upload").await?;
    let data = vec![53_u8; 17 * MIB + 19];
    let name = "recording.mp4";
    let mut request = json!({"projectId":d.project,"agent":"echo","model":"","prompt":""});
    request["upload"] = d
        .call(
            "upload.begin",
            json!({"files":[{"name":name,"size":data.len()}]}),
        )
        .await?;
    d.denied("compose.start", request.clone(), "incomplete")
        .await?;
    request["upload"] = d.upload(name, &data).await?;
    let mut inline = json!({"projectId":d.project,"agent":"echo","model":"","prompt":"","files":[{"name":"notes.txt","data":STANDARD.encode("hello file")}]});
    for (params, filename, expected) in [
        (request, name, data.as_slice()),
        (inline.clone(), "notes.txt", b"hello file".as_slice()),
    ] {
        let session = d.call("compose.start", params).await?;
        assert_eq!(session["title"], filename);
        let id = &session["id"];
        let output = d.scroll(id, "- file: ").await?;
        let path = output
            .split_once("- file: ")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap();
        assert!(path.ends_with(&format!("tmp/{}/files/{filename}", string(id))));
        assert!(fs::read(path)? == expected);
        d.call("sessions.kill", json!({"id":id})).await?;
    }
    inline["files"][0]["data"] = json!(STANDARD.encode(vec![0; 10 * MIB + 1]));
    d.denied("compose.start", inline, "limit is 10 MB").await?;
    d.stop().await
}

#[tokio::test]
async fn readonly_chat_accepts_chunked_file_and_clears_quota_notice() -> Result<()> {
    let d = Daemon::new("readonly").await?;
    let id = d
        .start(json!({"prompt":"hello","access":"readonly"}))
        .await?;
    d.answer(&id, "echo: hello").await?;
    assert_eq!(d.session(&id).await?["access"], "readonly");
    assert_eq!(
        d.call("chat.resume", json!({"id":id})).await?,
        json!({"mode":"off","retryAt":null})
    );
    d.call("chat.resume", json!({"id":id,"mode":"night"}))
        .await?;
    assert_eq!(
        d.call("chat.resume", json!({"id":id})).await?["mode"],
        "night"
    );
    d.call("chat.resume", json!({"id":id,"mode":"off"})).await?;
    d.send(&id, "simulate quota").await?;
    d.wait("chat.limited", json!({}), |list| rows(list).contains(&id))
        .await?;
    let reset = d.call("chat.resume", json!({"id":id})).await?["retryAt"]
        .as_i64()
        .unwrap();
    assert!(reset > chrono::Utc::now().timestamp_millis());
    let data = vec![65; 17 * MIB + 5];
    let upload = d.upload("notes.zip", &data).await?;
    d.call("chat.send", json!({"id":id,"text":"","upload":upload}))
        .await?;
    let reply = d.answer(&id, "Attached file: ").await?;
    let text = chat::texts(&reply).pop().unwrap();
    let path = text.rsplit_once("Attached file: ").unwrap().1;
    assert!(path.contains(&format!("/{}/files/", string(&id))) && path.ends_with("notes.zip"));
    assert!(fs::read(path)? == data);
    assert!(!rows(&d.call("chat.limited", json!({})).await?).contains(&id));
    d.stop().await
}

#[tokio::test]
async fn quota_scheduler_retries_overnight_and_consumes_one_shot_policy_once() -> Result<()> {
    let d = Daemon::new("quota").await?;
    let night = d.chat("overnight").await?;
    let once = d.chat("one retry").await?;
    for (id, mode) in [(&night, "night"), (&once, "once")] {
        d.answer(id, "echo: ").await?;
        d.call("chat.resume", json!({"id":id,"mode":mode})).await?;
        limit(&d, id).await?;
    }
    for id in [&night, &once] {
        // The real daemon scheduler ticks every 30s. Do not fast-forward or
        // replace it, only the expired deadline in the private SQLite file.
        resumed(&d, id, 1).await?;
    }
    assert_eq!(
        d.call("chat.resume", json!({"id":once})).await?["mode"],
        "off"
    );
    limit(&d, &night).await?;
    resumed(&d, &night, 2).await?;
    assert_eq!(
        d.call("chat.resume", json!({"id":night})).await?["mode"],
        "night"
    );
    d.stop().await
}

async fn limit(d: &Daemon, id: &Value) -> Result<()> {
    d.send(id, "simulate quota").await?;
    d.wait("chat.limited", json!({}), |list| rows(list).contains(id))
        .await?;
    let db = rusqlite::Connection::open_with_flags(
        d.home.path().join("state/saturn.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    let changed = db.execute(
        "UPDATE kv SET value=json_set(value,'$.reset',0) WHERE key=?",
        [format!("limited:{}", string(id))],
    )?;
    assert_eq!(changed, 1);
    Ok(())
}

async fn resumed(d: &Daemon, id: &Value, times: usize) -> Result<()> {
    const MESSAGE: &str = "Continue the interrupted task";
    timeout(Duration::from_secs(50), async {
        loop {
            let state = d.state(id).await?;
            let items = rows(&state["items"]);
            if state["ready"] == true
                && state["busy"] == false
                && items.last().is_some_and(|last| {
                    last["kind"] == "assistant" && string(&last["text"]).contains(MESSAGE)
                })
            {
                assert_eq!(
                    items
                        .iter()
                        .filter(|item| item["kind"] == "user"
                            && string(&item["text"]).starts_with(MESSAGE))
                        .count(),
                    times
                );
                return Ok(());
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .context("the daemon scheduler missed its 30 second retry interval")?
}
