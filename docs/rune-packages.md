# Build a Saturn package

A package is a folder of source files. A user can install the folder on a running Saturn without recompiling. A release contains the manifest, its declared entries and ordered migrations. Saturn stores a copy of the exact approved release. The source folder belongs to the author.

Start with these three choices.

| Goal | Start here | Who runs it |
| --- | --- | --- |
| Change your own layout, commands or keys | [Personal layout](rune-layout.md) and [commands](rune.md) | The window for `ui.rn` and the owning daemon for `init.rn` |
| Share a view, workflow, agent or editor extension | `saturn package new my.notes panel` or **Settings → Plugins → Local code → New Rune package** | Each approved entry's host |
| Build another client or draw a custom control | [Public Rust client and RPC](rune-client.md) | Your own app |

## Make a live panel

1. Start a [live window](../prototypes/rune/README.md) with a daemon from this checkout. Run `saturn package new my.notes panel` on the computer running the window. Open **Settings → Plugins → Local code** and refresh. Creation only writes source.
2. Open **Details** for `my.notes` and inspect `ui.rn`. Select **Live edits** and review the release. A regular **Install** keeps an immutable snapshot. Live edits additionally trust future Rune edits in this folder for this manifest.
3. Open the panel from the sidebar. Type in the note field. Edit the heading in `extensions/my.notes/ui.rn`, keeping the input ID. Save from your editor or **Local code → Edit ui.rn**. The window replaces a valid view in place. The example stores text in the window only.
4. Introduce a syntax error. The last working view stays active and the package reports a diagnostic. Restore the code and save again. Another package can still reload during the error.
5. Turn the package off to remove its contribution. Uninstall removes the window's snapshot and approval. The source stays on disk.

Use the local config tree, normally `~/.config/saturn` or `$SATURN_HOME/config`. A remote daemon looks in its own tree. Copy source to the intended computer yourself. Saturn never runs a package just because somebody added it to a repository or shared it through a project. Only install code you trust. Rune has bounded bindings and runs inside its host process.

## Pick an example

| `saturn package new ID …` | Source | What you get |
| --- | --- | --- |
| `panel` | [Starter](../examples/rune/extensions/starter) | Page with a local input |
| `component` | [Session line](../examples/rune/extensions/status-line) | Replace one desktop component |
| `storage` | [Cycle Planner](../examples/rune/extensions/cycle-planner) | A new page with SQL queries and actions |
| `planner` | [Shortlist](../examples/rune/extensions/shortlist) | Replace the Tasks page and actions with a private checklist |
| `workflow` | [Team lint](../examples/rune/extensions/team-lint) | Extend a durable [workflow](rune-workflows.md) |
| `mcp` | [Team summary](../examples/rune/extensions/team-summary) | Add an [MCP tool](rune-mcp.md) |
| `provider` | [Line chat](../examples/rune/extensions/line-chat) | Adapt a CLI protocol. See [Mistral Vibe](rune-providers.md) for a full driver |

Other examples include [editor commands](../examples/rune/extensions/query-tools), [browser controls](../examples/rune/extensions/browser-tools), [document actions](../examples/rune/extensions/focus-board) and [MCP with storage](../examples/rune/extensions/team-mcp).

## Replace Tasks without migrating its data

Pick an existing project. Run the following on the owning daemon's machine. Substitute the actual project ID. The first install request is a preview. Review the code, permissions, affected packages and SQL before using its approval.

```sh
saturn package new my.list planner
saturn package inspect my.list
saturn package install my.list --workspace PROJECT_ID
saturn package install my.list --workspace PROJECT_ID --approve HASH
```

On the computer running the live window, make the same release available in `extensions/my.list`. Open **Plugins → Local code → Refresh**, review **my.list**, then choose **Install** or **Live edits**. A daemon can change what services exist. It cannot grant local code permission to draw. While the window and daemon disagree you may see a disabled page or a partially enabled package.

Open the former Tasks destination to add, finish and reopen a checklist item. Its private `items` table belongs to this project and installation. The original Markdown and shared Spaces records stay where they were. To go back, disable `my.list` in both **Local code** and **Features**. The previously enabled providers return. Enabling `my.list` again on both hosts recovers the checklist. [The live window test](../prototypes/rune/bench/views.py) also checks an existing shell and the original ticket.

