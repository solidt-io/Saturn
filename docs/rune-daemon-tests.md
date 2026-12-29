# Testing the native daemon

The [native integration suite](../crates/saturn-daemon/tests/native.rs) runs the compiled `saturnd` process over its public WebSocket API. Use it when changing a provider, a Rune package, a CLI protocol or an RPC handler. It runs on Linux without Bun, Node, a TypeScript compiler, a window system or an agent account.

## Run the baseline

Use a Rust toolchain compatible with the workspace, Git, a POSIX shell and Python 3. The [small provider fixture](../crates/saturn-daemon/tests/native/fixture.py) uses the Python standard library. Run from the repository root.

```sh
cargo build --locked -p saturn-cli -p saturn-daemon
cargo test --locked -p saturn-daemon --test native --test workflows --test mcp -- --test-threads=2
```

The [native CI job](../.github/workflows/native.yml) also runs the independent [Rust client](../crates/saturn-daemon/tests/client.rs), [package manager](../crates/saturn-daemon/tests/packages.rs) and [custom provider](../crates/saturn-daemon/tests/providers.rs) suites. To reproduce a single failure, use a test name or module filter.

```sh
cargo test --locked -p saturn-daemon --test native workers:: -- --test-threads=1
```

Each test gets fresh throwaway Git repositories, a blank home, a private Saturn state directory, and a loopback listener on an assigned port. The harness clears inherited credentials and Git settings before launching its children. The tests use real shell and PTY processes, real Git commands, real SQLite databases and the Rust client. The CLI MCP adapter reads and writes JSON-RPC lines through in-memory streams against its own authenticated connection. The legacy suites below still exercise the external CLI process.

Most tests use only the public API and the fixture filesystem. A few tests deliberately alter isolated SQLite records to reach rare transitions. The quota test expires the stored deadline, then waits for two real 30-second scheduler ticks. The worker recovery test closes the Hub, simulates a committed launch claim without a receipt, then starts the same Hub again. A job that may have launched must stay in the review queue. The scheduler test changes only the next bot deadline while the private daemon is stopped. It then verifies three real 30-second polling cycles and several process restarts without overriding the scheduler clock.

## Coverage by scenario

The original tests share state across several cases. The native suite groups assertions by the behavior under test and owns its fixtures per test. Test counts differ between runners.

| Legacy suite | Native module | Behavior checked |
| --- | --- | --- |
| [Daemon](../tests/daemon.test.ts) | [Daemon](../crates/saturn-daemon/tests/native/daemon.rs) | Token rejection, pairing links, update channels, redacted resource reports, shell output, prompt quoting, read-only diffs, stale editor revisions, workspace boundaries, test diagnostics and malformed microphone input |
| Daemon | [Projects](../crates/saturn-daemon/tests/native/projects.rs) | Project creation, reuse, origin and clone identity, archive events, worktree setup and cleanup, restoring a clean checkout, preserving uncommitted changes and optional Compose isolation |
| Daemon | [Automation](../crates/saturn-daemon/tests/native/automation.rs) | Scheduled runs, missed bot memory, local wiki sync, disconnected Hub peer, HTTP 410 for an expired phone, delivery to a second phone, pause, recovery and no duplicate run after restart |
| Daemon | [Chat](../crates/saturn-daemon/tests/native/chat.rs) | Claude-compatible streaming, tool decisions, secret question answers, ACP authentication, model selection, MCP discovery, provider switching, transcript replay and terminal recovery. Importing an agent launched in a shell uses Linux `/proc` |
| Daemon | [Uploads](../crates/saturn-daemon/tests/native/uploads.rs) | Inline size limits, incomplete uploads, 17 MiB chunk transfers, read-only chat attachments, quota notices, repeated overnight recovery and single-use retries |
| Daemon | [Images](../crates/saturn-daemon/tests/native/images.rs) | Images sent, read and replayed through two protocols, links, provider capability errors, background status changes and optional video snapshots |
| Daemon | [Boards](../crates/saturn-daemon/tests/native/board.rs) | Wiki Git sync, searchable settled transcripts, Markdown round trips and manual edits, task dependencies and review, design revisions, proposals and conflicts through MCP |
| Daemon | [MCP](../crates/saturn-daemon/tests/native/mcp.rs) | Delegation, progress, stopping, resumption, nesting limits and parent archive propagation |
| Daemon | [Forge](../crates/saturn-daemon/tests/native/forge.rs) | Local Forgejo API, review candidates and changes, wiki review automation, PR links on tasks, diff and checkout isolation, preserving local review edits and approval requests |
| Daemon and [Hub](../tests/hub.test.ts) | [Push](../crates/saturn-daemon/tests/native/push.rs) and [Hub](../crates/saturn-daemon/tests/native/hub.rs) | Web Push messages received with a test subscription, signature verification, private previews, removal of expired subscriptions, one-time relay catch-up, route permissions, settings and design updates, private history, exclusions and explicit saved-transcript opt-in |
| Hub | [Members](../crates/saturn-daemon/tests/native/members.rs) | Member token isolation from owner access, shared issues and pages, comments, polling, nested items, links and history, conflicting edits, membership revocation and leaving |
| Hub | [Workers](../crates/saturn-daemon/tests/native/workers.rs) | Parallel launches across two machines, resource limits and pending approvals, per-chat follow-up grants, revocation while waiting, cancel and dismiss, pinned Git revisions, paused queues and uncertain launches across restarts |
| [Orchestrator](../tests/orchestrator.test.ts) | [Orchestrator](../crates/saturn-daemon/tests/native/orchestrator.rs) | Ordinary chat visibility, cross-machine overview, one fresh human reply per action, no replay, protected secret answers, self-confirmation rejection and immediate loss of privileges after a role change |
| [Pi integration](../tests/pi.integration.ts) | [Pi](../crates/saturn-daemon/tests/native/pi.rs) | Adapter installation and real process arguments in the default suite. Optional real Pi covers access modes, restoring a file, steering, token counts, branches, restart, shell consent and compaction |

