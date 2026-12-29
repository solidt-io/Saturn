# Saturn desktop in Rune UI

[Anomaly Rune UI](https://github.com/anomalyco/rune) creates the native window and draws its controls, text, icons, editor and terminal. [rune-rs](https://github.com/rune-rs/rune) runs the local [ui.rn](ui.rn) script. Saturn's Rust daemon manages live agents, files, shell processes and persistent state. This desktop runs without GPUI, a webview, Node or a TypeScript build. It lives alongside the shipping desktop while the migration is in progress.

## Launch from a checkout

With a recent stable Rust toolchain, run this from the repository root.

```sh
./scripts/saturn-rune.sh --sample
```

The first run builds a release binary using the pinned Anomaly revision in [Cargo.toml](Cargo.toml). Subsequent runs reuse it. Pass `--build` as the first argument after changing the Rust host. The standalone Cargo workspace keeps the graphical dependencies out of the daemon build.

- **Sample** is the default. It opens the split chat and `.gitignore` editor from the previous desktop with in-memory project, thread and file data. The controls are real Rune UI elements. You can try editing, switching threads, opening a split shell and changing the UI without starting a daemon or a model. Saving the layout writes the selected local script.
- **Live** connects to an already running `saturnd` using the existing Rust CLI client. Use `./scripts/saturn-rune.sh --live`. Sessions, prompts, approvals, file edits, terminal input and settings affect that daemon. Closing the window detaches the client. A daemon can continue running sessions after the window closes.
- **Bundled** uses the compiled layout and skips local Rune UI packages and activation grants. Use `--bundled` with either mode for recovery. The layout editor can still preview changes.

The live client reads local Saturn configuration, the daemon token and configured machines. To override the primary endpoint use `SATURN_URL` and `SATURN_TOKEN` together. Keep tokens out of scripts. The daemon's `[rune]` switch enables [personal commands and hooks](../../docs/rune.md). You can use a personal desktop layout and enable UI packages with the daemon worker turned off.

## Change the running desktop

In a default live window, open **Settings → Layout → Use personal file** to trust the displayed `ui.rn` and future edits. If it already exists, Saturn loads the file immediately. Otherwise, **Save layout** creates it from your draft. **Use bundled** stops watching it, restores the default layout and leaves the file on disk. This choice is stored with your local desktop approvals. It never writes `config.toml` or enables daemon commands.

Open **Settings → Plugins** for the [installed inventory](../../docs/rune-plugins.md). Choose **Local code** to [build a package](../../docs/rune-packages.md) or **Desktop** for bars, themes and classic extensions. **Settings → Providers** includes [Mistral Vibe](../../docs/rune-providers.md). Run `saturn desktop --check` for a [classic compatibility report](../../docs/rune-migration.md). Open **Source** on **Session status** to see a read-only preview. Enable it when you want the bar in your workspace. The [plugin guide](../../docs/rune-plugins.md) covers creating a plugin, activating it, live edits and recovery. Sample activation lasts for this window. Explicit **Create files**, **Save file** and **Save layout** actions write to the displayed paths.

1. Type a draft in the chat. Open **Settings → Layout**, choose **Sidebar on right** and press **Preview**. The conversation, draft and editor stay in place as the layout changes.
2. Choose **Restore file** in the preview bar, or **Restore default** for a bundled layout. **Ctrl+Shift+R** on Linux or **Cmd+Shift+R** on macOS works throughout preview, including inside the terminal and when your layout defines no bindings. **Edit layout** keeps your draft. In the editor, **Reload file** also refreshes the draft. Use **Ctrl+Z** to undo a reload or a preset change. **Save layout** checks for changes on disk before replacing the file. A syntax error leaves the previous layout available for repair.
3. Edit the same file from any editor. Try changing `ui::width(270, …)`, `ui::size("split", 50)` or the order of the `ui::nav` lines. The watcher compiles a fresh layout after two stable reads. Syntax, theme or binding errors leave the last valid layout mounted. A missing file restores the bundled layout.

For an isolated editable copy, start in the repository root.

```sh
dir="$(mktemp -d)"
cp prototypes/rune/ui.rn "$dir/ui.rn"
./scripts/saturn-rune.sh --sample --ui "$dir/ui.rn"
```

`--ui FILE` selects an explicit trusted file. Otherwise `SATURN_RUNE_DIR/ui.rn` takes precedence. The sample defaults to [the checkout's ui.rn](ui.rn). Live mode with `[rune] enabled = true` automatically loads the file next to `config.toml`, typically at `~/.config/saturn/ui.rn` or `$SATURN_HOME/config/ui.rn`. Otherwise it checks for desktop approval of that exact path. The **Use personal file** button appears in live mode when no command-line option, environment variable or daemon preference already selects the layout. Without a selected file the window uses the bundled layout. `--bundled` bypasses all of these paths and cannot be combined with `--ui`.

## Layout API

The [widget and component reference](../../docs/rune-layout.md) covers individual providers, pages, state selectors, fallback behavior, forms, lists, menus and the component inspector.

The desktop runs `pub fn layout()` when the source changes. The script constructs a tree. The window owns the state of each named slot across reloads. Here is a complete layout with the editor on the left.

```rust
pub fn layout() {
    ui::bind("mod+shift+r", "reload");
    ui::bind("mod+shift+p", "search");
    ui::nav("board", "Spaces", "tasks");
    ui::tool("more", "Session actions", "more");
    ui::row([
        ui::column([
            ui::slot("titlebar"),
            ui::row([
                ui::button("New thread", "new_thread"),
                ui::button("Plugins", "plugins"),
                ui::spacer(),
                ui::button("Focus chat", "focus_input"),
            ]),
            ui::slot("tabs"),
            ui::row([ui::slot("editor"), ui::slot("chat")]),
        ]),
        ui::width(300, ui::slot("sidebar")),
    ])
}
```

| Function | What it changes |
| --- | --- |
| `ui::row`, `ui::column`, `ui::width`, `ui::spacer` | Order, size and spacing |
| `ui::slot` | Mount `sidebar`, `titlebar`, `tabs`, `chat` or `editor` once each |
| `ui::text`, `ui::icon`, `ui::button` | Add text and controls to a custom toolbar |
| `ui::value`, `ui::status_item` | Show a live session field, optionally with an icon and a minimum window width |
| `ui::color`, `ui::size`, `ui::label` | Override [theme keys and ranges](src/appearance.rs) |
| `ui::nav`, `ui::tool` | Choose navigation entries and titlebar actions using [icon names](src/icons.rs) |
| `ui::bind` | Assign a shortcut with a modifier such as `mod`, `ctrl` or `alt` |

Try **Settings → Layout → Focus → Preview** to replace the entire title bar and add a status line. The [Focus example](examples/focus.rn) declares both in Rune. `ui::value` accepts `project`, `thread`, `branch`, `agent`, `model`, `access`, `view`, `status`, `machine` and `connection`. The host resolves these fields while drawing. The VM only receives their names. Missing fields take up no space.

See [the alternate layout](examples/right.rn) and [the command list and validator](../../crates/saturn-rune/src/ui.rs). A button or shortcut can target a registered `user.*` command, such as `ui::button("Retry", "user.retry")`. The client looks up the current command revision and dispatches it for the selected local session on a user gesture. The daemon checks the revision again. See [the command example](../../examples/rune/init.rn).

Use trusted local files. The layout loader limits the source to 64 KiB, the tree to 256 nodes and nesting to 16 levels. Bytecode evaluation has instruction and allocation limits. Compilation still happens inside the desktop process. The host supplies the available widget types and actions. Adding a new native primitive currently requires Rust. The shipped feature pages use native components and existing RPCs. Independent feature packages, arbitrary database schemas and full mobile parity are still in the [migration plan](../../docs/rune-plan.md). The Design preview renders a subset of static HTML and CSS.

## Verify

Run in `prototypes/rune`. The debug build enables Rune UI's test inspector.

```sh
cargo build --locked --bin saturn-rune-demo
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

The Linux window tests use a private Xvfb display, temporary profiles, Python 3, xdotool and ImageMagick 7. The socket and daemon tests also require Python `websockets` 14 or newer. Build the daemon from the root workspace first.

```sh
cargo build --locked --manifest-path ../../Cargo.toml -p saturn-daemon
python3 bench/workspace.py
python3 bench/plugins.py
python3 bench/live.py
python3 bench/daemon.py
python3 bench/personal.py
```

- [workspace.py](bench/workspace.py) checks element bounds, input, button actions, hot reload, startup with a broken script, bad edits, removing a script, retained state, keyboard navigation and resizing in one running window. It writes native captures to `target/main-parity/`. Supply `--reference /path/to/main.png` to compare the original 2000×1114 capture. The comparison skips the 7 rows above the original client and scales the 2548×1410 window to the remaining 2000×1107 area in memory. `metrics.json` reports absolute RGB differences by region, including text rasterization.
- [plugins.py](bench/plugins.py) verifies preview recovery, package creation, enablement, source editing, version changes and independent plugin reload. It writes the plugin and layout captures to the same directory.
- [live.py](bench/live.py) runs two loopback WebSocket fixtures with matching project and session IDs to check machine routing, pushed events, dropped connections, command revisions and explicit retry.
- [personal.py](bench/personal.py) checks personal layout activation, saving, hot reload, reopening, recovery and opt-out against a daemon with personal scripts disabled.
- [daemon.py](bench/daemon.py) opens a shell on an isolated Rust daemon, switches layouts while editing a disposable file and entering a shell command, reloads command scripts, checks plugin discovery, consent, remote changes to the primary daemon’s configuration and theme switching, and verifies the shell still works with the window closed.

The earlier, smaller [scripting lab](lab/README.md) is available separately as `cargo run --locked --bin saturn-rune-lab`.
