# Move from Saturn Classic to Rune UI

The two clients can share a daemon. Try the new desktop first, then decide when to change your launcher. Keep the existing desktop, JavaScript sources, credentials and database available for rollback. Use a disposable `SATURN_HOME` for experiments that change real projects or automation.

## Check the current setup

Run these commands on the computer with the existing classic configuration.

```sh
saturn desktop --check
saturn desktop --status
saturn desktop --rune --sample
```

`--check` is local and read-only. It examines the selected theme, enabled classic plugins and `keys.toml`, even when the daemon is offline. It returns counts and a record per configured plugin. It never evaluates JavaScript or returns source, custom prompt text or credentials. If your primary daemon lives on another machine, run the check there for its classic configuration.

| Result | What to do |
| --- | --- |
| `classicOnly` | Port the script or stylesheet. Its effects are unavailable in Rune UI. |
| `themeTokens` | Compare the native theme preview with the old window. Supported literal colors carry over. Custom selectors and computed values need a manual port. |
| `review` | Check missing folders, invalid manifests, unsupported links, large files or malformed keys. |
| `keys.status = shared` | Open **Settings → Keyboard shortcuts** to verify the recognized entries, disabled bindings and effective actions in each pane. |

Hints look for common `saturn.method` references in the first 64 KiB of a script. They can miss aliases or match comments. Empty hints do not imply compatibility. A plugin that uses JavaScript always needs a port.

If the executable is installed, `saturn desktop --rune` opens a live window. From a checkout use `./scripts/saturn-rune.sh --build --live`. Open **Settings → Plugins → Installed**. The entries under **Themes & classic plugins** show which plugins run only in the classic app. Select one to inspect its state and suggestions. Changing a classic switch affects any connected classic clients. Enabling classic JavaScript can give it the privileges of that app.

## Port the classic API

Use a distinct ID for an independent [Rune package](rune-packages.md). Keep your existing folder under `plugins/`. Put new source under `extensions/`. Both can coexist. Rune UI draws native controls, so browser elements and style selectors need an explicit design.

| Classic API | Native approach |
| --- | --- |
| `css` | Use [theme colors](rune-plugins.md#theme-compatibility), `ui::style` and [layout settings](rune-layout.md). |
| `layout` | Order slots in `ui::row` and `ui::column`, including the sidebar and tabs. A custom inspector can be replaced, wrapped or hidden. Exact control of the native dock position depends on the available mounts. |
| `slot` | Wrap a component with `ui::provide`. Put content above or below `ui::native()` for `sidebar.top` and `sidebar.bottom`. Use `titlebar` and `status` for the classic titlebar and statusbar. |
| `view` | Use `ui::panel` with `ui.views`. [Starter](../examples/rune/extensions/starter) adds a sidebar page and input. |
| `pane` | Use **Add pane** with a package panel. Inputs are scoped to the current session. Use [private SQL](rune-storage.md) for durable records. |
| `command` | Register a [personal command](rune.md) or publish package actions with `commands.publish`. Add a mapping or select it from the palette. |
| `effect` | Express live values with selectors, `ui::when`, `ui::list` and `ui::read`. The renderer handles updates. Use named hooks for side effects. |
| `on` | Choose a supported [test hook](rune.md), [editor callback](rune-editor.md), [MCP hook](rune-mcp.md) or [workflow](rune-workflows.md). A separate client can subscribe to additional public events. |
| `call` | Use explicit, permission-checked operations and package actions. Generic RPC belongs to an authenticated [client](rune-client.md). |
| `open` | Add navigation buttons, use session or project lists, and mount a panel. Only actions approved for the caller are available. |
| `toast` | Return `saturn::message` from a personal callback. |
| `state` | Read named selectors or the typed context of the current operation. Use explicit arguments and grants for changes. |
| `id` | Use the manifest's ID. The host resolves installation identity, workspace and approval independently. |

### Port the greeting example

The classic **Create classic plugin** template registers a greeting command. Add the registration to your existing `init.rn` setup or start with this complete file. Enable [personal commands](rune.md) on the owning daemon first.

```rust
pub fn setup() {
    saturn::command("user.hello", "Say hello", hello);
}

pub fn hello(ctx) {
    saturn::message("Hello from my Saturn setup")
}
```

For the scratchpad, run `saturn package new my.scratch panel`, choose **Local code → Details → Live edits**, then edit the new `ui.rn`. To keep the note across restarts, start with `storage` and change the schema and actions before installing. The [minimal layout](../examples/rune/profiles/minimal/ui.rn) shows sidebar, message, composer, status and shortcut replacements in one file.

## Switch and roll back

1. Check a running thread, unsaved draft, open file, terminal, theme and shortcuts. Check both parts of mixed packages. Each host has its own approvals. An open session remains owned by its daemon.
2. Run `saturn desktop --set-default rune` when ready. This changes only the preference for `saturn desktop`. It leaves service settings, classic plugins and launchers intact. A warning identifies local compatibility issues. You can still start a specific client explicitly.
3. For a bad layout use `saturn desktop --rune --bundled`. For ordinary rollback use `saturn desktop --legacy` or `saturn desktop --set-default legacy`. Keep the original binary installed.

The native client can import an existing local `state/rune/workspace-v1.json` export for compatible local session layouts. It preserves the file and keeps its own workspace state. Browser storage, per-plugin DOM state and ambiguous remote session IDs need separate review. Switching a client never rolls back changes already made through the shared daemon. See the [inventory](rune-inventory.md) for the outstanding platform checks.
