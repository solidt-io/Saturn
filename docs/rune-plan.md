# A programmable Saturn with Rune

> **Alt skal fungere som standard. Alt skal kunne tilpasses individuelt. Alt skal kunne erstattes.**

**Product commitment** — Preserve every existing Saturn feature on the platforms where it is available today. The standard installation includes the complete experience. Users can keep their existing setup, change one behavior or replace a feature entirely. Moving functionality into plugins is an implementation change. No user should have to write a script, find a package or rebuild a workflow to regain a feature Saturn already ships.

Implementation plan for saturnd, desktop, Android, iOS and independent clients. See the [personal Rune command guide](rune.md), [desktop guide](../prototypes/rune/README.md) and [Rune UI plugin guide](rune-plugins.md) for APIs you can use today.

**Implementation status** — This branch starts from `a07fc7f`, including Spaces. The native [desktop](../prototypes/rune/README.md) uses Anomaly Rune UI for windowing, drawing and input. Saturn embeds rune-rs for programmable UI, commands, editor extensions, durable orchestration, MCP and [agent providers](rune-providers.md). The optional [Mistral Vibe package](../packages/rune/mistral-vibe) demonstrates adding a protocol without changing the engine. The [migration inventory](rune-inventory.md) records evidence and remaining release checks for each workflow against both desktop baselines. Continue to ship the existing clients while platform checks are open.

## Implementation checkpoints

