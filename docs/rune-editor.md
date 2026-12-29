# Saturn’s Rune editor

Open **Files** in the [Rune desktop](../prototypes/rune/README.md) and choose a file. The editor uses Anomaly Rune UI for text input, selection, scrolling and rendering. Rust owns revisions, undo history, language services and file access. Rune scripts define editing operations over the current unsaved text. No external editor is required.

## Try a statement from an unsaved buffer

1. Run `./scripts/saturn-rune.sh --sample` from the repository root. Open `query.sql` in **Files**. The sample project lives in memory.
2. In **NORMAL**, type `vis` to select the statement under the cursor. Press `y` to yank it or `d` to delete it. Press `u` to undo a deletion. Try `2yis`, `dis` and `das`. The `a` variant includes leading whitespace.
3. Edit the query without saving. Click the mode badge to switch between modal and conventional typing. Select some SQL or leave the cursor in a statement.
4. Choose **Run SQL** or press `Ctrl+Enter`. Both invoke `editor.runQuery`, which dispatches `sql.run`. Select the folder button (**Choose database**) or enter the absolute path to a **real local SQLite development database**. Review the path and choose **Connect read-only**. The sample uses the same database client as a live window.
5. Expand a table or view to see its columns. Run the command again to execute the selected range. Approving a connection never runs a pending query.
6. Try **Cancel** while a long query runs. Change `ui.rn` to swap layouts. The document, selection, connection and results stay in memory. Running another query requires another explicit command. **Disconnect** revokes the grant. Closing the workbench with the × button just hides it.

The [SQL workbench manifest](../packages/rune/saturn.sql/plugin.toml) and [editor.rn](../packages/rune/saturn.sql/editor.rn) are the entire bundled editor extension. A replacement can register the same object and command through the same API. Disable the existing provider first. The desktop checks `editor.read` and `editor.query` separately from the native connection prompt. The grant belongs to one local session, provider and database. Replacing a package release or removing its query permission invalidates its connection. Scripts receive neither a database handle nor the connection path or results.

The client accepts one read-only SQLite statement up to 256 KiB. It denies writes, attachments, extension loading and direct access to private Saturn directories. Execution has an eight-second progress timeout. The schema lists up to 512 tables and views. The grid renders visible rows, with a limit of 10,000 rows or 8 MiB and a 1 KiB text preview per cell. Binary values show their byte count. A `+` in the result count indicates truncation. These external connections are separate from plugin-owned storage.

## Navigate and edit

Click the mode badge or use `:keys` to switch input profiles. In modal input, press `Space` to see available continuations and `Esc` to cancel. In conventional input the command palette and toolbar remain available. On platforms using Command as the primary modifier, use Command in place of Ctrl for the corresponding shortcuts.

| Action | Keys or command |
| --- | --- |
| Find files, search contents, switch buffers, find a line | `Ctrl+P`, `Space s g`, `Space Space`, `Space /` |
| Show files or focus the tree or editor | `Ctrl+B`, `Ctrl+H`, `Ctrl+L` |
| Open editor commands | `Space l Space` or `:commands` |
| Show a second view of this file | `Ctrl+\`, `:split` or `:vs` |
| Save, close, discard changes | `Ctrl+S` or `:w`, `:q`, `:q!` |
| Compare with disk and reload | `:reload` or `:edit!` |
| Undo and redo | `Ctrl+Z` and `Ctrl+Shift+Z`, or `u` and `Ctrl+R` in normal mode |
| Redo the alternate branch after undo | `:branch` |
| Complete, show references, rename, code actions | `Ctrl+Space`, `Shift+F12`, `F2`, `Ctrl+.` |
| List symbols or problems | `Ctrl+Shift+O` or `:symbols`, `:problems` |
| Start or stop the local language server | `Space l l` or `:Lsp` |
| Open the database or run SQL | `:db`, `Ctrl+Enter` or `:query` |

A split shares one document and history. Drag its divider to resize. Each view retains its own caret and scroll. Undo branches survive new edits after undo, within 512 history nodes and 8 MiB per buffer. A multi-file language action creates one transaction per affected buffer. Save or undo each buffer separately.

In normal mode, `2d3w` deletes six words. `"ayis` yanks a SQL statement into register `a` and `"ap` pastes it. `qa` starts recording, `q` stops, `2@a` runs the macro twice, and `.` repeats the last edit. Macros can compose motions, objects, operators and mapped Rune commands. A text edit can be repeated after the script finishes. Playback stops before a query could open a connection prompt or reach an existing database. The replay budget is 512 keystrokes or 64 KiB.

Live windows keep debounced plaintext recovery drafts under `state/rune/editor-drafts` in Saturn’s local state area. With `SATURN_HOME` set this is `$SATURN_HOME/state/rune/editor-drafts`. Drafts are written approximately 350 ms after editing stops, so an abrupt process loss can still lose the latest input. Reopen the file in the same session and checkout to restore or discard a draft. Restoring leaves the on-disk file untouched. If the file changed on disk, `:reload` shows the first difference and offers to load the new version or keep the edits against the new base. Reload is undoable. Saving is explicit.

### When a file changes outside Saturn

The desktop checks the visible file with its owning daemon about every four seconds. Unchanged files use a revision check and send no file text. Restoring files from a chat also requests a check of the affected open tabs. Tabs belonging to another session wait for that session to become active. Older daemons without conditional reads require a manual **Compare or reload file from disk** command.

- A clean file follows changes automatically. `u` or `Ctrl+Z` restores the previous text as an unsaved edit.
- A dirty file stays open. Choose **Compare** to inspect the first changed line. **Reload file** takes the disk version and preserves an undo step. **Keep edits on the new base** keeps your text and acknowledges the newer disk revision. It takes an explicit save to replace the disk version.
- Read-only and missing files keep their buffers. You can still select and copy text. **Retry** checks availability again. Saving stays blocked until a writable file is present and the revision has been reconciled. A failed save never runs again on its own.

## Define an editor operation

The personal editor entry point is `rune/editor.rn` next to the local `config.toml`, typically `~/.config/saturn/rune/editor.rn` or `$SATURN_HOME/config/rune/editor.rn`. A live window with `[rune] enabled = true` reads this trusted file at startup and watches edits. This preference also enables personal daemon scripting. Use the [plugin guide](rune-plugins.md) to install a package with narrower permissions. Launch with `--bundled` to skip personal scripts.

Try a new object for semicolon-separated text and an operator that replaces the selected range.

```rust
pub fn setup() {
    editor::text_object("t", statement);
    editor::operator("U", replace);
}

