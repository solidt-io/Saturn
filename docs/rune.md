# Personal Rune commands

The personal Rune command host runs in `saturnd`. You can edit one file and try your command in an existing session without restarting Rust or opening a desktop. The first example retries the latest failed test suite in that session.

For layout, buttons, colors and typography, try the [Anomaly Rune UI desktop](../prototypes/rune/README.md). Its `ui.rn` runs on the machine showing the window. The daemon reads `init.rn` on the machine running the agent. You can try the desktop with sample data without enabling daemon scripts.

For global shortcuts, the Space menu, task handoff and Vim-style navigation outside text inputs, see [Keyboard navigation in Saturn](rune-keyboard.md).

## Try it

Build the daemon and CLI from this checkout once.

```sh
cargo build --locked -p saturn-daemon -p saturn-cli
```

On the machine running the daemon, add this setting to Saturn's `config.toml`. Personal commands are off by default. The [package distribution](rune-packages.md) has its own approvals.

```toml
[rune]
enabled = true
```

Put [the example](../examples/rune/init.rn) in `init.rn` next to `config.toml`. The usual directory is `~/.config/saturn`. Saturn also respects `$XDG_CONFIG_HOME/saturn` and gives `$SATURN_HOME/config` precedence. Merge the example into your existing `setup` if you already have one.

Start the new daemon with `target/debug/saturnd` or restart the updated service once. Changes to `[rune].enabled` take effect at startup. Subsequent edits to `init.rn` are automatic. Both the script and the switch stay local to the daemon.

```sh
target/debug/saturn rune list
target/debug/saturn ls
target/debug/saturn rune run user.retry --session <session-id>
target/debug/saturn rune status
```

Use a session from the connected machine. Inside a Saturn shell you can pass `--session "$SATURN_SESSION"`. With no failed suites the command returns a message. Run a failing suite in that shell, for example `saturn test unit` in a project with a failing `unit` suite. Try the same Rune command again. It returns a new run ID, and the normal test runner owns the run until completion.

Change the condition in `retry` from `run.status == "failed"` to `run.status == "failed" || run.status == "error"`. Save and rerun. The worker samples the file every 150 ms and waits for two identical samples, including after an editor replaces the file. Use `saturn rune reload` to reload immediately.

Open the [Rune desktop](../prototypes/rune/README.md) with `--live` and choose a thread on the local daemon. Its palette reads command labels and mappings from `rune.status` and updates on `rune.changed`. The shortcut or a button such as `ui::button("Retry", "user.retry")` invokes the selected session at the discovered revision. A stale revision cannot invoke a replacement callback.

## Key sequences and local modules

Split a personal script using `mod keys;` in `init.rn` and `pub fn defaults()` in `rune/keys.rn`. Call `keys::defaults();` in `setup`. Saturn watches the root and imported modules, including a missing import that gets created later. Use lowercase module names. A personal setup can import up to 32 modules and 512 KiB of imported text. [This example](../examples/rune/profiles/minimal/init.rn) combines a leader key with a replacement for the first test action.

```rust
pub fn setup() {
    saturn::opt("keys.leader", "Ctrl+Space");
    saturn::map("<leader>tr", "test.first");
    saturn::map_for("editor", "Alt+R", "editor.runQuery");
    saturn::command("user.check", "Run and inspect", check);
    saturn::opt_for("pane:chat", "chat.width", 800);
}

pub fn check(ctx) {
    if !ctx.desktop { return saturn::action("test.first"); }
    saturn::sequence([
        saturn::action("test.first"),
        saturn::action("test.results"),
    ])
}
```

Run `saturn rune help` for public commands, component IDs, option ranges, hooks and grants. `saturn rune check` validates the current files without committing a new registry. Watchers still react to saved files. Open **Keyboard shortcuts** to record, unbind or restore a key and see its source. Recovery and reserved tab switching are protected. For an action in a given scope, `keys.toml` takes priority, followed by personal `ui.rn`, trusted `init.rn` mappings, the bundled layout and standard defaults. A remote server cannot claim local shortcuts.

## Recovery

- `saturn rune status` shows the active revision, commands, last load error, up to 32 recent hook messages and the dropped event count. Messages live in memory until daemon shutdown.
- Failed edits keep the previous commands and hooks. With a broken file at startup the registry starts empty. A missing file clears registrations after confirmation. A failed manual reload exits with code 1.
- Use `saturnd --no-rune` or `saturn daemon --no-rune` to ignore the script for one launch.

## API version 1

Register functions in `pub fn setup()`. Each successful reload replaces the complete registry. A command receives `ctx.session_id`, `ctx.session` (ID, title, optional branch, agent and model), `ctx.suites`, `ctx.desktop` and `ctx.tests`, up to 50 runs ordered by newest start. Each summary has `id`, `session_id`, `name` and `status`.

| Call | Effect |
| --- | --- |
| `saturn::command(id, label, callback)` | Register a unique command with a `user.` prefix. |
| `saturn::map(keys, id)` | Map a registered Rune command in a connected Rune UI window. A local `ui::bind` takes precedence. |
| `saturn::map_for(scope, keys, id)` | Scope a binding to `editor`, `terminal`, `chat`, `sidebar` or `workspace`. |
| `saturn::opt(name, value)`, `saturn::opt_for(scope, name, value)` | Choose a typed setting. For supported options use `session:ID`, `pane:NAME` or `pane:ID:NAME`. |
| `saturn::replace("test.first", callback)` | Replace the [first test policy](../packages/rune/standard/test-first.rn). Other built-ins do not yet accept a personal replacement callback. |
| `saturn::action(id)`, `saturn::sequence(actions)` | Compose personal commands, `test.first` and the desktop-only `test.results`. The host checks a sequence before starting it. Up to eight effects and one test run. For durable multi-step work use [workflows](rune-workflows.md). |
| `saturn::on("test.finished", callback)` | Receive one terminal test summary per completed run, independent of connected windows. The callback may return a message or nothing. |
| `saturn::message(text)` | Return this value from a command or hook to report a message. |
| `saturn::tests::run(name)` | Return this value from a command to request a configured suite. Rust checks the session and looks the name up again before starting it. |

Direct clients authenticated with the machine token see `hello.rune = 1` when enabled. Use `rune.status`, `rune.commands` and `rune.reload` with empty parameters. Send `rune.run` an `id`, a `sessionId` and optionally the `revision` from discovery to reject stale commands. On `rune.changed`, fetch status again. Reconnecting clients can read messages without replaying hooks. The mobile Hub relay excludes these methods.

Only use scripts you trust. The VM shares the daemon process. The host limits files to 64 KiB, registrations to 256, the worker queue to 32 jobs, and each setup or callback to 50,000 VM instructions and a Rune allocation budget of 1 MiB. Compilation and native allocations are outside the VM budget. The bindings expose no shell, filesystem, network or arbitrary RPC. Running a configured suite executes the project's own test command, so use trusted projects.