Each test below covers a particular scenario. A release must also pass the [workflow matrix](../tests/parity/workflows.tsv) and the [release checks](#release-checks) on its target platform.

| Steps | Working in this branch | Further verification |
| --- | --- | --- |
| 0 | [Public client](rune-client.md), [headless recovery](../crates/saturn-daemon/tests/client.rs), [inventory](rune-inventory.md) and [native CI](../.github/workflows/native.yml) | Keep the reference commits fixed. Recheck restricted and older peers on each release. |
| 1 and 1a | Bounded Rune execution and a [native comparison](../prototypes/rune/bench/workspace.py) with the original main conversation and editor | Measure real workloads, accessibility, other desktop states and per-platform rendering. A matching layout can still have different text or pixels. |
| 2–4 | [Personal commands](rune.md), [atomic reload](../crates/saturn-rune/tests/reload.rs), key overrides, [conflicts and discovery](../prototypes/rune/bench/commands.py), and the [headless completion hook](../crates/saturn-daemon/tests/rune.rs) | Re-run multi-window, recovery and stream tests when adding new event kinds. |
| 5 and 5a | Local modules, typed options, sequences, [editor callbacks](rune-editor.md), language servers, SQL, diagnostics, modal editing and split views | Test more languages and host input methods. Keep incomplete workflows in the inventory. |
| 5b–5e | [Private SQL](rune-storage.md), migrations and recovery, [MCP profiles](rune-mcp.md), [orchestration packages](rune-workflows.md) and [visible consent](../prototypes/rune/bench/packages.py) | Retest upgrades of real user distributions, interrupted runs and remote service failures. |
| 5f | [Provider SDK and setup](rune-providers.md), [independent adapter tests](../crates/saturn-daemon/tests/providers.rs), and [Mistral Vibe](../prototypes/rune/bench/vibe.py) against the released app server with a loopback model service | Confirm the subscriber's own catalog, model availability and limits in their Vibe account. The test service cannot prove an entitlement. |
| 6–7 | [Component catalog and renderer fallbacks](rune-layout.md), [plugin inventory](rune-plugins.md), [classic compatibility check](rune-migration.md), component inspection and replacement, [profile switching](../prototypes/rune/bench/profiles.py), [persistent panes](../prototypes/rune/bench/windows.py) and [package authoring](../prototypes/rune/bench/starter.py) | Verify individual third-party scripts against the migration guide. The read-only check can suggest APIs but cannot evaluate the behavior of a JavaScript plugin. |
| 8 and 8a | [Distribution manifest](../packages/rune/distribution.toml), [package lifecycle](rune-packages.md), [replaceable panels](../prototypes/rune/bench/components.py), [independent SQL planner replacing Tasks](../prototypes/rune/bench/views.py), [Tasks and Spaces](rune-spaces.md), native and web Spaces clients | Standard packages opt into native page widgets through the same public UI API. Verify other independent replacements and signed desktop upgrades and rollback. |
| 9 and M1–M2 | [Client SDK](rune-client.md), [reference client](../crates/saturn-client/examples/reference/main.rs) and [mobile clients](rune-mobile.md). The Android debug build and host tests can run independently. | Test Android and iOS on devices with the existing app data, signing identities, accessibility, notifications, recovery and rollback. |
| 10 | Native packaging, Rust clients and a separate build path alongside the legacy build | Retire the existing TypeScript code and publishing routes only after replacements pass the relevant platform checks. |

**Goal** — Run CLI agents headlessly, give Saturn its own programmable graphical editor and let people replace the desktop and entire features while sessions are live. A user can disable Tasks, build a different planning tool with its own SQL schema and ship it as part of a Saturn distribution.

**Default experience** — Ship a complete orchestration plugin enabled in the standard distribution. A fresh install can plan, delegate, test and review work with no personal configuration. Let users change a single decision or step in a separate plugin and keep receiving compatible improvements to the rest of the workflow.

**Bundled plugins** — Shipping a plugin with Saturn changes how users obtain it. Every bundled feature plugin uses the same public SDK, manifest, loader, grants, storage, lifecycle and resource limits as an independently installed package. If Tasks needs a missing operation, design and document a general API available to everyone before using it. No special cases keyed by package ID, publisher or installation source.

**Migration target** — Remove TypeScript from Saturn, including the clients, protocol sources, tests and build pipeline. Keep the existing Solid and Expo apps available for comparison and rollback during the migration. Build new features against Rust interfaces. Avoid adding another web adapter.

## Renderer and product direction

The [architecture review](architecture-research.md) adds composable actions and targets, shared diagnostics and durable agent runs. Neovim is a design reference. Saturn owns the editor and runs without Neovim. Build the desktop in Anomaly Rune UI and expose scriptable operations through rune-rs. Keep the public model independent of framework internals. Use the older lab for focused experiments with dynamic controls.

- **With step 0**, define stable resource IDs, structured results, explicit action consent and reconciliation for ambiguous worker launches. Reuse the worker queue. Treat the current board as a migration fixture for the optional Tasks package.
- **With steps 3–5**, expose a test failure in Saturn's results list and editor. Let a user-defined command review a selected failure in an isolated worktree. Capture the precise patch under review.
- **Before step 7**, demonstrate independent plugin reload during this run. Keep durable steps pinned to their original definition, even when the script changes. Use the acceptance test in the review before retiring a shipping client.

## What belongs where

| Layer | Owns | Must work without |
| --- | --- | --- |
| Rust core in saturnd | CLI drivers, PTYs, session lifecycle and history, worktrees, task delegation, approvals, permissions, storage, machine routing and RPC | Rune, a desktop, a particular layout or an installed distribution |
| Rune on the owning daemon | User commands, workflow choices, event handlers, automation and MCP profiles | A connected window |
| Rune on the user's desktop | View composition, mappings, modes, presentation rules and local reactions to state | Running UI code on a remote machine |
| Rust editor and native host | Buffers, transactions, rendering, input, focus, accessibility, live terminals and platform services | Neovim and private daemon internals |
| Plugin storage service | Opening private SQLite databases, enforcing ownership, transactions, backups and resource limits | Tasks or any particular plugin schema |

Use one Rust integration crate with two host interfaces. The daemon runs automation once per event. The local desktop host runs view code per window. Clients exchange data and named actions with saturnd over RPC. Layout trees stay inside the client. Opening two windows must never double a job. A machine serving sessions has no authority to install UI code on a client.

Full UI control has three levels. A user can rearrange or remove application views in Rune, replace individual widgets using public component APIs, or replace the entire client over RPC. A custom renderer can draw something the Rune widgets cannot express. OS window decorations and permission prompts belong to the platform. Rust independently enforces access checks regardless of which client draws an approval.

### How Rune draws the desktop

- **[rune-rs](https://github.com/rune-rs/rune)** compiles the trusted local scripts. [The shared host](../crates/saturn-rune/src/lib.rs) supplies the daemon API, and [the UI module](../crates/saturn-rune/src/ui.rs) produces a validated layout on each edit.
- **[Anomaly Rune UI](https://github.com/anomalyco/rune)** owns the desktop window, input dispatch, layout, text and pixels. [The entry point](../prototypes/rune/src/main.rs) runs a Rune UI `AppSpec`. [The renderer](../prototypes/rune/src/view.rs) maps the script tree to native elements. Editors use `rune-kit-core`. The earlier GPUI experiment has no role in this binary.
- **[saturnd](../crates/saturn-daemon/src/core.rs)** owns sessions and PTYs. Opening another window or saving a layout keeps those processes alive. A desktop action is sent through the same [Rust RPC client](../crates/saturn-cli/src/client.rs) as the CLI.

| Change | Implement it in | Rebuild needed |
| --- | --- | --- |
| Move the sidebar, change the status line or bind a command | A local Rune file using existing primitives | Save and reload |
| Filter sessions and render them as a list of buttons | Rune with public selectors, list and button widgets | Save and reload |
| Create tables, migrate a plugin database and display a new planning tool | Rune, SQL migrations and public widgets from step 5b | Apply migrations and reload |
| Add a terminal renderer with custom text shaping | A native Rust component | Compile the component and expose it to scripts |
| Add a new operation on an agent process | Rust core, public protocol and an authorized action binding | Build and deploy the changed Rust code |

The default [ui.rn](../prototypes/rune/ui.rn) composes the sidebar, title bar, tabs, conversation and editor. The [alternative layout](../prototypes/rune/examples/right.rn) adds a toolbar and moves the rail. The [Focus layout](../prototypes/rune/examples/focus.rn) supplies its own header and status line using live fields from the active session. Local edits replace the validated tree while the window retains drafts, open files and connections. Launch with `--bundled` to skip a personal layout. Daemon scripting is an independent opt-in. The [personal layout test](../prototypes/rune/bench/personal.py) verifies that an approved desktop file works across restarts with the daemon worker disabled.

## Release milestones

| Milestone | Steps | User-visible proof |
| --- | --- | --- |
| Headless baseline | 0 | A CLI agent keeps working after the last window closes. |
| Renderer proof | 1a | One Rune edit moves the Rune UI sidebar and changes a working button. |
| Programmable workflows | 1–4 | Edit a shortcut and its behavior, save, then use it immediately. |
| Editor and independent plugins | 5a–5c, 6 | Define a text object and build a SQL-backed planner with Tasks disabled. |
| Programmable MCP | 5d | Customize the tools available to each agent with all desktops closed. |
| Extensible orchestration | 5e | Run the bundled workflow, move one step, add another and keep both changes across a compatible update. |
| Programmable workspace | 5–7 | Replace the layout and chat presentation while an agent streams. |
| Complete distribution | 8 | Use all existing features on a fresh install and after upgrade. Customize one behavior, then restore the default. |
| Independent clients | 9 | Continue the same session in a client built solely against the public protocol. |
| Mobile migration | M1–M2, start after 0 | Chat, approve and reconnect on Android and iOS without Expo. |
| TypeScript removal | 10 | Build and test all supported targets from a clean checkout without a TypeScript toolchain. |

## Feature coverage required for migration

Start with the union of this checkout (`c254a53`) and `origin/main` (`a07fc7f`). This includes Saturn Spaces (`561115a`) and PRs #27, #29, #30 and #31. The groups below come from the [Saturn manual](https://github.com/solidt-io/Saturn/tree/a07fc7f/docs), desktop components and mobile routes. They are a starting inventory. At step 0, reconcile the target revision against commands, settings, RPC and MCP handlers, tests, platform integrations and release packages. Add features shipped during migration to the same inventory.

| Area to preserve | Representative workflows to verify |
| --- | --- |
| Agents and sessions | Start each supported CLI, select accounts and models, switch between chat and terminal, approve, interrupt, resume, hand off and inspect usage. |
| Orchestration and automation | Delegate work, run bots and schedules, select personal workers, route through the Hub, reconnect to pending work and use voice control. |
| Projects and history | Manage branches and worktrees, search threads, settle and reopen work, restore snapshots and import existing histories. |
| Editing and navigation | Use tabs, splits, files, modal editing, selection actions, shortcuts, command palette, custom commands and linked test failures. |
| Conversation and media | Keep one timeline when switching providers without sending an extra message. Fold tool activity, reveal progress through search and keep skill text out of user messages. Restore drafts, reuse saved prompts, attach and annotate images, link chats, dictate and listen to replies. |
| Tasks and Spaces | Preserve local boards, subtasks, blockers, shared issues, private and shared versioned documents, links between tasks and pages, and the standalone Spaces server, web and desktop clients. |
| Wiki and knowledge | Preserve Wiki, agent instructions, skills, scheduled maintenance, model choice, custom commands and opt-in pull request summaries. |
| Development tools | Review changes and pull requests in Forge, manage services, use the browser, emulator, design canvas and HTML previews. |
| Personalization | Keep themes, settings, key overrides, extension points, saved layouts and synchronization across machines. |
| Mobile and remote access | Pair, switch machines, reconnect directly and through the Hub, use notifications, chat, history, approvals, bots, tasks, issues, review, design, voice and usage where available. |
| Operation and delivery | Preserve headless service installs, CLI access, packaging, update channels, upgrades and recovery on supported platforms. |

Track each workflow separately with its existing entry points, default availability, platform, data and settings, new provider, public extension points, tests and migration status. Preserve existing opt-ins, account setup and permissions. A shipped feature must remain accessible through its usual entry points even when its implementation moves into a plugin.

For each feature, verify the three parts of the design principle.

1. **Works by default.** Compare a clean install and an upgraded profile against the existing behavior, including saved data and shortcuts.
2. **Can be customized individually.** Change one behavior through the public SDK. Verify the rest still works and accepts compatible upstream updates.
3. **Can be replaced.** Swap the provider, verify unrelated features still work, then restore the original with its data intact.

Keep the existing implementation available until the replacement passes the relevant checks. Record open gaps explicitly. A successful prototype or a minimal profile cannot establish feature parity.

## What should feel like Neovim

Open your own config in your editor. Pick an existing action, give it a key, then turn it into a function when you need more control. Save and try it in the session you already have open. When a shortcut surprises you, ask Saturn which file and line defined it. The same action should work from the palette, a key binding and a script whenever its required context is available.

The first useful workflow is **Rerun the last failed test**. Start in one file, `~/.config/saturn/init.rn`. Resolve the actual directory through `saturn_base::paths` so XDG and `SATURN_HOME` work. Keep this file suitable for a dotfiles repository.

```rust
// setup registers definitions and has no external effects.
pub fn setup() {
    saturn::command("user.retry", "Rerun the last failed test", retry);
    saturn::map("Alt+Shift+R", "user.retry");
    saturn::on("test.finished", report_failure);
}

pub fn retry(ctx) {
    for run in ctx.tests {
        if run.status == "failed" {
            return saturn::tests::run(run.name);
        }
    }
    saturn::message("No failed test in recent history")
}

pub fn report_failure(event) {
    if event.status == "failed" {
        return saturn::message(`Failed: ${event.name}`);
    }
}
```

A mapping in `init.rn` is a suggested shortcut for a local desktop. The CLI ignores it. A mapping in `ui.rn` can override that suggestion without changing daemon behavior.

Once native key dispatch lands, start even smaller by mapping an existing action with `saturn::map("Alt+Shift+R", "test.first")` inside `setup`. Replace that line with the registration above when you want to choose the suite yourself. The example shows the interface after steps 1–4. The command should already work without the event in step 3. Changing one condition to include `"error"` should change what the next keystroke does. Selecting a test suite by name reuses Saturn's existing runner. Individual test cases are outside this first version.

## Build in this order

### 0. Protect headless orchestration and define the client contract

- Establish the [feature inventory](#feature-coverage-required-for-migration) on the target branch. Use the desktop from `main` at `a07fc7f` as the visual baseline. Reconcile the newer pane layout, window prefix, Hub authorization and plugin pane work before editing those areas. Inventory existing JS extensions and shortcuts as compatibility fixtures.
- Capture a baseline using the existing daemon harness and fake agents. Start saturnd and the CLI with no desktop or Rune. Create a worktree, launch a chat and a shell, handle an approval, delegate a task, inspect history and stop the agents. Test interrupt, resume where supported, and cleanup. Repeat while attaching, dropping and reconnecting a client.
- Document ownership in `saturn-daemon`, `saturn-chat`, `saturn-repo`, `saturn-cli` and `packages/protocol`. Closing or unmounting a view only unsubscribes that view. Require explicit authorized commands for stopping a process, changing a driver's mode or removing a worktree. Keep durable agent runs and outstanding approvals in the core. Planning records belong to the plugin that created them.
- Publish capability and version information through an additive extension to `hello`. Record existing request, error, event, reconnect and PTY attachment behavior as protocol fixtures. Keep existing CLI, mobile, desktop and MCP consumers working. Test access at the daemon for direct and Hub connections before exposing a new action.
- **Done when** CI runs these scenarios on the current headless daemon. Repeat them with scripting disabled and with a deliberately broken config when step 2 lands. Losing a renderer never sends a kill, creates a second agent, replays a prompt or resolves an approval.

### 1. Prove the edit loop with a small Rust host

- Add `crates/saturn-rune` to the existing Cargo workspace. Start with the published Rune crate and check the version against Saturn's toolchains. Keep Rune types inside this crate. Use a fake host to test registering a named function, passing a context, returning a message and reporting a source location.
- Compile the entry point once per edit. Keep the compiled unit, callbacks and VM-owned values on a dedicated worker. Exchange owned data with the daemon through a bounded channel. Keep the worker independent of the daemon crate and avoid holding SQLite or session locks across calls.
- Exercise a syntax error, invalid registration, a throwing callback, an infinite loop and a very large input. Enforce an instruction budget during setup and callbacks, plus input, queue and result limits. Measure cold build cost, daemon size, startup overhead and save-to-ready latency before expanding the API. A thread cannot contain a process-wide memory failure. Evaluate a subprocess before accepting untrusted code.
- **Done when** a fixture changes a command's result in one running process. A broken edit preserves the old result and a looping callback can be stopped. Compile the example against the actual bindings as they land.

### 1a. Prove the native desktop against main

Run `./scripts/saturn-rune.sh --sample`. Compare the split conversation and editor against the previous desktop in [packages/desktop](../packages/desktop/src/App.tsx). The sample uses in-memory session records and normal native widgets. Open **Settings → Layout** to try [the alternative layout](../prototypes/rune/examples/right.rn), preview it and save it.

- The [window test](../prototypes/rune/bench/workspace.py) checks element geometry and captures a running Linux window. Supply the original screenshot with `--reference` for a region-by-region comparison. Check layout swaps, invalid scripts, keyboard focus, a preserved draft and split resizing in one process. Rasterization differences count toward the pixel error.
- The [plugin test](../prototypes/rune/bench/plugins.py) mounts the bundled status bar, inspects source, changes a local plugin, recovers from syntax errors and checks approval after a version change. It also exercises read-only bar previews, layout restoration, undo and concurrent file edits.
- The [socket test](../prototypes/rune/bench/live.py) checks event order, two machines with identical project and session IDs, local-only commands, disconnection, command revisions and explicit retry after an uncertain send.
- The [daemon test](../prototypes/rune/bench/daemon.py) opens an isolated real shell. It switches layout in the middle of a shell command and an unsaved file edit. It verifies PTY input, editing and saving, command reload, shared preferences and continued shell execution after closing the desktop.
- Continue measuring startup, memory, frame time under streaming, input latency and reload time. Exercise keyboard navigation and accessibility separately. Track workflows, plugins, layouts, alternate themes and platform services against the feature inventory. A screenshot comparison covers the state it depicts.

### 2. Load personal config and recover from failed edits

- Let `saturn-daemon/src/core.rs` own the worker lifetime. Start with explicit machine-local enablement of personal scripts in `config.toml` under `[rune]`. At distribution time the selected profile enables its bundled plugins independently of personal configuration. Provide `saturnd --no-rune` for recovery. The daemon must start with Rune disabled, missing, or broken. Keep enablement and code out of settings sync.
- Watch the config directory for `init.rn`, including editor saves that rename a temporary file. Coalesce bursts. Build a fresh registry, run `setup` with registration APIs only, validate it, then replace the entire generation atomically. Ignore obsolete builds. Never append callbacks on top of a previous setup.
- An invalid edit keeps the last good generation in memory and reports file, line, column and cause. On a clean start with bad code, expose diagnostics and no user commands. Confirmed deletion clears the user's registrations. A callback error fails only that invocation. Discard pending actions from obsolete generations. A test already started remains owned by Rust.
- Add owner-only `rune.status`, `rune.reload`, `rune.commands` and `rune.run` in the daemon handlers and the Rust protocol contract. Emit `rune.changed` with a revision when definitions or diagnostics change. Expose `saturn rune status|reload|list|run` in the CLI. Require an explicit session for session commands in the CLI.
- **Done when** two clients see the same registry, a reconnect fetches current state, and ten reloads leave one callback per registration. No endpoint accepts arbitrary source, script paths or code to evaluate.

### 3. Ship the first usable command and key binding

- Adapt `Store::runs` in `db.rs` to supply recent test summaries in the existing order, newest start first, up to 50. Exclude command lines, output and credentials. Bind the invocation to the initiating machine and session. A focus change during execution must never retarget an action.
- Let the handler return a small typed action such as a message or a request to run a named test. Rust validates the current session, caller rights and test name before using `Core::run_tests` in `ops.rs`. Return a clear error if the suite disappeared. Keep shell, arbitrary RPC, filesystem and network access out of the initial script API.
- In the Rune UI desktop, combine built-in and Rune commands through one Rust lookup by stable ID. Port the action IDs and behavior from `keys.ts` and inventory commands in `plugins.ts`. Feed the palette, key dispatch, help and settings from that lookup. Keep UI actions local. Allow `saturn::map` to target a built-in ID such as `test.first` without a wrapper function.

- Only consume mapping suggestions from explicitly trusted local config. Remote command discovery cannot assign local shortcuts. Preserve explicit `keys.toml` choices including unbindings. A Rune mapping can replace the default for its own action. Reject conflicting shortcuts across actions and show the existing owner and source. Leave both commands discoverable. Keep reserved shortcuts and plain terminal input intact. Never rewrite a user's config on reload.
- Add **Edit Rune config**, **Reload Rune config**, **Rune diagnostics** and **Inspect shortcut** to the palette. Show the effective binding, its origin and any override. Open the source in the configured editor when local. Treat a daemon without Rune support as a normal older peer.
- **Done when** the user can change the test selection rule, save, and invoke it by key, palette or CLI without rebuilding, losing focus or restarting a session. Verify a missing session, no match, a removed test and two machines with identical session IDs. Initially enable desktop execution only for sessions owned by the primary daemon.

### 4. Add one event that works with the window closed

- In the completion path of `Core::run_tests`, enqueue a small `test.finished` event after saving a terminal result. The existing `test.changed` also carries progress. Filter running updates and deduplicate by run ID at the source. Keep WebSocket broadcasts independent of scripts.
- Allow a message from this hook and record it in a bounded `Rune messages` history on the daemon. A reconnect can read the history without triggering the hook again. Keep command-only effects such as running a test unavailable to this hook to prevent a retry loop.
- **Done when** a failing suite produces one message with zero, one or two desktops attached. A slow or broken hook cannot delay storing results, PTY output or other RPC calls. Report any dropped events when the queue fills.

### 5. Make actions, options and modes programmable

- Provide `saturn::opt` for declared, typed settings. Describe the default, allowed values, source and scope of each option. Resolve per-pane or per-session overrides before user and distribution defaults. Keep machine trust and access grants outside these options.
- Support explicit local modules under `rune/` for keymaps, test workflows and events. Watch imported files and reload them as one generation. Resolve imports only inside the approved config tree. Keep repository scripts, downloaded plugins and synced files outside automatic execution.
- Expose a typed way to compose registered actions from Rune. Start with reading a session summary, selecting a test, and opening the results pane in the invoking window. Keep UI-only actions unavailable in unattended hooks and report unsupported contexts clearly. Guard against recursive calls.
- Add optional leader sequences such as `<leader>tr`, scoped to the workspace or a focused pane. Show the possible continuations with their descriptions. Escape cancels. Reuse the desktop's existing prefix and window controls where available. Never capture ordinary typing in a terminal, editor or composer by default.
- Publish searchable help for each action, event payload and permission with runnable examples. Add a check command that validates config without activating it. Document API versions and deprecations before supporting reusable third-party modules.
- Move one bundled workflow onto the public API, starting with the selection rule behind `test.first`. Ship it as a readable, replaceable default with existing behavior preserved when Rune is disabled. Compare both paths in tests. Then consider notification filters, session naming and settle suggestions based on real usage.

### 5a. Build Saturn's own programmable graphical editor

- Aim for the composability of [Neovim editing](https://neovim.io/doc/user/motion/) and the discoverability of the [VS Code workbench](https://code.visualstudio.com/docs/editing/getting-started/userinterface). Provide a polished default with file navigation, tabs, resizable groups, inline diagnostics, completion, search and a command palette. Offer conventional and modal input over the same editor commands. Neither profile needs an external editor process. Existing Neovim plugins are outside the compatibility target.
- Keep document revisions, selections, undo branches and atomic edits in Rust. Reuse tested text and parsing libraries. Two views of one buffer share changes and have independent scroll and cursor state. Test Unicode, IME input, large files, external changes and unsaved recovery. Add syntax trees, language servers, references, rename and code actions.
- Expose ranges, anchored decorations, edit transactions, buffer events, commands, modes, motions, text objects and operators to Rune. Test counts, registers, macros, repeat and undo together. A user-defined text object must work with existing operators. Keep native typing responsive when a script stalls.
- **Done when** a script defines a SQL statement text object that works with select, delete and yank. A database plugin can run that range from an unsaved buffer against an explicitly chosen development database. A toolbar button and a shortcut invoke the same command. Show a schema tree and a virtualized result grid with cancellation. Reload the layout without losing edits or rerunning the query. Access to an external database requires a separate connection grant.

### 5b. Give plugins their own SQL databases

A user can disable Tasks completely and write a planner in Rune with no dependency on board records, Markdown, task IDs or Saturn's workflow states. Ship the same storage API to bundled and user plugins. The current Rune lab has no database binding.

- **Ownership** — Grant `storage.sqlite` to an installed plugin. The host resolves a logical name to a persistent SQLite file scoped to the installation identity, machine and selected workspace. Keep it outside the plugin code directory and separate from Saturn's private database. Use the owning daemon for shared project data and the local client for device-only data. Reloads and upgrades retain data. A different package cannot inherit it by claiming the same name.
- **SQL** — Let the author supply SQL migrations and execute parameterized queries, writes and transactions through an asynchronous Rune API. Support tables, foreign keys, indexes, views, triggers and schema changes. Enable foreign keys for each connection. Return typed rows and errors. The host supplies the database handle. All business rules, queries and schema versions belong to the plugin.
- **Schema** — Declare logical databases, scopes and ordered SQL migration files in the manifest. Apply schema changes only through migrations. Keep ordinary queries and writes separate from schema control. Record applied versions and checksums in a host-protected ledger in each database. Never run migrations on view mount or ordinary script reload. Two plugins can both create a table named `items` without coordination.
- **Isolation** — Never give scripts raw paths or credentials for Saturn's internal store. Restrict SQLite file operations through the host, including attached databases and `VACUUM INTO`. Disable extension loading and unsafe host functions. Bound disk use, query time, locks and result sizes. Test attempts to escape through SQL and other host APIs before accepting untrusted plugins. A storage grant alone gives no shell, arbitrary file, network, agent or other plugin access.

For example, a plugin called Cycle Planner could ship this first migration. The author chooses these tables and their meaning.

```sql
CREATE TABLE cycles (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);
CREATE TABLE cards (
    id INTEGER PRIMARY KEY,
    cycle_id INTEGER NOT NULL REFERENCES cycles(id),
    title TEXT NOT NULL,
    position INTEGER NOT NULL
);
CREATE INDEX cards_in_cycle ON cards(cycle_id, position);
```

Its Rune module renders a timeline, inserts cards with bound values and moves them in transactions. An optional command can submit a selected card to an agent through the public orchestration API after authorization. The daemon snapshots the input and returns a run ID. The plugin may store that ID in its own schema. No board entry is created. The run survives the plugin being disabled.

**Done when** a user installs Cycle Planner with Tasks disabled, creates two cycles, moves a card, reloads the UI and restarts Saturn. The same records return. Add a column in a second migration without rebuilding Rust. Verify a broken third migration leaves the data readable, another plugin cannot read the database, and a pending agent approval remains reachable with both plugins disabled.

### 5c. Manage plugin data across installation, replacement and removal

Saturn manages whole databases. The plugin defines the tables inside them. Keep a host-owned storage catalog with an opaque store ID, verified package identity, machine, workspace, logical database name and lifecycle state. Show active and retained stores in **Settings → Plugins → Storage**, including schema version, disk usage, backups and last use. The catalog stays available even if a package is missing or broken.

| User action | Host behavior |
| --- | --- |
| Skip a bundled plugin | Keep it inactive across restarts and Saturn upgrades. Create no database, tables, jobs or registrations. |
| Enable for the first time | Resolve grants, create the private store and apply migrations before exposing commands. Report a failed installation without activating a partial schema. |
| Upgrade | Quiesce writes and lock the store on its owning machine. Verify migration history, take a [consistent SQLite backup](https://www.sqlite.org/backup.html), then commit pending migrations and ledger entries in one transaction. Revert on error. Keep the prior package with its compatible database. |
| Disable | Remove views, hooks, scheduled triggers, tools and instructions. Revoke handles and close connections. Retain all data. Already dispatched agent runs remain under daemon control. |
| Switch plugins | Start with a separate store. Offer a previewed transfer only when the plugins support a common versioned export format. Show skipped fields and conflicts. Import transactionally and verify counts before switching. A failed transfer leaves the source usable. |
| Uninstall | Remove registrations, grants and installed code where removable. Default to keeping data. Offer export or explicit deletion. Reconnect retained data only to the same verified package with compatible migrations and renewed permissions. |
| Delete plugin data | Show the exact machine, workspace, stores, backups and bytes affected. After confirmation remove only the selected managed data. Keep unrelated workspaces, user files, exports, other plugins and daemon history intact. |

Implement cleanup in the host so a missing plugin or a broken uninstall script cannot prevent it. Stop new access and wait for handles to close. Respect [SQLite WAL state](https://www.sqlite.org/wal.html#the_wal_file) and delete only catalog-owned store directories, never paths supplied by a script. Record pending deletion before filesystem changes and retry safely after interruption. Treat offline storage as pending until its owner confirms removal. No table-name matching, automatic data expiry or plugin-supplied cleanup SQL against the core database.

A switch can always start empty. Returning to the previous plugin reopens its retained data. Later changes in the replacement stay separate unless the user initiates another transfer. A storage backup restores one plugin's schema and data. A portable export transfers records between compatible plugins.

### 5d. Make Saturn's MCP behavior programmable

Today `crates/saturn-cli/src/mcp.rs` builds instructions, lists tools, dispatches calls and formats results in Rust. Keep `saturn mcp` as a small stdio adapter for JSON-RPC, protocol negotiation, request IDs, concurrency and cancellation. Move the choices about what an agent sees and what its calls do into a public plugin API on the owning daemon. This works headlessly. The scope is Saturn's MCP endpoint. An agent's own built-in tools and independently connected servers remain under that client's control.

**Profiles.** Allow an empty profile, the bundled profile or a user-defined composition per project, agent role and session. A user can remove every default tool and all default server instructions while retaining the daemon's orchestration API. Resolve the profile against the authenticated session. Show the effective instructions, tools, providers, hook order and grants in an inspector, with a way to restore defaults. A repository cannot activate a profile by itself.

| Public extension point | What a plugin can do |
| --- | --- |
| Publish | Define [tools, resources and prompt templates](https://modelcontextprotocol.io/specification/2025-06-18/server), server instructions, schemas and handlers. Reuse an existing named action or implement a new workflow in Rune. |
| Select | Hide, rename, describe or replace tools for selected roles. Use the same resolved catalog for discovery and dispatch. Reject direct calls to hidden tools. |
| Wrap | Inspect or change arguments, reject a call, request approval, route it to a different authorized provider or invoke the next handler once. Transform results, filter fields and add links to artifacts. |
| Replace | Take over a public tool name such as `delegate` with an explicitly selected implementation. Allow a complete replacement set without loading the default providers. Keep an individual plugin's registrations private to its namespace until the profile publishes them. |

**Example.** A user replaces `delegate` for their implementation agent. A Rune handler chooses an available worker based on the language and requests an isolated worktree. A second plugin shortens the response to a run ID and a link. A reviewer sees only `read_patch` and `report_finding`. The user can instead publish a single `review_change` tool that composes several daemon actions without exposing the underlying delegation tools to that agent.

**Execution rules**

- Let users explicitly choose who may intercept each tool's arguments or results and in which order. Reject competing replacements and cycles at registration. An interceptor cannot grant itself access by picking a familiar tool name. Keep the caller, plugin and session identities attached to every action. Enforce grants and any required approval on the final action and arguments after routing. A changed target needs a new decision. Keep authorization, actual execution status and audit records independent of formatted results.
- Pin one validated handler chain per call. Enforce cancellation, timeouts and recursion limits. A failed hook reports a tool error. Never silently bypass it or retry an already submitted operation. Disable blocks new calls immediately and revokes further privileged actions from old handlers. Recover an already dispatched run by ID.
- Swap valid profiles atomically. Follow the negotiated [MCP lifecycle](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle) and send [tool list change notifications](https://modelcontextprotocol.io/specification/2025-06-18/server/tools#list-changed-notification) where supported. Require fresh discovery before dispatching a reused name to a different provider on an existing connection. Show when clients need to reconnect for cached catalogs, changed initialization instructions or new capabilities. Never restart a running agent on save.
- Move the default instructions, Wiki contributions, Tasks tools and delegation wrappers into packages using the same API. A user can keep the worker runtime and replace every MCP-facing choice. Changes to MCP visibility apply to MCP calls. Service-wide restrictions belong in daemon authorization across all clients.

**Done when** two roles in the same project see different tool sets with the desktop closed. Replace `delegate` from Rune, wrap its result and reload during a long call. Verify one worker, correct approval arguments, no stale dispatch and no effect on the other role. Exercise a broken hook, duplicate provider, empty profile, disabled Tasks and a client that caches tools.

### 5e. Extend the bundled orchestration workflow

The standard distribution includes a working orchestration plugin. It defines workflow steps, ordering, worker selection and defaults through the same public SDK available to other authors. Rust executes validated plans and owns process lifetimes, permissions, approvals and recovery. The plugin works headlessly with Tasks disabled. The desktop, CLI and MCP can all start the same workflow by ID. An MCP wrapper only affects calls through that endpoint.

For example, consider a bundled workflow that implements a change, runs tests and then requests a review. A team wants the review first and a lint check before tests. Its entire customization could be the following separate plugin, assuming a named lint action is available.

```rust
// Proposed Rune API. Register changes without starting any work.
pub fn setup() {
    let flow = workflows::extend("saturn.implement");
    flow.move_before("review", "test");
    flow.insert_before("test", "team.lint", "checks.lint");
}
```

The example resolves to implement → review → lint → test. Disabling the extension restores the current bundled order. The team owns two edits and never copies the bundled workflow. These steps illustrate a configurable order. A review that requires a test report would have a real dependency and could only run after that report exists.

- **Publish extension points.** Give workflows and steps stable IDs, typed inputs and outputs, and documented dependencies. Separate default ordering from required dependencies. Support inserting before or after a step, moving it, configuring its options, replacing its handler and disabling optional steps. Apply the same operations to third-party workflows.
- **Compose before execution.** Apply declared changes to a fresh copy of the selected workflow in deterministic plugin order. Resolve IDs rather than array indexes. Reject missing actions, duplicate IDs, incompatible replacements, cycles and unsatisfied dependencies. Show the effective order, what changed, which plugin and source line caused it, and how to undo it. A plugin cannot move or remove daemon permission checks.
- **Keep updates independent.** Save only the extension's declarations. Reapply them to each new compatible base version. Preview the result before upgrading. On a missing anchor or conflict, point to the affected edit and retain the last valid combination. If none exists, explain the conflict before running the affected workflow. Never silently drop a custom check.
- **Reload safely.** Save a script to update future runs without a Rust build, daemon restart or application update. Pin each started run to its resolved steps, handler versions and inputs. Continue enforcing current permissions. Reloading a plugin never repeats a dispatched step.

**Done when** a clean install completes a run without a user script. Add the example extension while that run is active. The next run uses the changed order from any entry point. Upgrade the bundled plugin with an unrelated improvement and verify that both edits and the improvement survive. Test a conflicting upgrade, then disable the extension and recover the latest valid bundled defaults. Keep the original run intact throughout.

### 5f. Add agent providers without a Saturn fork

Keep three paths available. A new model on a known service uses the account's live catalog or an explicit model ID. An ordinary terminal command or ACP agent uses [agent configuration](agents.md). A new protocol uses a versioned provider package that translates between a CLI's messages and Saturn's chat events. Installing the package requires no changes to Saturn's source, no Rust build and no changes to the project.

- Let a package declare a program, fixed arguments, supported capabilities and a Rune entry point. Register it through the same review, grant, version pinning, disable and rollback flow as other packages. Show the program and the warning about native execution at review time. An agent process has the user's system privileges. Never run a new binary on package discovery, because a project requested it or through a shell assembled from a prompt.
- Saturn owns process lifetime, session identity, the timeline, pending approvals, model selection, recovery and access to authenticated MCP tools. Limit message size, request lifetime and per-event Rune execution. Reject unsupported modes before a turn, close pending approvals on disconnect and never replay a prompt after an ambiguous failure. A provider update affects future connections. A running connection finishes with its original adapter.
- Use capabilities to present model choices, effort, images, approvals, cancellation, steering, resumption, MCP and usage. Publish diagnostics and a reusable offline contract test for third-party authors. A broken or missing provider must leave the other agents usable. Keep provider-specific payloads and special cases out of the daemon, clients and public chat schema.
- Ship Mistral Vibe as the first separate adapter to the [Vibe app server](https://github.com/mistralai/mistral-vibe/blob/main/docs/reference/app-server-protocol.md). Keep the existing ACP option and its session references available. Use Vibe's own login and workspace trust. Read the models offered by the installed Vibe and allow DeepSeek through that subscription when the catalog offers it. Preserve the selected alias, reject an unavailable choice and never switch silently to a metered API key or another model. Keep account limits distinct from per-turn token counts.
- Test a second, independently installed protocol with the same public interface. Cover review, model discovery, streaming, approval and denial, interrupted turns, invalid replies, restart with history, update during a turn, removal and reinstallation. Verify the Vibe adapter against the released app server in an isolated home and a local test endpoint, then distinguish a real account smoke test from that offline proof.

**Implementation.** Follow [the install and authoring guide](rune-providers.md) to enable `mistral-vibe` or create a new provider from `saturn package new my.echo provider`. The [Vibe adapter](../packages/rune/mistral-vibe/vibe.rn) uses the models and reasoning levels returned by the account. DeepSeek is selectable when Vibe returns an eligible alias. Check setup runs without starting the provider. Refresh models explicitly contacts enabled programs. A rejected login, an API-only account or a missing selected alias blocks a new turn.

**Done when** a contributor can install a new non-ACP model provider, choose it in a normal thread and delegate to it headlessly on an unchanged Saturn build. A Vibe subscriber can use an available model in a chat, reopen that session, and return to ACP without losing either history. Disabling the adapter blocks new starts and leaves running work and saved messages intact.

### 6. Turn the layout experiment into a desktop API

Keep one config directory with two explicit entry points. A local desktop can connect to several daemons, each with its own automation. A headless daemon never loads a window layout.

```text
~/.config/saturn/
  init.rn              Commands and automation on this machine
  ui.rn                Local layout, theme, input modes and view events
  rune/                Imported helpers and personal workflows
  extensions/          Trusted Rune modules and native providers
  profiles/            Selected distributions and version locks
```

- Give each desktop window a local UI context. Reuse the loader, diagnostics and atomic reload from step 2. Apply local mappings even when the selected daemon has Rune disabled. Route actions via a captured machine, session, window and pane identity. Daemon actions run only on the owning machine. Keep UI events such as focus changes local.
- Expand the view tree with splits, stacks, tabs, overlays, menus, lists, text, buttons, inputs and status items. Support stable IDs, sizing, visibility, accessible names, keyboard focus order, selected state and named actions. Add theme tokens for colors, fonts, icons, spacing, borders and terminal palettes. Convert bundled CSS themes to documented token sets.
- Expose read-only selectors for projects, sessions, branches, agent/model, usage, pending approvals and test summaries. Subscribe only to what a view reads. Coalesce changes. Render PTY bytes, chat deltas, cursor movement and keystrokes inside native widgets. Keep per-frame work out of Rune.
- Validate a candidate tree before mounting it. Reject duplicate IDs, unknown required slots, recursive trees and actions outside the declared scope. Report unsupported optional widgets and use their fallbacks. Diff by identity and preserve live terminal attachment, open files, unsaved edits, chat drafts, scroll, selection and focus. Dispose removed subscriptions exactly once.
- Store user-adjusted pane ratios, tab order and focus separately from script defaults, keyed by profile, machine, session and window. Provide a reset command. Port the newer pane layout and workspace store behavior to Rust. Import existing saved layouts once and preserve the original for rollback.
- **Done when** a layout edit swaps two panes, changes fonts and replaces the status line during a running test. A broken edit keeps the prior UI usable. A second window keeps its own focus and draft.

### 7. Make every ordinary UI surface replaceable

- Extract the fixed component choices from the desktop shell in stages. Start with sidebar, status line and tabs. Then expose title bar, navigation, palette, inspector, menus, notifications and settings. Follow with chat messages, tool calls, composer, terminal, editor, split panes and the root layout. Track each surface in a public catalog with its ID, state, actions, default provider, fallback and supported renderers.
- Let a Rune module define a component from primitives, supply a replacement for a slot, wrap its default, or disable an optional surface. Keep at least one valid root. Provide an inspector that identifies the active provider, file and line, bindings, data dependencies and reasons for any fallback.
- Map existing JavaScript slots, views, effects and pane factories to Rune APIs or native providers. Publish a migration guide and port bundled examples. JS extensions and CSS selectors cannot run unchanged in a native Rune UI window. Report unsupported extensions before switching and preserve original files for rollback. Native plugins require explicit trust and have the privileges of the process.

- Keep a host-owned recovery path outside the customizable root. Provide a clean launch option that skips third-party code and custom layouts, a bundled fallback view and a way to restore defaults. Hiding an approval leaves it pending. The daemon checks the caller and approval ID on every response.
- **Done when** an example profile replaces the root, sidebar, message view and composer, removes the inspector and adds a custom panel using public APIs. Disable it during a conversation and recover the original workspace without losing the draft, sending a message or stopping the agent.

### 8. Ship the standard experience as a distribution

- Enable the orchestration package from step 5e in the standard profile. Allow a user to inspect, extend, disable or replace it. Preserve that choice across updates. Basic CLI agent control and recovery remain available without plugins.
- Offer Tasks with the default distribution and allow opting out before first activation or later. Package its views, commands, workflow rules, data model, migrations, tool descriptions and agent instructions together. Apply the same rule to Forge, Wiki, Browser and Services. The base shell and agent controls work with all optional plugins disabled.
- Replace the fixed board handlers in `saturn-daemon/src/handlers.rs` and the static board tools and instructions in `saturn-cli/src/mcp.rs` with public plugin registration and discovery. Keep delegation independent. Expose optional operations to clients through the same permission-checked registry. Use the MCP profiles and reload rules in step 5d. Legacy `board.*` names can be offered through public alias registration with explicit conflict resolution. No reserved Tasks implementation in the daemon.
- Let Tasks maintain existing Markdown projects through the same user-granted document API available to any plugin. Treat those files as user documents, outside managed database cleanup. Any SQLite indexes or new stores go through steps 5b–5c. Keep one authoritative source per project and offer explicit migration with a preview before changing it.
- Define a manifest with stable IDs, API version ranges, supported renderers, entry points, dependencies, requested permissions and fallback providers. Apply bundled defaults, then the selected distribution, then user overrides. Preserve explicit key choices from step 3. Require explicit replacement by ID and diagnose competing providers.
- Support local installation, inspection, enable/disable, pinning, update previews and rollback. Validate dependencies and lock exact versions before activation. Keep local edits separate from installed files. Require consent before running new executable code or expanding privileges. A desktop profile cannot silently activate daemon automation. Never load code just because a repository, synchronized folder or Hub supplied it.
- Publish two examples, the full Saturn desktop and a keyboard-first minimal profile. Provide a starter directory, API reference, compatibility tests and migration notes. Check that the bundled setup uses the same documented extension points available to users.
- **Done when** the standard profile passes the feature inventory on clean installs and upgrades. A user can select the minimal profile explicitly, override one command and one component, upgrade, and roll back with no changes to the daemon binary, active sessions or personal files.

### 8a. Preserve Spaces as part of the Tasks experience

Use [Spaces at the migration baseline](https://github.com/solidt-io/Saturn/blob/561115a/docs/spaces.md) as the reference for Tasks. Ship the integration in the standard profile. An existing user keeps the same private and team entry points without configuring a new plugin or moving their data.

- Keep local Markdown boards and private project documents separate from shared issues and team pages. Preserve links in both directions, nesting, search, Markdown import and export, revision history, restore as draft and conflict handling.
- Let a plugin change a board view or add a document action using public extension points. A replacement planner can reuse the same authorized document and issue APIs. Scope references to their source and workspace so identical private and shared IDs cannot collide.
- Keep the standalone server usable without Saturn or an agent runtime. Preserve Hub compatibility, membership, the browser client and the separate Spaces desktop app. A member key grants no access to machine operations. Removing a local plugin must never purge team records or delete existing private documents.
- **Done when** two members can work across Saturn and standalone Spaces, recover a conflicting edit and reopen a task from a linked page. Replace the Tasks view, then disable and restore the integration. Verify links, permissions, history and private data remain intact. Reuse the Spaces end-to-end and Hub tests.

### 9. Support a whole new client over the public protocol

- Publish the protocol fixtures from step 0, versioning policy, compatibility matrix and a minimal reference client. Document authentication, capability discovery, session snapshots, subscriptions, chat streaming, approvals, PTY attachment, resize, detachment, reconnection and errors. Keep platform services such as clipboard and capture in a separate optional host interface.
- Build the reference client using only documented RPC and public types. Connect directly to saturnd without importing Solid state, desktop widgets or the desktop IPC bridge. Document how independent clients connect after the web host is retired. Treat any replacement with host access as trusted code.
- **Done when** a session started from the CLI can be opened in the standard UI, continued in the reference client and reattached from the original client with the same conversation and process. A restricted client remains restricted. Test older peers, direct and Hub routing, a disconnect during a pending approval and two machines with identical local session IDs.

## Mobile migration alongside desktop work

### M1. Share a Rust client and prove one mobile chat

- Extract a portable `saturn-client` from the existing CLI transport and protocol types. Keep daemon-only dependencies, PTYs and desktop UI out of mobile builds. Port the TypeScript client's event handling, reconnect, direct and Hub routing, chat state and pending approvals. Replay the same recorded fixtures on desktop and mobile.
- Start on Android with a pinned Anomaly Rune UI revision, then verify the same flow on iOS before adopting it. Build a session list, streaming Markdown chat, multiline composer and approval card. Render a phone navigation stack and a tablet split view from the same state. Test touch, Danish keyboard input, focus, selection, screen readers, rotation, memory and resume on real devices.
- Start with bundled layouts and a typed, data-only view model. Keep personal background workflows on saturnd. Mobile can invoke allowed named actions. Do not fetch and execute scripts from a server. Evaluate packaged Rune scripts separately after testing the mobile builds. Desktop hot reload remains independent of that decision.
- If the pre-release renderer fails these tests, use Jetpack Compose and SwiftUI over the same Rust client through [UniFFI](https://mozilla.github.io/uniffi-rs/latest/). If the mobile proof succeeds, reuse native Rune UI components and adapt their layout and input to touch.

### M2. Preserve mobile workflows and upgrade existing installs

- Port QR pairing, secure token storage, machine switching, drafts, attachments, dictation, voice playback, tablet design review, deep links, push notifications and updates. Test Android direct notifications and UnifiedPush, plus APNs on a signed iOS build. Use platform integration code where needed. Keep app identifiers and signing continuity and test upgrades from the existing app with real stored data.
- **Done when** an existing user can upgrade, reconnect to the same machines, open a notification, answer a pending approval once and resume a draft after offline use. Verify rollback and credential recovery without exposing tokens. Keep Expo available until the replacement passes independently on each platform.

### 10. Retire TypeScript and the old clients

- Require a passing [feature inventory](#feature-coverage-required-for-migration) for each affected platform before retiring its previous client.
- Keep the standalone Spaces web and desktop builds available until their replacements pass step 8a. Include the embedded web client and its release packaging in the TypeScript migration.
- Move the shared protocol contract, formatting and parsing helpers into Rust. Port daemon integration tests, desktop end-to-end coverage, mobile tests, benchmarks and fixtures before removing their TypeScript versions. Compare behavior with the old clients during migration.
- Switch CLI launchers, installers, Nix packaging, CI, signing and release scripts to the native builds. Remove the Solid web shell, Expo packages, TypeScript protocol package, obsolete build scripts and unused Bun, Vite and Node dependencies after the corresponding replacements pass. Retain a documented rollback release.
- **Done when** no tracked TypeScript or TSX source remains, and clean CI builds, tests and packages Saturn for desktop, Android and iOS without TypeScript or a JavaScript bundle. Browsing web content and launching external CLI agents remain separate from Saturn's own UI dependencies.

## Release checks

Use isolated `SATURN_HOME` directories. Keep existing suites as regression checks during migration. Run headless Rust checks at every milestone. Run Rune UI interaction tests and signed mobile upgrade tests.

| Scenario | Required outcome |
| --- | --- |
| Start with missing config, broken config or scripting disabled | CLI agents, approvals, history and session control still work. |
| Save ten times while streaming and then introduce a syntax error | One active registration, a usable last good view, and a diagnostic tied to the source. |
| Close all windows, finish a test and reconnect twice | One completion handler invocation and no repeated effects. |
| Replace the layout during PTY input or while editing a draft | Input stays with the intended pane. No duplicated writes, lost text or restarted process. |
| Change a Rune UI layout and open the same chat on a phone | Both use the same session and approval state. Each keeps its own layout and draft. |
| Install Tasks under a fresh identity from outside the distribution with only the published SDK | The same granted capabilities support editing, persistence, agent handoff and review. Denying a grant has the same effect for both packages. |
| Start without Tasks and update Saturn | No board tables, tools, instructions or background work appear. Agent delegation and approvals still work. |
| Switch between plugins using identical table names, then uninstall one | Restoring the first recovers its data. A failed import preserves the source. Purging one workspace leaves the other plugin, other workspaces and Markdown files intact. |
| Extend the default workflow, upgrade it and remove the extension | Compatible upstream changes and local edits coexist. An incompatible edit is diagnosed. Removing the extension restores current defaults for new runs. |
| Replace the entire MCP profile during a running delegation | The original job runs once. A hidden tool cannot be called by name. Changed instructions take effect on the next initialization. |
| Add a new CLI protocol on an unchanged build | Review the executable and grants. Use the same package in a normal thread and a headless task. Check unsupported modes, approval ownership, interruption, upgrades, disablement and history after restart. |
| Use Vibe with a subscription catalog | Display only available models and their supported choices. Verify the selected alias and account before sending. Exercise a missing DeepSeek alias, an API-only account, steering, MCP, resume and switching back to ACP. |
| Interrupt a migration or data deletion and restart | Recover a consistent schema or resume the confirmed cleanup even with the package absent. |
| Roll back a broken distribution or start in recovery mode | Built-in controls remain reachable without running the broken code. |

Design references include [Neovim's guide to mappings, autocommands and commands](https://neovim.io/doc/user/lua-guide/), [Rune's hot reload example](https://rune-rs.github.io/book/hot_reloading.html) and the [Rune embedding API](https://docs.rs/rune/latest/rune/).
