//! Optional, account-free Codex and Claude integrations. Exercise real CLI
//! handshakes, streaming context counters and compaction with a tiny local
//! model. Independent switches let CI or developers have either executable.
use super::http::Server;
use super::*;
use axum::{
    Router,
    extract::{OriginalUri, State},
    response::{IntoResponse, Response},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const ANSWER: &str = "Context ready";

async fn stream(State(calls): State<Arc<AtomicUsize>>, OriginalUri(uri): OriginalUri) -> Response {
    let frames = if uri.path().ends_with("/responses") {
        let item = json!({"id":"msg_demo","type":"message","role":"assistant","phase":"final_answer",
            "content":[{"type":"output_text","text":ANSWER,"annotations":[]}]});
        let mut added = item.clone();
        added["content"] = json!([]);
        vec![
            json!({"type":"response.created","response":{"id":"resp_demo","model":"gpt-5.4","object":"response","created_at":1,"status":"in_progress","output":[]}}),
            json!({"type":"response.output_item.added","output_index":0,"item":added}),
            json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"item_id":"msg_demo","delta":ANSWER}),
            json!({"type":"response.output_item.done","output_index":0,"item":item}),
            json!({"type":"response.completed","response":{"id":"resp_demo","model":"gpt-5.4","object":"response","created_at":1,"status":"completed","output":[item],"usage":{"input_tokens":700,"output_tokens":10,"total_tokens":710}}}),
        ]
    } else if uri.path().ends_with("/messages") {
        vec![
            json!({"type":"message_start","message":{"id":"msg_abc","model":"claude-sonnet-4-6","type":"message","role":"assistant","content":[],"stop_reason":null,
                "usage":{"input_tokens":600,"cache_read_input_tokens":100,"cache_creation_input_tokens":0,"output_tokens":0}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":ANSWER}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":10}}),
            json!({"type":"message_stop"}),
        ]
    } else {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    };
    calls.fetch_add(1, Ordering::Relaxed);
    let response = frames
        .into_iter()
        .map(|event| format!("event: {}\ndata: {event}\n\n", string(&event["type"])))
        .collect::<String>();
    ([("content-type", "text/event-stream")], response).into_response()
}

/// No inherited account or model configuration, and no shared Codex daemon.
async fn configured(kind: &str, variable: &str, base: &str) -> Result<Daemon> {
    let program = PathBuf::from(env::var_os(variable).with_context(|| format!("set {variable}"))?);
    ensure!(
        program.is_absolute() && program.is_file(),
        "provide an absolute executable in {variable}"
    );
    let home = Home::new("context").await?;
    std::os::unix::fs::symlink(program, home.path().join("installed-cli"))?;
    let codex = home.path().join(".codex");
    fs::create_dir_all(&codex)?;
    fs::write(
        codex.join("config.toml"),
        format!(
            r#"
model_provider="fixture"
model_context_window=64000
check_for_update_on_startup=false
[model_providers.fixture]
name="Fixture"
base_url="{base}/v1"
wire_api="responses"
[analytics]
enabled=false
"#
        ),
    )?;
    let wrapper = home.path().join("fixture-cli");
    fs::write(
        &wrapper,
        format!(
            r#"#!/bin/sh
if [ "$2" = daemon ]; then exit 1; fi
export CODEX_HOME="$HOME/.codex"
export ANTHROPIC_API_KEY=local-only ANTHROPIC_BASE_URL={base}
export CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 DISABLE_AUTOUPDATER=1
export HTTPS_PROXY=http://127.0.0.1:1 HTTP_PROXY=http://127.0.0.1:1 NO_PROXY=127.0.0.1
exec "$HOME/installed-cli" "$@"
"#
        ),
    )?;
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700))?;
    home.append_config(&format!(
        "[agents.measured]\nrun='{} --model {{model}} {{prompt}}'\nchat='{kind}'",
        wrapper.display()
    ))?;
    home.open().await
}

async fn check(kind: &str, variable: &str, model: &str, expected: u64) -> Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let server = Server::serve(Router::new().fallback(stream).with_state(calls.clone())).await?;
    let d = configured(kind, variable, &server.url).await?;
    let id=d.start(json!({"agent":"measured","model":model,"prompt":format!("Reply {ANSWER}"),"access":"auto"})).await?;
    for compact in [false, true] {
        if compact {
            d.call("chat.compact", json!({"id":id})).await?;
        }
        let matches = |item: &Value| {
            if compact {
                item["kind"] == "notice" && item["text"] == "Context compacted"
            } else {
                item["kind"] == "assistant" && item["text"] == ANSWER
            }
        };
        let state = d
            .wait("chat.get", json!({"id":id}), |state| {
                let items = rows(&state["items"]);
                state["busy"] == false
                    && items
                        .iter()
                        .any(|item| matches(item) || item["tone"] == "error")
            })
            .await
            .with_context(|| {
                format!(
                    "{kind} completion, compact={compact}, {} local model requests",
                    calls.load(Ordering::Relaxed)
                )
            })?;
        let items = rows(&state["items"]);
        ensure!(
            items.iter().any(matches),
            "{kind} completion failed, compact={compact}, {} local model requests",
            calls.load(Ordering::Relaxed)
        );
        assert_eq!(
            items.iter().filter(|item| item["kind"] == "user").count(),
            1
        );
        let usage = d.call("chat.context", json!({"id":id})).await?;
        if compact {
            assert!(usage["used"].is_null());
        } else {
            assert_eq!(usage["used"], expected);
            assert!(
                usage["limit"]
                    .as_u64()
                    .is_some_and(|limit| limit > expected)
            );
            assert!(calls.load(Ordering::Relaxed) > 0);
        }
    }
    d.stop().await
}

#[tokio::test]
#[ignore = "set SATURN_TEST_CODEX to the absolute path of a local installation"]
async fn real_codex_tracks_tokens_and_compacts_with_a_loopback_provider() -> Result<()> {
    check("codex", "SATURN_TEST_CODEX", "gpt-5.4", 710).await
}

#[tokio::test]
#[ignore = "set SATURN_TEST_CLAUDE to the absolute path of a local installation"]
async fn real_claude_counts_cached_input_and_compacts_with_a_loopback_provider() -> Result<()> {
    check("claude", "SATURN_TEST_CLAUDE", "claude-sonnet-4-6", 700).await
}