To add a grouping or a document action to the original board, use the [Tasks and Spaces contract](rune-spaces.md). For database backup, transfer, reconnect and explicit deletion see [private SQLite](rune-storage.md).

## Manifest v1

The [parser](../crates/saturn-rune/src/package.rs) defines accepted fields and permissions. This is a complete manifest for a desktop component.

```toml
api = 1
id = "my.status"
name = "My status"
version = "1.0.0"
renderers = ["desktop"]
grants = ["ui.replace", "sessions.read"]

[entry]
ui = "ui.rn"
```

Use the [status example's ui.rn](../examples/rune/extensions/status-line/ui.rn). IDs match the folder name and start with a lowercase ASCII letter or digit. The remaining characters can include `.`, `-` and `_`. No `..`. The maximum length is 80 bytes. A file is at most 64 KiB, a package at most 512 KiB. Use regular files and relative paths. Symbolic links are refused.

| Field | Contract |
| --- | --- |
| `api`, optional `api_max` | Inclusive range containing the host API. Without the upper bound, request one version. |
| `version`, `dependencies` | Semantic version and a table of required package IDs to version ranges. Activation rejects missing, incompatible and cyclic dependencies. |
| `grants` | Requested permissions. The host checks both declarations and approved operations. Read access never implies write access. |
| `entry` | `ui` and `editor` run on an approved desktop. `actions`, `workflows`, `mcp` and `provider` run on the owning daemon. Each value names a Rune file. |
| `views` | Public destinations contributed by the package. Requires `ui.views`. |
| `replaces` | IDs of providers suppressed while this replacement is enabled on that host. Explicitly disabled packages stay disabled. Two competing replacements or a chain of replacements fail validation. |
| `renderers`, `fallback` | Accepted renderers and [optional simple alternatives](rune-layout.md#renderer-fallbacks) for an incompatible UI. |
| `aliases` | Public RPC names mapped to approved methods or `command:ID`. The host checks the target operation. See the [Tasks manifest](../packages/rune/tasks/plugin.toml). |
| `databases` | Private stores, scopes, migrations and optional transfer formats. |
| `provider` | Executable, protocol and capabilities. The desktop never gets to start a CLI through a UI grant. |

## Upgrades and profiles

Use **Installed** for effective state, **Local code** for the window and **Features** for the primary daemon. `saturn package list` and `saturn package inspect ID` describe daemon packages. Source awaiting installation is separate from active or disabled releases. A release can be pinned, upgraded after review and rolled back to the previous snapshot when its storage contract permits. Rollback does not undo an agent's work or restore files. Back up data before changing schemas.

For the daemon, preview `saturn package upgrade ID` and repeat it with `--approve HASH`. The same review pattern applies to `enable`, `disable`, `pin`, `unpin`, `rollback` and `uninstall`. Repeat exactly the same arguments. A stale preview fails. Use `--editable` with install or upgrade for trusted development. Provider executables always require a separate release review. Replacing the directory, changing migrations, entry points or permissions requires another review.

The [distribution list](../packages/rune/distribution.toml) selects source shipped with each host. Both read the same package format as local installations. The standard desktop uses public `ui::native()` slots for its existing rich pages. An alternative package can supply its own Rune controls. Native widgets and the services that enforce access are implemented in Rust.

- Before first activation, `profiles/desktop.toml` and `profiles/daemon.toml` in the config directory select the initial distribution independently. Each accepts `profile = "minimal"` or `profile = "standard"` and an optional `disable = ["tasks"]`. Existing approvals are preserved on later launches.
- Switch the window under **Settings → Layout** or start it with `--profile minimal`. A named profile such as `--profile studio` can use `profiles/studio/ui.rn` and `profiles/studio/desktop.toml`. See the [minimal sources](../examples/rune/profiles/minimal) and [standard choices](../examples/rune/profiles/standard).
- To change the owning daemon's distribution, review `saturn package profile minimal` or `saturn package profile standard`. A window profile change does not enable automation.
- Launch the desktop with `--bundled` to recover from a broken layout. Use `saturnd --no-rune` for daemon recovery. Keep the existing desktop available during [migration](rune-migration.md).