The separate [workflow suite](../crates/saturn-daemon/tests/workflows.rs) covers plan pinning and receipts after an uncertain worker launch. The separate [MCP suite](../crates/saturn-daemon/tests/mcp.rs) checks profile precedence, changed catalogs, cancellation, consent, package lifecycle, browser handoff and durable dispatch.

## Optional integrations

Run each check separately on a machine that has its prerequisites. Docker Compose is queried for missing services in the scratch checkouts. It does not start or pull a container. FFmpeg and ffprobe generate and inspect a four-second test clip locally.

```sh
cargo test --locked -p saturn-daemon --test native projects::compose_project_names -- --ignored
cargo test --locked -p saturn-daemon --test native images::video_snapshot -- --ignored
SATURN_TEST_PI="$(command -v pi)" cargo test --locked -p saturn-daemon --test native pi::real_pi -- --ignored
```

The Pi test requires an absolute Pi executable that can run with a blank `HOME`. If a launcher looks under `$HOME` for its installation, point `SATURN_TEST_PI` at a local wrapper containing the absolute paths to the installed runtime and CLI. Keep authentication, model selection and agent directories out of that wrapper. The harness supplies a loopback model, a dummy API key, temporary settings and an empty sessions directory. The integration was exercised with Pi 1.11.0.

[Pi's JavaScript adapter](../crates/saturn-chat/src/pi-extension.js) is embedded by [the Rust driver](../crates/saturn-chat/src/pi.rs). Pi loads it inside its own process for the pre-tool approval hook and MCP registration in interactive and RPC sessions. Saturn installs it atomically at `state/pi-saturn.js` when its contents change. Older `pi-saturn.ts` files are left untouched for rollback. Neither the daemon nor the native client invokes a TypeScript toolchain to install it.

## Comparison gates and remaining limits

Keep the legacy tests available during the migration. With the original JS workspace dependencies installed, run the old RPC suites against the same compiled daemon and CLI.

```sh
bun test tests/daemon.test.ts tests/orchestrator.test.ts tests/pi-policy.test.mjs --timeout 120000
bun test tests/hub.test.ts --timeout 120000
```

The legacy tests still exercise the TypeScript protocol client, the Expo module mocks in [the mobile route fixture](../packages/mobile/testHub.mjs), its connection counters, and the standalone Pi hook policy cases. The Rust suite exercises the daemon's side of those routes. The [client tests](../crates/saturn-daemon/tests/client.rs) separately cover connection ownership, subscriptions and route isolation. Native UI interaction, foreground and background transitions on physical devices, OS notification delivery, real hosted forge accounts and external provider subscriptions require their own platform or account checks. A successful headless run establishes server behavior within these limits.
