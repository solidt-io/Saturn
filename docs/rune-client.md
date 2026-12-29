# Building a Saturn client

[`saturn-client`](../crates/saturn-client/src/lib.rs) talks directly to a running `saturnd` over WebSocket. Its normal dependencies contain no other Saturn crate, daemon process, PTY implementation, Rune runtime or UI toolkit. An independent renderer needs the public protocol and an authorized connection. It can run with every other window closed.

## Try it

Run `saturn daemon` in one terminal or keep your existing daemon running. Use `saturn token` locally to obtain its address and owner token. Set `SATURN_URL` and `SATURN_TOKEN` privately in the shell that runs the [reference client](../crates/saturn-client/examples/reference/main.rs). The example defaults to `ws://127.0.0.1:7317`. Keep tokens out of command history, logs and process arguments.

```sh
cargo run --locked -p saturn-client --example reference -- list
cargo run --locked -p saturn-client --example reference -- history "$SESSION"
cargo run --locked -p saturn-client --example reference -- send "$SESSION" "Continue this conversation"
cargo run --locked -p saturn-client --example reference -- watch "$SESSION"
cargo run --locked -p saturn-client --example reference -- review "$SESSION"
cargo run --locked -p saturn-client --example reference -- terminal "$SHELL_SESSION"
```

Use IDs from `list`. `watch` writes a JSON snapshot whenever the open conversation changes. Ctrl+C closes the connection. `review` displays a pending tool request and waits for an explicit local choice. Pressing Enter leaves it pending. `terminal` reads scrollback once and detaches. Set `SATURN_HUB_ENV` to the exact name of a linked environment to perform the same operations through the Hub. An unavailable route fails without falling back to the local machine.

## Ownership and authentication

| Component | Responsibility |
| --- | --- |
| `saturn-daemon` | Owns process lifetimes, sessions, PTY subscriptions, task execution, access checks, relay routing, plugin permissions and recovery. |
| `saturn-chat` | Drives agent CLIs, records history, tracks live requests and hands explicit decisions to the correct process. |
| `saturn-repo` | Implements repository and worktree operations that the daemon authorizes and schedules. |
| `saturn-client` | Reconciles snapshots and live events, scopes commands, keeps local drafts and subscriptions, and reconnects. |
| `saturn-cli` | Parses terminal commands and adapts MCP requests. Its low-level `SaturnClient` re-export uses the same transport. |
| `packages/protocol` | Remains the compatibility contract for the existing TypeScript applications during migration. |
| Renderer and optional `HostServices` | Own presentation, local secure storage and user-initiated clipboard or capture actions. The socket cannot invoke these host functions. |

Closing a chat, a PTY subscription or an entire client never sends an interrupt, approval, kill, driver switch or worktree cleanup. These require explicit commands on an authorized route. Planning records remain in their owning plugin. Recovering a live process after a renderer disconnect does not promise that an arbitrary CLI can survive a daemon restart.

A regular socket upgrades at `/?token=…`. A missing or wrong token fails the handshake. A Hub member invitation grants no access to this socket. Treat any code with the owner token or platform access as trusted. Use an authenticated private network or `wss`, keep the token in OS credential storage and never display `SaturnClient::url()`. `redact` removes the token from diagnostic URLs.

`Pairing::parse_link` accepts the QR or deep link produced by `saturn pair`. Parsing is local. Show the destination, confirm the user intends to trust it and assign an opaque persistent local key before connecting. Retain the same key across normal reconnects. Allocate a different key if replacing the paired owner. A display name, branch, project or session ID alone is insufficient to identify a destination.

## Wire contract and compatibility

The [v1 fixtures](../crates/saturn-client/fixtures/protocol-v1.json) contain sanitized request, success, failure, streaming, PTY, relay and recovery cases. Each WebSocket frame carries a JSON object.

```json
{"id":41,"method":"chat.get","params":{"id":"chat"}}
{"id":41,"result":{"sessionId":"chat","busy":false,"ready":true,"approvals":[],"items":[]}}
{"id":42,"error":{"message":"Method unavailable through the mobile Hub"}}
{"event":"chat.delta","data":{"sessionId":"chat","itemId":"a1","text":"Ændrer filen"}}
```

