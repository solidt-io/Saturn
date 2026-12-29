# Rune UI plugins and themes

Start a [live window](../prototypes/rune/README.md) with `./scripts/saturn-rune.sh --live`. Open **Settings → Plugins → Installed** to see what the current window and its primary daemon actually have installed. Search by name or ID, filter for issues or partly enabled packages, and choose the host to manage. A shared package has separate **Window** and **Daemon** controls. Each keeps its own version and permissions.

| Tab | What it manages |
| --- | --- |
| **Installed** | Effective installations, replacements, versions and diagnostics. A disabled installation stays listed. |
| **Desktop** | Local bars, theme previews, classic plugin settings and personal commands. |
| **Local code** | [Desktop packages](rune-packages.md), editor scripts, source editing, approvals and live changes on this computer. |
| **Features** | Approved and available packages on the daemon, dependencies, grants, providers, upgrades and rollback. |
| **Storage** | [Private databases](rune-storage.md), backups, migration and explicit removal. |
| **Workflows** | [Orchestration](rune-workflows.md), running steps and review. |
| **MCP** | [Agent tools, instructions and policy](rune-mcp.md) by profile. |

New source folders show up in the appropriate catalog before installation. **Refresh** discovers changes. A sample window or an older daemon has fewer controls. Use **Settings → Providers** for agent setup, including the optional [Mistral Vibe package](rune-providers.md). **Settings → Components** describes the effective providers and their actions. **Settings → Layout** changes a personal [ui.rn](rune-layout.md). For an existing JavaScript or CSS extension, run `saturn desktop --check` and follow the [migration guide](rune-migration.md).

## Build a package

Open **Local code → New Rune package** and choose a panel, status component, SQL planner, Tasks replacement, workflow, MCP hook or agent provider. Give it a new ID. Inspect the generated files, then review the requested permissions on each host. See the [package guide](rune-packages.md) to start from a terminal, share a plugin, disable an included feature or recover a previous release.

## Try a toolbar or status bar

The older `slot` format below still works in **Desktop**, including in `--sample`. Its small set of controls is specific to these bars. Modern packages have an `id` and `entry` in the manifest and use the [component API](rune-layout.md).

1. Enable **Session status**. Switch threads and watch the machine, branch and agent details change along the bottom of the window.
2. Use **Plugins** in the status bar to return. Open **Source** to inspect [the bundled script](../prototypes/rune/extensions/session-status/ui.rn).
3. Select **Use as template** to make your own copy or **New plugin** to begin with a small toolbar. Choose a unique ID, edit the code and select **Create files**. Saturn creates a new folder and leaves the plugin off.
4. Review the local script before enabling it. **Run preview** evaluates the current draft once and displays a read-only bar at the editor width. **Update preview** retries after your edits. Neither action writes files, enables the package or replaces the active bar. An occupied slot requires explicit replacement. Turning a plugin off removes its controls and stops its watcher. Its files remain on disk.
5. Edit the local **Source** and select **Save file**, or save `ui.rn` from your own editor. The active bar updates in place. Invalid code keeps the last working bar and shows the problem beside the package. A save from an outdated editor is refused. Use **Copy code** to preserve your edits, then **Reload file** to read the latest version. You can keep editing or confirm **Discard and reload**. If the file cannot be read, your draft stays open.

In sample mode, activation and theme choices last until you close the window. **Create files**, **Save file** and **Save layout** always write to the displayed local paths, including in sample mode. The classic extension switches are read-only in the sample.

### Install a bar from a folder

Use the `extensions` directory shown in Settings. It is normally `~/.config/saturn/extensions`, or `$SATURN_HOME/config/extensions` when using a private Saturn home. Create a folder such as `my-toolbar`. The folder name is the ID and allows 1–64 lowercase ASCII letters, digits, hyphens and underscores, beginning with a letter or digit.

Create `my-toolbar/plugin.toml`.

```toml
api = 1
name = "My toolbar"
description = "Project and navigation shortcuts"
version = "0.1.0"
slot = "toolbar"
```

Create `my-toolbar/ui.rn` alongside it.

```rust
pub fn layout() {
    ui::row([
        ui::icon("folder"),
        ui::value("project"),
        ui::spacer(),
        ui::button("Search", "search"),
        ui::button("Layout", "settings:layout"),
    ])
}
```

Refresh the list, review the script and enable it. A local package with the same ID as a bundled package takes precedence and needs its own approval. The bundled copy stays available if you remove the local folder and refresh.

### Bar limits

A package supplies one `toolbar` above the workspace or one `statusbar` below it. Each slot has a single active provider. `layout()` returns one flat `ui::row` containing up to 16 items.

| Item | Accepted input |
| --- | --- |
| `ui::text` | Up to 96 characters |
| `ui::icon` | A [Saturn icon name](../prototypes/rune/src/icons.rs) |
| `ui::value` | `project`, `thread`, `branch`, `agent`, `model`, `access`, `view`, `status`, `machine` or `connection` |
| `ui::status_item` | Icon name or empty string, live field, minimum window width in pixels. The icon and field hide together when space or data is missing. |
| `ui::spacer` | No arguments |
| `ui::button` | Label up to 48 characters and an allowed navigation action |

Allowed actions are `plugins`, `settings`, `settings:layout`, `search`, `focus_input`, `scroll_to_end`, `toggle_sidebar`, `focus_editor`, `focus_chat`, `usage`, `machines`, `tabs` and `zoom`. The renderer resolves live values and handles clicks. Bars cannot take over the root layout, register global shortcuts, run commands, access databases or initiate agent work.

Only enable code you trust. Rune runs in the desktop process. Both files must be regular files of at most 64 KiB. Symbolic links are refused. The [compiler](../crates/saturn-rune/src/ui.rs) bounds VM instructions and Rune allocations. Compilation and native allocations are outside those limits.

### Bar activation and recovery

Live mode saves approvals in the local state directory under `rune/desktop-extensions.toml`. This file also stores the path approved through **Settings → Layout → Use personal file**. That choice enables a local layout independently of the daemon’s `init.rn`. Select **Use bundled** to switch back and keep the layout file on disk.

Each bar approval covers edits to one ID, origin, directory identity, version and slot. A replaced folder or older local approval without a directory identity requires a new review. Updating a version or changing a slot requires new approval. Use **Forget** to remove an inactive approval. Refresh other open windows after changing their shared profile. A stale window cannot overwrite a newer profile.

Use `--bundled` to start with the bundled layout and skip local Rune UI packages. You can still inspect the stock plugin. Live daemon commands and classic desktop settings are managed independently.

## Theme compatibility

In live mode Saturn reads `plugins.get`, listens to `plugins.changed` on the primary daemon and uses `plugins.set` for selections. The sample reads local manifests with the same registry. Select the **Saturn** card to return to the colors from `ui.rn`.

When opening or refreshing the picker, an updated daemon can include previews for local themes. It reads regular CSS files up to 64 KiB each with a total limit of 512 KiB. A theme without preview data uses a placeholder icon until selected. Older daemons still supply the active theme and the list of installed packages.

Rune UI maps supported literal colors from `:root` and the light theme override to native controls and terminal colors. It preserves custom, non-default colors in your layout. A theme without usable tokens falls back to the layout palette. JavaScript and browser CSS selectors do not run inside the Rune UI window. Enabling a JavaScript plugin can give its code access to sessions and commands in the classic desktop. Review the trust prompt carefully.
