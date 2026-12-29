# Saturn migration inventory

The [workflow matrix](../tests/parity/workflows.tsv) records an entry point, persisted state, provider, public extension or protocol surface, evidence file, default availability and remaining work for each workflow. Check a platform before changing its distribution. Keep the existing application and its recovery path available while any of its workflows still require evidence.

## Reference versions

The desktop from `a07fc7fc23ba6443ad72375b64939f5ddfc3a849` on main is the visual reference. The earlier checkout at `c254a5352436d992929c6f2488347413e0f0430b` is a second source of compatibility requirements. The [frozen fixture](../tests/parity/baseline.json) contains the main inventory and both directions of the comparison. Refresh it from those immutable commits only when correcting extraction. Record newly shipped features separately to avoid silently moving the visual target.

Main adds the current pane and window controls, the Hub authorization paths, Spaces, the plugin pane API and several mobile workflows. The earlier checkout has a different default for `view.usage` and different help text for Escape. The native defaults follow main with Ctrl+Alt+U for Usage and Escape for dismiss or return. A personal keymap can override Usage.

| Surface on main | Recorded entries | Where to test |
| --- | ---: | --- |
| Public methods and events | 193 and 31 | [Rust client](rune-client.md), [wire examples](../crates/saturn-client/fixtures/protocol-v1.json), [headless harness](../crates/saturn-daemon/tests/client.rs) |
| Commands and printed CLI forms | 19 and 23 | [CLI](../crates/saturn-cli/src/cli.rs), [launcher](../crates/saturn-cli/tests/desktop.rs) |
| MCP tools | 32 | [Published package declarations](../packages/rune), [MCP access](rune-mcp.md) |
| Global command IDs | 52 | [Palette and binding coverage](../prototypes/rune/src/view/palette/coverage.rs), [live keyboard tests](../prototypes/rune/bench/commands.py) |
| Plain window controls, prefix entries and reserved key families | 31, 12 and 2 | [Window controls](../prototypes/rune/src/commands/modes.rs), [real PTYs](../prototypes/rune/bench/windows.py) |
| Custom key actions and named views | 5 and 8 | [Dispatch](../prototypes/rune/src/commands/invoke.rs), [shortcuts](../prototypes/rune/src/settings/shortcuts.rs) |
| Desktop components, settings panels and configuration fields | 78, 12 and 38 | [Window geometry](../prototypes/rune/bench/workspace.py), [settings](../prototypes/rune/src/settings.rs), [configuration](../crates/saturn-base/src/config.rs) |
| Mobile routes | 16 | [Native mobile](rune-mobile.md), [daemon and widget integration](../clients/mobile/src/tests/daemon.rs) |
| Extension API members, slots, layout properties and bundled CSS themes | 13, 4, 3 and 2 | [Compatibility notes](rune-plugins.md), [component catalog](../crates/saturn-rune/src/ui/components.rs) |
| Protocol helper files, native hosts, delivery files and test entry points | 10, 15, 19 and 21 | [Compatibility workflow](../.github/workflows/ci.yml), [native workflow](../.github/workflows/native.yml), [Spaces workflow](../.github/workflows/spaces.yml) |

`tests/parity/audit.py --json` expands every recorded entry to a workflow under `owners`. A CLI form follows its command, an RPC method follows its family, and the fixed keys, prefix and plain window controls each have a single owner. Every action, event, plugin API member, configuration field, test entry point, native host and delivery file has its own checked assignment. Each workflow’s default is the original product expectation. The native launcher itself is opt-in.

## How to read the evidence

| State | Meaning |
| --- | --- |
| `legacy` | The established application or publishing route is still required. |
| `partial` | A replacement exists or is underway. Specific behavior still needs work or comparative tests. |
| `device` | The workflow requires platform, credential, installation or physical-device checks. A host test alone cannot complete it. |
| `tested` | A focused replacement test exercises a matching scenario. The last column still lists wider verification. |
| `verified` | All required parity, upgrade and rollback checks for that workflow passed on the relevant targets. Keep the evidence with the change. |