Request IDs are unique per client. Correlate replies by ID, never by arrival order. Events can occur before a pending reply. The ordered reader applies a reply before any later event. `subscribe()` gives a coalesced revision counter. Subscribe before loading a view and read `state`, `chat`, `terminal` or `pending` after each wakeup. Renderers need no callback on the socket thread.

Start every route with `hello`. Breaking wire changes require a new protocol number. New optional methods advertise independent minimum versions in `capabilities`. Keep added fields optional, tolerate unknown fields and do not infer permissions from an advertised capability.

| Peer | Expected behavior |
| --- | --- |
| Earlier protocol 1 without a capability map | Use the original sessions, chat, approval and PTY methods. Probe Hub discovery and optional state, using `chat.get` if `chat.statuses` is unavailable. |
| Protocol 1 with a capability map | Check `hello.supports(name, minimum)`. Never infer a missing optional API from the daemon build string. |
| Protocol 1 with Rune disabled or broken | Ordinary orchestration stays available. A broken script reports diagnostics through `rune.status`. Disabled hosts omit Rune capabilities. |
| Linked Hub environment | Negotiate `hello` independently. The Hub allowlist can still deny a method supported by the upstream daemon. |
| Unknown protocol number | Fail that route before loading sessions or submitting actions. |

## Direct and Hub clients

```rust
use saturn_client::{ClientResult, Pairing};

async fn inspect(pair: &Pairing, local_id: &str, session_id: &str) -> ClientResult<()> {
    let client = pair.workspace(local_id, true)?;
    client.connect().await?;
    let machine = client.direct();
    let target = machine.session(session_id);
    let chat = client.open_chat(&target).await?;
    println!("{} items", chat.items.len());
    client.close_chat(&target);
    client.close();
    Ok(())
}
```

Use one `Workspace` per pairing. `connect` waits for the direct machine's required snapshots. For a linked machine use `client.via(name)` followed by `client.wait_ready(&machine).await`. Save the complete `Target`, including the pairing key, optional environment and local session ID, for drafts, notifications, approvals and navigation.

- Initial reads use `sessions.list`, `projects.list` and `chat.statuses`. Optional `app.get` and `agents.list` run separately. Session and project changes that race older replies take precedence.
- `hub.environments` subscribes the socket to discovery. `hub.connection` and `hub.environments` update routes. `hub.call` carries `name`, `method` and `params`. `hub.event` carries `name`, `event` and `data`. The client never connects with a linked machine's token.
- `open_chat` reads `chat.get`. Apply `chat.reset`, upsert `chat.item` by item ID, append `chat.delta` to text or tool output, and reconcile `chat.status` and `chat.suggestion`. Protocol 1 has no chat event cursor. A race during a history read triggers a coalesced reread to avoid duplicating deltas.
- Compare `MachineState.project_revision` and `board_revision` per visible machine. Both change on reconnect. A `board.changed` event updates only the affected machine’s board marker. Project updates and removals advance its project marker. These opaque values allow an inactive view to defer reading until it becomes visible.
- `send`, `send_images`, `send_draft` and `interrupt` submit once. Local draft revisions prevent a late acknowledgement from clearing newer edits. The host chooses how to persist drafts between app launches.
- `refresh_agents(&machine)` rereads installed agent and provider capabilities for that route. A slower response from an earlier request cannot overwrite the refreshed agent list.
- A UI that supports an explicit message queue can call `send_if_idle(&target, text, project_revision)`. The SDK checks the active route revision, open conversation, readiness, idle state and lack of pending approvals under the same lock as submission. Keep an unconfirmed item locally and require a user decision after any disconnect.
- Render `pending(&target)` and retain the exact `PendingApproval` handle for the displayed request. `approve` takes `Allow`, `Always` or `Deny`. Use `answer` for questions and mask secret values. Repeated taps, replaced requests and handles from old connections cannot submit twice. Refresh the card after reconnect.
- `attach` reads `pty.attach` with `id`, `cols` and `rows`. Apply initial scrollback before early `pty.data` bytes, resize with `resize`, write with `input` and release only this subscription with `detach`. Linked terminals use `hub.pty` and socket-specific `hub.pty.data`. A local terminal buffer retains at most 2 MiB on UTF-8 boundaries and reports truncation.
- `request` sends another documented RPC once. Typed approval and terminal methods enforce local checks. The daemon remains responsible for authorization, including restrictions on raw clients.

