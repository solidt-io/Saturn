# Programmable Saturn and agent orchestration

Decision notes, 28 December 2026. The first review used `4393e82`. The migration baseline is now `a07fc7f`, including [Spaces in Tasks](rune-plan.md#8a-preserve-spaces-as-part-of-the-tasks-experience). See [the Rune UI desktop](../prototypes/rune/README.md) for what runs today.

## Recommendation

Keep the headless Rust daemon. Build Saturn's own graphical editor with programmable editing primitives and discoverable controls. Use Neovim as a reference for scripting and modal editing. Use rune-rs and Anomaly Rune UI for the desktop. Keep the public model independent of both. Ship complete orchestration in the default distribution. Test whether a user can change just one step in a small plugin and still receive updates to everything else. Full replacement remains available through the same public interfaces.

Separate five contracts.

1. **Domain operations and events.** A versioned API exposes sessions, agent runs, test runs, approvals, worktrees, artifacts and their revisions. Plugins register their own operations, events and tools through a public registry. Start with the existing RPC methods. Give each command an ID, typed parameters, context requirements, help, permission checks and a way to discover availability. Use the same handlers for shortcuts, CLI, scripts and permitted MCP calls. Each caller retains its own permissions.
2. **Local views and input.** Each client owns windows, focus, selection, drafts and layout. Let scripts request state through selectors, construct nested views, define commands and respond to events. Use stable IDs to retain scroll, input and resource handles during reload. Keep terminal bytes and streaming text on the native rendering path. Give plugins scoped subscriptions and clean them up as a group. A replacement client may render everything itself.
3. **Durable runs.** The [bundled orchestration plugin](rune-plan.md#5e-extend-the-bundled-orchestration-workflow) supplies a ready-to-run workflow. Optional extensions modify named steps before execution. Rust validates and records the chosen steps, inputs, permissions and revisions before executing anything. Editing a script affects future runs. Offer an explicit preview before migrating an active run. A UI reload or a second window must never launch another worker.
4. **Plugin data.** Offer each plugin a private SQLite database with schema migrations, queries and transactions. Tasks ships as an optional package with the same SDK and grants as a user plugin. A different planner can own every table and workflow and submit work directly to orchestration. The host tracks each store independently of its package so users can switch, export, restore or purge data even after uninstalling. See [plugin storage](rune-plan.md#5b-give-plugins-their-own-sql-databases) and [the lifecycle rules](rune-plan.md#5c-manage-plugin-data-across-installation-replacement-and-removal).
5. **Programmable MCP.** Profiles select the instructions, tools, prompts and resources Saturn publishes to each agent. Plugins can wrap or replace default handlers, including delegation. The daemon checks the final action independently of its MCP presentation. See [the MCP milestone](rune-plan.md#5d-make-saturns-mcp-behavior-programmable).

[Neovim's API contract](https://neovim.io/doc/user/api/#api-contract) and [external UI protocol](https://neovim.io/doc/user/api-ui-events/) show how to decouple clients. Saturn should expose meaningful resources such as a failure with a source location, leaving each client free to present a list, a marker or a mobile notification. [WezTerm's reload guidance](https://wezterm.org/config/files.html) motivates side-effect-free setup. [Zellij's plugin permissions](https://zellij.dev/documentation/plugin-api-permissions) are a useful model for separate access to events and actions.

## Alternatives worth testing

| Option | What it buys Saturn | What remains to prove |
| --- | --- | --- |
| Rune-rs with Anomaly Rune UI | Existing native demo, editable Rust-like scripts and a plausible path to a shared mobile renderer | Saturn owns the widget bridge. The desktop already composes native controls, including a terminal and a code editor, from a validated script tree. Test deeply nested layouts, custom callbacks and native editor performance before committing. [Rune UI](https://github.com/anomalyco/rune) is pre-release. |
| Lua via [mlua](https://docs.rs/mlua/latest/mlua/) with the same renderer | Familiar config for [Neovim Lua](https://neovim.io/doc/user/lua/) users, lightweight runtime, functions as callbacks | Still needs the same UI and domain APIs. Neovim plugins expect a real editor and its `vim.*` services. Choose one embedded language for the first release. |
| [Makepad and Splash](https://github.com/makepad/makepad/blob/main/splash.md) | Strongest alternative if building the UI bridge dominates. Widget definitions, scripting and [live reload](https://github.com/makepad/makepad/blob/main/platform/src/live_reload.rs) are part of one stack with [mobile targets](https://github.com/makepad/makepad). | Prove user-installed files can add a panel to a packaged build outside the source checkout. Test focus, failed edits, touch and text input. Expect framework-specific scripts. |
| [Slint interpreter](https://docs.rs/slint-interpreter/latest/slint_interpreter/) | Can load component definitions at runtime and bind them to host callbacks | Adds a UI language alongside workflow scripting. Reassess if visual component authoring becomes the priority. |
| Saturn's own editor | Native graphical tools and programmable editing share a single document model. | Test composable text objects, repeat, undo, plugin reload and editing latency. Budget separately for language tooling and input methods. |

## Two local checks

A release-mode microbenchmark compared Rune-rs 0.14.2 and vendored Lua 5.1 via mlua 0.12.3. Both scripts called the same shape of Rust helper four times and returned the same four strings. After 30 warmups per case, three runs gave these median ranges in microseconds.

| Operation | Samples per run | Rune-rs | Lua |
| --- | ---: | ---: | ---: |
| Create host, register helper, load and call | 300 | 1917–1921 | 33–34 |
| Reuse host, load and call | 1000 | 15.64–15.68 | 3.70–3.76 |
| Call an already loaded function | 5000 | 0.62–0.65 | 0.58–0.60 |

This measures tiny in-memory scripts. It excludes disk, queueing, production validation, rendering and end-to-end latency. The demo currently checks files every 400 ms and recreates contexts on edits. Reuse a host per trust boundary and watch file changes before optimizing the language. Set a provisional goal of 100 ms p95 from save to the first changed frame. Measure 100 edits in a live chat with ten panels, including invalid edits and atomic file replacement.

A second experiment used an isolated `SATURN_HOME`, an ephemeral local daemon, a throwaway Git project and Neovim 0.12.6 with a clean profile. A fixture emitted a test failure at `lib.rs:2:5`. Neovim ran the existing CLI, parsed the human-readable result, populated quickfix and successfully jumped to line 2. The CLI dropped the column. For a real client expose structured test results, including machine, checkout, revision, line and column. Do not rely on parsing terminal output.

## Neovim concepts to adopt

| Concept | Saturn behavior and acceptance test |
| --- | --- |
| [Buffers, windows and tabs](https://neovim.io/doc/user/windows/) | One session can appear in a coding layout and a review layout with different scroll positions. Closing either view leaves the same agent alive. |
| [Operators and motions](https://neovim.io/doc/user/map/#map-operator) | Compose an action such as explain, test or review with a target such as selected lines, a diff hunk, a failing test or a task. Preview the exact context before sharing it with a provider. |
| [Quickfix and location lists](https://neovim.io/doc/user/quickfix/) | Navigate failures, review findings and approvals across the workspace or only in the current pane. Keep a history of result sets. Never jump to an unrelated local file with the same path. |
| [Diagnostic namespaces](https://neovim.io/doc/user/diagnostic/) and [extmarks](https://neovim.io/doc/user/api/#api-extended-marks) | Separate test, LSP and agent findings. Anchor comments across local edits. Mark stale findings after a revision change and require revalidation before applying a patch. |
| [Autocommand groups](https://neovim.io/doc/user/lua-guide/#lua-guide-autocommands) and [health checks](https://neovim.io/doc/user/health/) | Inspect which plugin registered a command or subscribed to an event. Reload it alone. Explain missing tools, offline machines, permission denials and shortcut collisions. |
| [Undo branches](https://neovim.io/doc/user/undo/) | Fork two approaches from one revision. Compare the resulting patches and test reports. Restoring a chat or workspace cannot undo a sent message, deployment or other external effect. |

## Gaps in agent orchestration

Main already has delegation, worktrees, bots, schedules, an orchestrator, worker grants, capacity checks, a SQLite queue, task blockers, PR status, turn previews and handoff. See the [manual](https://github.com/solidt-io/Saturn/tree/a07fc7f/docs) under Agents, Hub, Tasks and Spaces, plus `workers/queue.rs`, `orchestrator.rs` and `turns.rs` at the migration baseline. Extend these paths in order.

1. **Bind consent to one action.** The current orchestrator checks that a later user turn exists and relies on the model to interpret agreement. For consequential actions, show an explicit decision bound to the exact target, arguments, revision and expiry. Reject a changed request. Test that “wait” or a question cannot authorize it.
2. **Recover uncertain jobs.** Keep the existing safe pause after an ambiguous launch. Persist a dispatch ID on both ends and query the worker for the matching session before any retry. Reconcile existing jobs after restart, preserve revoked grants and show unresolved outcomes. Simulate a dropped acknowledgement after the remote process starts. Require one worker. [Symphony's specification](https://github.com/openai/symphony/blob/main/SPEC.md) describes useful scheduling and reconciliation patterns.
3. **Connect tasks to executable runs.** An authorized user selects a workflow in any planning plugin. Submit a self-contained run description over the public API. Snapshot its dependency graph, reject cycles, assign one owner per writable worktree and record why each step is queued, blocked, waiting or complete. A board edit by itself cannot start work. Pause new dispatches on budget exhaustion. Make cancellation of running children explicit.
4. **Give reviewers the exact work.** Attach base revision, resulting commit or captured patch including uncommitted changes, test results and findings to each attempt. Invalidate stale verification when the patch changes. Test and review the same immutable revision. Allow independent steps to run in parallel or in the order chosen by the workflow. Require a separate integration decision. Track elapsed time, retries and available provider usage across the whole run, with unknown costs visible.
5. **Make context inspectable.** Preview the files, selected ranges, task, prompt, skills and prior answers sent to each agent. Include source revision and provenance. Let users remove items and hand off only chosen material. Record a redacted audit trail that explains routing, decisions and attempts.

## First decision test

Ship “review this failing test” as a working command. Have a user add a targeted test rerun before review through the public SDK, leaving the rest of the bundled workflow unchanged. A test failure should appear in Saturn's results list and editor. The user selects it, previews context, and starts an isolated worker. A new panel shows the patch and test evidence. Reload the panel, close the desktop, then reopen the run from another client. Verify one job, intact drafts and a review on the right revision. If this requires a new hardcoded Rust action per workflow, improve the API first. If generic view composition dominates the work, compare Makepad with the same exercise.
