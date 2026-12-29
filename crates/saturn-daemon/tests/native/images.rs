use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

pub(super) const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn users(state: &Value) -> Vec<&Value> {
    rows(&state["items"])
        .iter()
        .filter(|v| v["kind"] == "user")
        .collect()
}

#[tokio::test]
async fn read_tools_links_and_background_wakeups_are_visible_in_chat() -> Result<()> {
    let d = Daemon::new("pictures").await?;
    let id = d.chat("picture please").await?;
    let state = d.answer(&id, "![the shot](shot.png)").await?;
    let tool = rows(&state["items"])
        .iter()
        .find(|item| item["kind"] == "tool")
        .unwrap();
    assert_eq!(tool["name"], "Read");
    assert_eq!(tool["status"], "done");
    assert_eq!(tool["output"], "");
    let image = d
        .call("images.get", json!({"id":tool["images"][0]}))
        .await?;
    assert_eq!(image["mediaType"], "image/png");
    assert_eq!(state["background"], 1);
    let status = d.call("chat.statuses", json!({})).await?;
    assert!(
        rows(&status)
            .iter()
            .any(|e| e["sessionId"] == id && e["busy"] == false && e["background"] == 1)
    );
    let path = d.home.repo.join("shot.png");
    fs::write(&path, STANDARD.decode(PNG)?)?;
    fs::write(d.home.repo.join("secret.txt"), "no")?;
    for path in [json!("shot.png"), json!(path)] {
        let data = d.call("images.file", json!({"id":id,"path":path})).await?;
        assert_eq!(data, json!({"mediaType":"image/png","data":PNG}));
    }
    for path in ["secret.txt", "gone.png"] {
        assert!(
            d.call("images.file", json!({"id":id,"path":path}))
                .await
                .is_err()
        );
    }
    let mut events = d.events("chat.status");
    d.send(&id, "wake up").await?;
    d.answer(&id, "the command ended").await?;
    let mut changes = Vec::new();
    events
        .next(|e| {
            if e["sessionId"] == id {
                let pair = (
                    e["busy"].as_bool().unwrap(),
                    e["background"].as_u64().unwrap(),
                );
                if changes.last() != Some(&pair) {
                    changes.push(pair)
                }
            }
            changes.len() >= 5
        })
        .await?;
    assert_eq!(
        changes,
        [(true, 1), (false, 1), (false, 0), (true, 0), (false, 0)]
    );
    d.stop().await
}

#[tokio::test]
async fn image_history_replays_across_claude_and_acp_and_checks_provider_capabilities() -> Result<()>
{
    let d = Daemon::new("images").await?;
    let png = json!({"mediaType":"image/png","data":PNG});
    let size = STANDARD.decode(PNG)?.len();
    let mut bad = json!({"projectId":d.project,"agent":"fake","model":"m","view":"terminal","prompt":"look","images":[png]});
    d.denied("compose.start", bad.clone(), "chat view").await?;
    bad["view"] = json!("chat");
    bad["images"] = json!([{"mediaType":"text/plain","data":"eA=="}]);
    d.denied("compose.start", bad, "PNG").await?;
    let id = d.start(json!({"prompt":"look","images":[png]})).await?;
    let chat = d
        .answer(&id, &format!("echo: look [image/png {size}b]"))
        .await?;
    let saved = &users(&chat)[0]["images"][0];
    assert_eq!(d.call("images.get", json!({"id":saved})).await?, png);
    d.denied("images.get", json!({"id":"../saturn.db"}), "gone")
        .await?;
    d.call("chat.send", json!({"id":id,"text":"","images":[png,png]}))
        .await?;
    let expected = format!("echo:  [image/png {size}b, image/png {size}b]");
    d.answer(&id, &expected).await?;
    d.denied(
        "chat.send",
        json!({"id":id,"text":"","images":[]}),
        "write a message",
    )
    .await?;
    d.terminal(&id).await?;
    let replay = d.answer(&id, &expected).await?;
    let seen = users(&replay);
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0]["text"], "look");
    assert_eq!(seen[0]["images"], json!([saved]));
    assert_eq!(seen[1]["text"], "");
    assert_eq!(seen[1]["images"], json!([saved, saved]));
    let acp = d
        .start(json!({"agent":"acpimg","model":"","prompt":"see","images":[png]}))
        .await?;
    let reply = format!("echo: see [image/png {size}b]");
    let state = d.answer(&acp, &reply).await?;
    assert_eq!(chat::texts(&state), ["see", &reply]);
    d.terminal(&acp).await?;
    let state = d.answer(&acp, &reply).await?;
    assert_eq!(users(&state)[0]["images"], json!([saved]));
    let plain = d
        .start(json!({"agent":"acpfake","model":"m1","prompt":"see","images":[png]}))
        .await?;
    let state = d
        .wait("chat.get", json!({"id":plain}), |state| {
            rows(&state["items"])
                .last()
                .is_some_and(|last| last["kind"] == "notice")
        })
        .await?;
    assert!(
        chat::texts(&state)
            .last()
            .unwrap()
            .contains("does not take images")
    );
    d.stop().await
}

#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe binaries in PATH"]
async fn video_snapshot_cleanup_only_after_successful_frame_delivery() -> Result<()> {
    let d = Daemon::new("video").await?;
    let id = d.chat("hello").await?;
    d.answer(&id, "echo: hello").await?;
    let filename = "sample.mp4";
    let clip = d.home.path().join(filename);
    let status = timeout(
        LIMIT,
        private(d.home.path(), "ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=320x240:d=4",
                "-c:v",
                "mpeg4",
                "-threads",
                "1",
            ])
            .arg(&clip)
            .status(),
    )
    .await??;
    assert!(status.success());
    for (name, data, valid) in [
        ("invalid.mp4", b"broken".to_vec(), false),
        (filename, fs::read(clip)?, true),
    ] {
        d.call(
            "snapshots.write",
            json!({"session":id,"name":name,"data":STANDARD.encode(data)}),
        )
        .await?;
        let sent = d
            .call(
                "snapshots.send",
                json!({"session":id,"name":name,"microphone":false,"cleanup":true}),
            )
            .await;
        if valid {
            assert_eq!(sent?, true);
        } else {
            assert!(sent.is_err());
        }
        let list = d.call("snapshots.list", json!({"session":id})).await?;
        assert_ne!(rows(&list).iter().any(|v| v["name"] == name), valid);
    }
    let reply = d.answer(&id, "1.00s, 3.00s").await?;
    let record = *users(&reply).last().unwrap();
    assert!(string(&record["text"]).contains("1.00s, 3.00s"));
    assert_eq!(rows(&record["images"]).len(), 2);
    d.stop().await
}