## Reviewed worktree cleanup

An authorized desktop may pass `{"review":true}` to `worktrees.list` or include `review: true` alongside a `worktrees.set` patch. The returned `review` has the same shape as the worktree snapshot, filtered on the daemon using its own clock. The list excludes dirty trees and those with active sessions. A tree must be merged or have met the configured nonzero idle age.

Display the eligible rows with their project, path and branch. Keep the approved object tied to the same connected machine. After explicit confirmation, send `worktrees.clean` with that exact object as `review`. The daemon checks the current settings and each entry against a new eligible snapshot. Changed candidates require another review. Newly eligible trees are excluded. The response names removed paths.

Earlier clients can still request the original unbounded manual cleanup with `{}`. A current native client disables the reviewed action if its peer omitted the review object. Never substitute an empty request for missing consent. A disconnect, account change or switch of machine invalidates a pending review.

## Phone notifications

`Pairing::notifications(None, false)` opens the daemon's dedicated receive-only socket with previews disabled. Each `next_batch()` contains an epoch and sequence cursor plus approval, completion, dismissal or test notifications. Keep the last processed cursor per pairing and pass it back on reconnect. A dismissal cancels the alert for the same pairing, environment and session. A tap opens the reconciled conversation and never authorizes an action. This connection has its own lifecycle so a platform service can keep listening while the interactive client is suspended.

Both sockets send the paired bearer token in the handshake header. For `wss://` the Rust client uses a per-connection rustls provider and the Mozilla trust anchors shipped by `webpki-roots`. Cleartext `ws://` is intended for trusted local transports. Never put a private pairing link in a notification, log or process argument.

## Recovery and limits

A socket loss invalidates pending handles and stale route replies. With automatic reconnect enabled the transport retries after one second. On a new connection it renegotiates, reconciles and reattaches previously observed chat and terminal views. `close` suspends automatic attempts. Calling `connect` again resumes them. No prompt, decision, terminal input or worker command is replayed.

`Rejected` carries a server error, `Offline` indicates an unavailable route, `Busy` means a duplicate operation or backpressure, and `Stale` means the resource changed. Handshakes and SDK exchanges have a 12-second deadline. `Timeout` applies to reads. A disconnect or timeout after submitting a write can produce `Uncertain`. Check the current conversation and pending requests before deciding whether to submit again. Protocol 1 has no cross-connection idempotency key and cannot establish exactly-once network delivery after a lost acknowledgement.

The transport limits outgoing requests to 16 MiB each, 32 MiB of queued bytes, 512 queued frames and 4096 outstanding calls. Cancellation releases pending callbacks. Low-level callers wanting a longer deadline can wrap `SaturnClient::call` in their own timeout.

## Regression tests

```sh
cargo test --locked -p saturn-client --all-targets
cargo test --locked -p saturn-daemon --test client
cargo test --locked -p saturn-cli
```

The [headless harness](../crates/saturn-daemon/tests/client.rs) starts real daemons with temporary homes, private Git repositories and a fake stream-JSON agent. It exercises CLI-created chats and shells, reference-client continuation, a dropped renderer during an approval, streaming, interrupt, delegation, transcript resume, worktree cleanup and restoration. It repeats with scripting disabled, missing `init.rn`, a broken script and `--no-rune`. A second test uses two real daemons for Hub restrictions, isolated PTYs and reconnection. These tests run without a graphical shell, Expo or agent credentials. Renderer and signed mobile upgrades need separate platform checks.
