use std::collections::HashMap;
use std::fs;

use saturn_base::images::{ImageStore, decode_b64};
use saturn_base::protocol::{Access, ChatItem};
use saturn_chat::claude::ClaudeReader;
use saturn_chat::codex::{codex_history, codex_item};
use saturn_chat::detect::{
    Proc, access_of, claude_session_of, codex_rollout, codex_thread_of, descendants, parse_stat,
};
use saturn_chat::log::{ItemBuffer, Items};
use serde_json::json;

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn proc(pid: i32, ppid: i32, comm: &str, ticks: u64) -> Proc {
    Proc {
        pid,
        ppid,
        comm: comm.into(),
        ticks,
    }
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn parses_proc_stat_lines_whose_name_has_spaces_and_parentheses() {
    let line = "42 (we (ird) name) S 7 42 42 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 98765 1000 10";
    assert_eq!(
        parse_stat(42, line),
        Some(proc(42, 7, "we (ird) name", 98765))
    );
}

#[test]
fn reads_the_access_level_from_an_agents_flags() {
    assert_eq!(
        access_of(&args(&["claude", "--permission-mode", "auto"])),
        Access::Auto
    );
    assert_eq!(
        access_of(&args(&["claude", "--permission-mode=bypassPermissions"])),
        Access::Full
    );
    assert_eq!(
        access_of(&args(&["codex", "--approve-for-me"])),
        Access::Auto
    );
    assert_eq!(access_of(&args(&["codex", "--yolo"])), Access::Full);
    assert_eq!(
        access_of(&args(&["claude", "--permission-mode", "acceptEdits"])),
        Access::Ask
    );
}

#[test]
fn walks_a_process_tree_newest_first() {
    let all: HashMap<i32, Proc> = [
        proc(1, 0, "init", 1),
        proc(10, 1, "zsh", 10),
        proc(11, 10, "claude", 20),
        proc(12, 10, "codex", 30),
        proc(13, 1, "other", 40),
    ]
    .into_iter()
    .map(|p| (p.pid, p))
    .collect();
    assert_eq!(
        descendants(&all, 10)
            .iter()
            .map(|p| p.pid)
            .collect::<Vec<_>>(),
        [12, 11, 10]
    );
    assert!(descendants(&all, 99).is_empty());
}

#[test]
fn reads_claudes_session_registry_and_ignores_a_reused_pid() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join("sessions")).unwrap();
    fs::write(
        home.path().join("sessions").join("77.json"),
        json!({ "pid": 77, "sessionId": "s-1", "procStart": "500" }).to_string(),
    )
    .unwrap();
    assert_eq!(
        claude_session_of(&proc(77, 1, "claude", 500), home.path()),
        Some("s-1".into())
    );
    assert_eq!(
        claude_session_of(&proc(77, 1, "claude", 501), home.path()),
        None
    );
    assert_eq!(
        claude_session_of(&proc(78, 1, "claude", 500), home.path()),
        None
    );
}

#[test]
fn finds_a_codex_thread_by_folder_and_time_and_reads_its_messages() {
    let home = tempfile::tempdir().unwrap();
    let day = home
        .path()
        .join("sessions")
        .join("2026")
        .join("11")
        .join("25");
    fs::create_dir_all(&day).unwrap();
    let id = "01a2125f-0ee5-7e82-bf7d-a2baeed4a54b";
    let meta = |tid: &str, cwd: &str| {
        json!({ "type": "session_meta", "payload": { "id": tid, "cwd": cwd, "base_instructions": { "text": "x".repeat(100_000) } } }).to_string()
    };
    let done = |item: serde_json::Value| {
        json!({ "type": "event_msg", "payload": { "type": "item_completed", "item": item } })
            .to_string()
    };
    let file = day.join(format!("rollout-2026-11-25T12-02-29-{id}.jsonl"));
    let lines = [
        meta(id, "/repo"),
        done(
            json!({ "type": "UserMessage", "id": "u1", "content": [{ "type": "text", "text": "go" }] }),
        ),
        done(json!({ "type": "Reasoning", "id": "r1" })),
        done(
            json!({ "type": "AgentMessage", "id": "a1", "content": [{ "type": "Text", "text": "done" }] }),
        ),
    ];
    fs::write(&file, lines.join("\n") + "\n").unwrap();
    fs::write(
        day.join("rollout-2026-11-25T12-03-00-other.jsonl"),
        meta("other", "/elsewhere") + "\n",
    )
    .unwrap();
    let now = chrono::Utc::now().timestamp_millis() as f64;
    assert_eq!(codex_thread_of("/repo", 0.0, home.path()), Some(id.into()));
    assert_eq!(codex_thread_of("/repo", now + 60_000.0, home.path()), None);
    assert_eq!(codex_thread_of("/nope", 0.0, home.path()), None);
    assert_eq!(codex_rollout(id, home.path()), Some(file.clone()));
    assert_eq!(
        codex_history(&file),
        [
            ChatItem::User {
                id: "u1".into(),
                text: "go".into(),
                images: None
            },
            ChatItem::Assistant {
                id: "a1".into(),
                text: "done".into()
            }
        ]
    );
}

#[test]
fn shows_the_images_in_codex_and_claude_user_messages() {
    let dir = tempfile::tempdir().unwrap();
    let s = ImageStore::new(dir.path().join("images"));
    let img = s.put("image/png", &decode_b64(PNG)).unwrap();
    let path = img.path.to_string_lossy().into_owned();
    let item = json!({ "type": "userMessage", "id": "u1", "content": [{ "type": "text", "text": "see" }, { "type": "localImage", "path": path }] });
    assert_eq!(
        codex_item(&item, "/r", Some(&s)),
        Some(ChatItem::User {
            id: "u1".into(),
            text: "see".into(),
            images: Some(vec![img.id.clone()])
        })
    );
    assert_eq!(
        codex_item(&item, "/r", None),
        Some(ChatItem::User {
            id: "u1".into(),
            text: format!("see\n[image {path}]"),
            images: None
        })
    );

    let mut buf = ItemBuffer::new();
    let m = json!({
        "type": "user",
        "uuid": "c1",
        "message": { "role": "user", "content": [{ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": PNG } }] },
    });
    ClaudeReader::new("/r", Some(s.clone()))
        .message(&mut buf as &mut dyn Items, m.as_object().unwrap());
    assert_eq!(
        buf.items(),
        [ChatItem::User {
            id: "c1".into(),
            text: String::new(),
            images: Some(vec![img.id])
        }]
    );
}