pub fn statement(ctx) {
    let (a, b, start, end) = editor::delimited(ctx.text, ctx.cursor, ctx.count, ';');
    if ctx.around {
        return editor::range(a, b);
    }
    editor::range(start, end)
}

pub fn replace(ctx) {
    editor::edit([(ctx.start, ctx.end, "TODO")])
}
```

Save the script and type `vit`, `dit`, `Uit` or `Uw`. Change `"TODO"` and save again. The next invocation uses the new code. A syntax error displays a diagnostic and leaves the previous working definitions in place. Removing the personal file restores the active package definitions. A package using the example needs `editor.read` and `editor.write` with `editor = "editor.rn"` under `[entry]`. A read-only object can supply a range to a user-initiated built-in operator.

### Bind one callback to buttons, shortcuts and modal keys

Try [Query tools](../examples/rune/extensions/query-tools/), a local editor package that builds on SQL workbench. Copy its folder to the desktop computer’s Saturn config directory under `extensions/query-tools`. Open **Settings → Plugins → Local code** and refresh the list. Review Query tools and its `editor.read`, `editor.write` and `ui.replace` grants. Select **Live edits** and **Trust and enable** to follow changes to the approved source. The bundled SQL workbench must be enabled.

In a `.sql` file, place the cursor in a statement. `Space s` lists search commands alongside query tools. `e` or the **Explain statement** button inserts `EXPLAIN QUERY PLAN` in the buffer. `u` undoes the transaction. `Space s q` invokes the workbench’s `sql.run` through a dependency declared in [plugin.toml](../examples/rune/extensions/query-tools/plugin.toml). The connection prompt and the query grant still belong to SQL workbench. The add-on itself cannot execute a query. Disable Query tools to remove the mappings and decoration hook while keeping edits, undo history and the SQL workbench.

The [package UI](../examples/rune/extensions/query-tools/ui.rn) wraps `ui::native()` with a small toolbar. A package button may reference `editor.command.<package-id>.<name>` only when the package’s own editor entry registers `<package-id>.<name>`. The final name is a single segment. Button presses check the exact package ID and approved release. An older button cannot invoke another plugin’s replacement or a personal override.

The same editor command appears in the global palette (`Ctrl+Shift+P`) and the local editor list (`Space l Space`). A layout can also place a button and a shortcut directly in `ui.rn`. Add these lines to `layout()`.

```rust
ui::tool("pencil", "Explain SQL", "editor.command.query-tools.explain");
ui::bind("mod+shift+y", "editor.command.query-tools.explain");
```

The prefix `editor.command.` selects the editor registry. Each gesture looks up the current approved callback. A stale button cannot run a disabled package. The shortcut is active only with code focus, including either linked view. A toolbar or palette command needs a visible editor in the current session. A field such as the file path never turns typed keys into an editor command.

Personal `init.rn` can set a separate leader shortcut in `setup()`. The daemon stores the mapping. Code, selection and permissions stay local to the desktop.

```rust
saturn::opt("keys.leader", "Alt+Space");
saturn::map_for("editor", "<leader>qe", "editor.command.query-tools.explain");
```

For modal keys, use `editor::map` in `editor.rn` instead. Here `<leader>` always means Space. A personal script may map approved package commands by ID. A package can map its own commands and those of a declared dependency. Bindings support normal, visual and named custom modes. Sequences take one to eight printable characters, plus an optional leader. Registered sequences must not be prefixes of each other in one mode. Initial digits, modal operators, register access and other reserved modal keys retain their native meaning. Press `Esc` to cancel a partial sequence.

```rust
pub fn setup() {
    editor::map("normal", "Qx", "sql.run");
    editor::map("visual", "<leader>qx", "sql.run");
}
```

### Callback contract

Each callback receives `ctx.path` (project-relative), `ctx.text`, `ctx.revision`, `ctx.cursor`, `ctx.start`, `ctx.end`, `ctx.mode`, `ctx.count` and `ctx.around`. Positions are UTF-8 byte offsets in a single snapshot. CRLF files are presented with LF line endings and saved with their original ending style. Ranges include the first byte and exclude the end. The active end is available independently as `cursor`.

| Registration in `setup` | Return value from the named callback |
| --- | --- |
| `editor::text_object("t", object)` | `(start, end)` or `editor::range(start, end)` |
| `editor::motion("J", jump)` | A byte offset at a character boundary |
| `editor::operator("U", replace)` | An action such as `editor::edit([(start, end, "text")])` for the resolved range |
| `editor::command("my.select", "Select", select)` | One action, or `()`. Invoke through `:Rune my.select`, a command list or the public action `editor.command.my.select`. |
| `editor::map("normal", "Qx", "my.select")` | Bind a registered command to one key or a sequence. |
| `editor::on_open(mark)` | First active snapshot of a document after opening or script reload. |
| `editor::on_change(mark)` | Initial text and coalesced document revisions, including undo and redo. |
| `editor::on_cursor(mark)` | Coalesced caret, selection, view or document revision changes. |
| `editor::on_save(mark)` | A successful file save whose acknowledged version still matches the active text. |

Commands can return `editor::select(range)`, `editor::move_to(offset)`, `editor::mode(name)`, `editor::edit(changes)`, `editor::decorate(marks)` or `editor::query(range)`. Custom modes need a mapping. `Esc` returns to normal. Only an explicit command may request SQL. `editor::delimited(text, cursor, count, separator)` returns raw and whitespace-trimmed bounds. It skips separators in SQL quotes, bracketed identifiers, line comments and block comments.

All changes in a transaction refer to the same revision, must be ordered and non-overlapping, and are validated together before mutation. The editor rejects invalid byte boundaries, binary text, stale replies and edits during IME composition. The four observation callbacks can only return `editor::decorate([(start, end, "accent")])` or `()`. Styles are `accent`, `note` and `error`. Each event updates its own decoration layer. Anchors follow edits, undo and redo. A cursor result for an old selection or linked view is dropped. Change and cursor events wait 120 ms for input to settle. At most one observation runs at a time. The worker receives snapshots only for requested commands and registered events. Native typing stays on the UI thread.

The [Query tools script](../examples/rune/extensions/query-tools/editor.rn) includes a complete `on_cursor` example.

The worker queue holds four pending requests. Each source is limited to 64 KiB and 128 registrations. Each invocation has a 75,000-instruction Rune budget and an 8 MiB Rune allocation budget. These cooperative limits are for trusted code. They do not provide process isolation. Documents and drafts are limited to 2 MiB. Saving includes the bytes added by CRLF line endings and waits for text composition to finish in either view. A transaction or decoration set can hold up to 512 entries.

## Syntax and language services

Incremental Tree-sitter parsing supplies syntax diagnostics and document symbols for Rust, C, Python, JavaScript, JSX, TypeScript, TSX, JSON, Go and SQL. Use `if`/`af` for a function, `ic`/`ac` for a class or `in`/`an` for a named node when available. For example, `vaf` selects the enclosing function. A count walks up the syntax tree. Local completion, references and rename match identifiers within the current buffer. They cannot distinguish all scopes. Local code actions include trimming trailing spaces, adding a final newline and changing the case of a selection.

For semantic help, install the matching [language server](../prototypes/rune/src/editor/language/client.rs) on the local PATH. The supported programs are `rust-analyzer`, `clangd`, `gopls`, `pylsp`, `nil`, `typescript-language-server`, `sqls`, `lua-language-server` and `zls`. Use a live local checkout on the default daemon. Review the resolved executable and project directory in the native approval dialog. The server runs with your local privileges, receives unsaved text and may execute project build tools. Approve only trusted checkouts and executables. Click the server status to stop it.

Server edits convert UTF-16 positions to UTF-8 byte ranges. Review proposed renames and code actions before applying. The client can open existing targets inside the approved checkout and validates every target before changing any buffer. A proposal is limited to 16 files and 512 text edits. File creation, deletion and renaming, server-initiated edits, snippets and arbitrary server commands are unsupported.

## Verification

Run the native checks using the [desktop build and Linux test environment](../prototypes/rune/README.md). The window test needs a local `saturnd` binary, Xvfb, xdotool and the Python `websockets` package. Capturing the SQL grid, Query tools and language action previews also requires ImageMagick 7. It creates a private checkout, daemon home and SQLite database. Add `--clangd` to exercise a real language server or `--no-snapshots` to skip image capture.

```sh
cargo test --locked -p saturn-rune editor::
cargo build --locked --bin saturnd
cd prototypes/rune
cargo test --locked --bin saturn-rune-demo editor::
cargo build --locked --bin saturn-rune-demo
python3 bench/editor.py
python3 bench/editor.py --clangd
```