The default audit checks the reference, unique ownership, existence of evidence files, surviving entry points, default bindings, bundled MCP tool names and original daemon methods. It compares quoted method and event names in the clients to flag likely omissions for review. The package check reads [distribution.toml](../packages/rune/distribution.toml) and the entry files in each shipped manifest. Only the daemon selection can satisfy an MCP binding. A string match cannot establish that a button, condition, provider, or route works. The standalone palette tests resolve the original command IDs through the active bundled catalog, select each result, and check effective shortcut resolution and representative view transitions in memory. An open command can still require a connected provider, supported hardware or a permission grant.

Run these from the repository root with Python 3.11 or later.

```sh
python3 -B tests/parity/audit.py
python3 -B tests/parity/audit.py --json
python3 -B -m unittest discover tests/parity -p 'test_*.py'
python3 -B tests/parity/baseline.py
```

The last command needs both complete commits in the Git object store. The ordinary audit works in a shallow checkout using the frozen fixture. Use `--require-complete desktop`, `mobile`, `spaces`, `service`, `delivery` or `all` before retiring a client or service path. This check deliberately exits unsuccessfully while any relevant row remains below `verified`. Inventory checks in CI do not waive this release decision.

## Exercising the migration

Run the [headless harness](rune-client.md#regression-tests) first. It covers CLI-created worktrees, a fake local CLI, chat and PTY sessions, direct and Hub reconnection, pending approvals and delegation with broken, missing and disabled personal scripts. The daemon owns agent lifetime. Closing a view detaches the client. The [native daemon scenarios](rune-daemon-tests.md) cover the corresponding legacy daemon, Hub and orchestrator cases with isolated providers, local repositories and a test relay. A separate [process test](../prototypes/rune/bench/sessions.py) exercises explicit stop, restart, archive, reopening and selected line comments against a temporary daemon.

For interactive tests on Linux use a private X display, `xdotool`, Xvfb, the Python `websockets` package and a working graphics driver. The [native workflow](../.github/workflows/native.yml) records the current build commands. Each window helper creates its own authenticated X display and the live helper requires an explicit loopback endpoint. The plan-mode scenario uses the existing fake Claude adapter and requires Node or Bun during this migration.

```sh
cargo test --locked --manifest-path prototypes/rune/Cargo.toml --bin saturn-rune-demo
python3 -B scripts/package-native.py --debug
python3 -B prototypes/rune/bench/live.py
python3 -B prototypes/rune/bench/rail.py
python3 -B prototypes/rune/bench/palette.py
python3 -B prototypes/rune/bench/preferences.py
python3 -B prototypes/rune/bench/wiki.py
python3 -B prototypes/rune/bench/bots.py
python3 -B prototypes/rune/bench/usage.py --no-snapshots
python3 -B prototypes/rune/bench/environments.py
python3 -B prototypes/rune/bench/updates.py
python3 -B prototypes/rune/bench/sessions.py
python3 -B prototypes/rune/bench/plans.py --no-snapshots
python3 -B prototypes/rune/bench/rewind.py --no-snapshots
python3 -B prototypes/rune/bench/editor.py --no-snapshots
python3 -B prototypes/rune/bench/images.py --no-snapshots
python3 -B prototypes/rune/bench/compare.py
python3 -B prototypes/rune/bench/placement.py
python3 -B prototypes/rune/bench/prompts.py --no-snapshots
python3 -B prototypes/rune/bench/design.py --no-snapshots
python3 -B prototypes/rune/bench/markdown.py --no-snapshots
```

The [thread rail test](../prototypes/rune/bench/rail.py) launches a live native client against two loopback endpoints with identical project and session IDs. It exercises grouped selection, pins, snooze, approval wake-up, read markers, keyboard hints, transcript-only search, history, archived sessions, restored drafts and sharing a thread by drag or link. It checks both machines, confirms the exact source and recipient before sharing and excludes internal reasoning and previously attached context.

The [palette test](../prototypes/rune/bench/palette.py) starts an isolated daemon and two projects with different command and test lists. It checks that cancellation runs nothing, the selected action runs in the intended checkout and changing projects refreshes the available actions. The [environment suite](../prototypes/rune/bench/environments.py) uses two isolated daemons to check pairing, machine changes, sync, project removal, worktree cleanup and text or Git handoff.

The [visual comparison](../prototypes/rune/bench/workspace.py) accepts `--reference` for an existing main capture. `SATURN_BENCH_SKIP_SNAPSHOTS=1` skips optional captures for CI. A requested comparison always records pixels. Geometry assertions and a rendered sample exercise a particular screen. Compare additional states, font scaling, platform text rendering, focus, empty views, long lists and user layouts independently before claiming visual parity.

## Threads, windows and draft recovery

- Hold `Ctrl+Tab` over a single pane or another page to show up to ten recent threads in this window. A tap returns to the previous thread. Hold Shift to step backwards, release Ctrl to switch or press Escape to cancel. In a workspace with multiple panes, the shortcut moves between tabs. Search can reveal a hidden conversation or terminal in its owning workspace.
- Open **Project display** in the sidebar for standalone terminals and **Customize thread rows…**. Choose Detailed, Compact or T3 default. Drag fields between rows or select a field and use the arrow keys. The profile and window keep their own layout, groups, read markers, snoozes and pins.
- Named windows use `saturn desktop --rune --profile standard --window-id work`. A second window can use a different ID. Each live profile writes separate files under the state directory's `rune/workspaces` folder. `--bundled` and sample sessions keep this state in memory.
- A `.drafts.json` file stores unsent prompts, [quoted passages and their comments](rune-rendering.md#quote-a-reply) in **plain text**, with mode `0600`. Treat it as sensitive. New thread drafts also remember the agent, model, plan mode and whether context must be attached again. Each key incorporates endpoint, credential, machine, project or session identity, and creation time without storing the connection token. Rotating a machine credential can make a previous draft inaccessible.
- Recovery limits are 128 drafts, 512 KiB per prompt including quoted passages and comments, and 4 MiB total text and metadata. Emptying both the prompt and the citation list removes the saved entry. Files, approval rights, send queues and expanded context do not survive restart. Reattach any required material and send explicitly. This mechanism does not import classic WebView local storage.

## Comparing agents and models

In a new Git worktree chat, use **Compare** or type `/compare`. The current agent, model and effort become an additional target. Choose another combination and review all targets, permissions and charges before launching. The selected model goes first. Saturn starts the worktrees one at a time to avoid branch name collisions. Open any result from the list in the first chat.

The [comparison test](../prototypes/rune/bench/compare.py) exercises removal, duplicate prevention, cancellation, a missing base branch, two read-only plans and independent chats with files and images. It removes one provider during submission and changes the source file on disk. A retry sends the originally confirmed bytes to the outstanding model only. A second fixture drops a reply after receiving the request. Reconnecting never repeats it. Check the thread list before confirming a retry because the daemon may already have launched the agent. The [plan test](../prototypes/rune/bench/plans.py) covers individual plans and CLI previews.

## Automatic chat placement

Placement starts in **Manual** mode. In **Settings → Environments → Machines**, open a machine’s CPU button to opt it out of automatic chats, mark it as normally online or set chat, CPU and memory limits. In a new worktree chat, use the machine selector for **Automatic** or **Always on only**. Manual selection is always available. Comparisons, terminal sessions, current checkouts and side chats stay on their selected machine.

The [placement test](../prototypes/rune/bench/placement.py) runs two actual daemons and a pair of controlled socket endpoints. Saturn looks for the same project origins, a matching repo and branch, an installed compatible agent, sufficient resources and a free slot. It prefers lower relative occupancy, then lower CPU and memory pressure, then fewer recent assignments relative to the limit. The destination uses its own copy of the branch. Review the machine, checkout, model, permissions and files before sending. Saturn rechecks that destination on confirmation. Revocation, a changed provider or exhausted capacity stops submission. It never silently substitutes a new destination. A successful launch remembers the project mode in the saved window. A successful manual launch clears it.

## Existing settings, wiki and automation

- The [preferences test](../prototypes/rune/bench/preferences.py) opens an existing sparse `[app]` table, checks that startup leaves it intact, changes preferences, restores defaults and restarts the same named window. Unknown settings stay in the table. The user's most recent agent, model, effort and view are remembered separately for each authenticated machine in `.rail.json`. The test captures the audio stream with an isolated fake player. Real sound output still depends on the system audio configuration.
- Open **Settings → LLM Wiki** to review the folder, Git origin, sync schedule, CLI command, model, maintenance schedule and PR Auto before applying them. A blank origin keeps the existing one. **Disconnect origin** explicitly removes a reviewed Git remote with the updated daemon. It preserves local branches and refuses a changed URL or advanced Git configuration. The [wiki test](../prototypes/rune/bench/wiki.py) uses a local Git repository and a fixture CLI. No account is contacted.
- The [bot test](../prototypes/rune/bench/bots.py) starts two loopback daemons and exercises project selection, linked wiki memory, installed models, default and one-off tasks, schedule changes, history and cancellation. A sidebar pin opens the latest available thread. Its menu opens the bot's profile or unpins it. Saved pins contain names and IDs bound to a credential-specific machine identifier. No task, private note or token is stored in the pin.
- The [scheduler test](../crates/saturn-daemon/tests/native/automation.rs) exercises three real 30-second polling cycles and several process restarts. It advances only the persisted deadline of a stopped, temporary daemon. The test checks a disconnected Hub peer, missed and recovered memory, a simulated phone returning HTTP 410, a second phone still receiving completion, explicit disable and re-enable, local wiki sync and no duplicate scheduled launch. Run `cargo test --locked -p saturn-daemon --test native automation::` for this proof.
- The [usage test](../prototypes/rune/bench/usage.py) covers loading states, incomplete cost and pricing data, quota expiry, five timespans and per-machine selection. The [images](../prototypes/rune/bench/images.py), [design](../prototypes/rune/bench/design.py) and [Markdown](../prototypes/rune/bench/markdown.py) tests cover clipboard transfer recovery, large boards, concurrent edits, links and diagrams. Install Pillow and python-xlib for the image fixture, plus Node or Bun for the local CLI adapter.

## Existing extension compatibility

Keep both classic bundled themes and the [classic plugin API](../packages/desktop/src/plugins.ts) as compatibility fixtures. Installed JavaScript code runs only in the classic desktop. For each installed extension, inspect its existing behavior before enabling an equivalent package. Reuse an existing capability if it has the required access, otherwise record the missing primitive in the matrix.

| Classic API | Native migration surface | Remaining compatibility boundary |
| --- | --- | --- |
| `id`, `command`, `open` | Manifest identity, declared actions, public command IDs and navigation | Verify action visibility, unbinding and behavior with the provider disabled. |
| `state`, `on`, `effect` | Typed snapshots, subscriptions, Rune hooks and lifecycle | Check subscriptions stop on unload and duplicated events cannot replay a write. |
| `call` | Capability-scoped commands, public client methods and grants | Review permissions per action. A classic extension's owner access is never copied automatically. |
| `view`, `pane`, `slot` | Native panels, pane placements, component providers and bar contributions | Check `sidebar.top`, `sidebar.bottom`, `titlebar` and `statusbar` individually. |
| `layout` | Validated `ui.rn` trees and per-profile window state | Verify sidebar side or visibility, inspector side and tab position against the saved layout. |
| `toast`, `css` | Notifications, theme tokens and native widgets | Browser selectors, arbitrary JavaScript and DOM effects require a port. Test Nord and Paper in both appearances. |

See the [plugin guide](rune-plugins.md), [storage rules](rune-storage.md), [workflow hooks](rune-workflows.md) and [client contract](rune-client.md). A package manifest, a plugin state file and an imported saved preference are separate data. Keep existing installations intact during migration.

## Installation and rollback

Use `saturn desktop --rune --sample --bundled` to try the native client when installed. `saturn desktop --status` reports the selected preference and available binaries. `saturn desktop --set-default rune` opts into the native client for future `saturn desktop` calls. `--legacy` overrides one launch and `--set-default legacy` resets the saved selection. Use `--window-id work` with `--profile standard` or `minimal` to separate saved layouts and thread settings. The preference affects only the CLI launcher. It leaves service units, previous launchers and other clients alone. See the [archive instructions](../packaging/native/README.md) for private installation and rollback.

Nix exposes `saturn-headless`, `saturn-native` and `saturn-spaces-native` alongside the default distribution. `nix develop .#native` provides the native desktop development shell. `nix develop .#rune-android` provides the Android development shell. Keep existing launchers, TypeScript fixtures, Expo builds, release signing and update channels until the applicable gates pass. An unsigned test archive and a debug ARM64 APK provide no evidence for signed updates. Mobile release evidence still requires Android and iOS hardware, service credentials, signed in-place upgrades, offline resumption, rollback and accessibility tests. See [mobile](rune-mobile.md) and [Spaces](rune-spaces.md) for their platform-specific checks.
