# Keyboard navigation in Saturn

Start with `Space` outside a text field. The popup shows the next keys. In a terminal, browser surface, editor or composer, use `F6` to leave input. Use `i` to resume it before moving elsewhere. Terminals and code editors retain their own ordinary keys, Escape and Space. The editor also has its own [modal commands](rune-editor.md).

## From a task to review

1. Press `Space p`, type a project name and press Enter. Press `Space a`, name a task and save with Ctrl+S.
2. Press `a` on that task. Enter one subtask per line, then Ctrl+S. Press `s` to prepare the first unassigned subtask. Check the agent name, tab to the optional branch field and type a fresh branch name for an isolated Git worktree. Only Ctrl+Enter in one of these two fields or **Send to agent** starts the work. On macOS you can also use Command+Enter.
3. For an outstanding question, open the command palette with Ctrl+Shift+P and enter `chat.approval`. A permission prompt focuses **Deny** first. Review the request and navigate to the desired answer before pressing Enter.
4. Choose `pane.shell` in the palette to run a test in this checkout. `F6` leaves terminal input. Use the palette to choose `focus_input` and `session.changes`. Ctrl+Shift+H finds a visible control by its label or stable key. The first Enter focuses it. Press Enter again to activate it.
5. When an agent requests review, `Space i` opens the task inbox. Choose `task.review` for the highlighted task. It focuses the checkbox awaiting review. Enter marks the subtask done. Once all work has been accepted, use Shift+Right to move the task to Done. These actions apply only to the task. Merging code and approving a pull request are separate decisions.

## Key reference

| Key | Action |
| --- | --- |
| `?`, Esc | Show contextual help or dismiss it |
| `j k`, `gg`, `G` | Next, previous, first and last item |
| `h l` | Adjacent task column, document tree collapse or expand, or adjacent control |
| `/` | Search this view |
| `Space Space` or Ctrl+Shift+P | Commands, including actions contributed by personal scripts and packages |
| `Space /` or Ctrl+Shift+K | Projects, open threads, private tasks, document titles and checkout files. Start with `>` to search commands |
| `Space p`, `Space c`, `Space t`, `Space m` | Limit the finder to projects, threads, private tasks or documents |
| `Space s`, `Space n`, `Space w` | Focus the thread list, create a thread, enter window mode |
| `Space b`, `Space a`, `Space i` | Open Tasks, create a task, open the review inbox |
| `Space f` or Ctrl+P | File picker in the current checkout |
| `Space g`, `Space d`, `Space r` | Code review, Design, Snapshots |
| Ctrl+Shift+H | Search the controls rendered in this view |
| Ctrl+Shift+Space | Window mode. Use `h j k l` to focus panes, Shift to move, Esc to leave |

**Tasks.** Enter or `i` edits the highlighted task. `c` creates a task. `a` adds checklist items. `s` prepares an agent and `o` opens a linked thread. `t` toggles list view. `r` reloads the board. Shift+Left or Shift+Right changes a single task's stage. Use `v` and movement keys for a range, then `p` to toggle pins or `y` to copy references and titles. Esc clears the range. Search followed by Enter focuses the first matching card even when the sidebar is a drawer.

**Conversations.** After `F6`, `G` highlights the latest message. Use `v` and `k` to extend the range. `y` copies visible messages and `q` quotes into an unsent draft. Linked context, hidden planning instructions, reasoning and tool results are excluded. `/` searches the conversation. In the thread list, Enter opens a thread. `v` selects a range. `p`, `u`, `m`, `s` and `y` pin, unpin, mark read, snooze or copy titles.

**Documents and shared issues.** The same document keys work in standalone [Spaces](spaces.md). On a shared board press `d` to open Docs. From a private board choose `task.docs`. Press `/` to search titles and bodies. Enter focuses the first result and another Enter opens it. Press `i` to edit the open page, `c` for a new page or `t` to return to Tasks. Ctrl/Cmd+S saves. Use a button or Tab to reach a control outside the tree. Unsubmitted edits keep the existing discard confirmation.

**Dialogs and menus.** In a task or thread form, F6 moves from a text field to the first button. Use j/k, h/l or gg/G to focus buttons, then Enter to activate. Use i to return to the field, / for a search field where present, and Tab for all controls. The help panel closes with Esc before the dialog. Specialized dialogs such as image annotation keep their own controls.

**Command palette and finders.** Type a query, then use Up/Down or F6 followed by j/k and gg/G. Enter opens the selected result. Press / to return to the query. If the selected result disappears during a refresh, choose another before continuing.

**Files.** In the file, buffer or recent picker, type to filter. F6 moves to the result list. Use j/k, gg/G and v to select a range, y to copy relative paths, and / to return to the query. Enter opens the current file. Esc clears the selection first.

**Design.** Use Space d and [compare proposals, prepare feedback and export Artifacts](rune-artifacts.md). In a recording, the command palette offers recording.mark, recording.draw, recording.keep and recording.stop when available. [Recording controls](rune-media.md) can also be mapped in Rune.

**Search scope.** The global finder uses the current project library and the general library. Private tasks cover local projects. Files come from the active session’s checkout. Open the desired thread first if no checkout is selected. Use the thread finder for transcript hits and archived threads. A dedicated destination finder cannot execute a similarly named command. The first 128 ranked results are shown. Use the shared board’s search for team data.

## Personal mappings

Inside `pub fn setup()` in [init.rn](rune.md), map action IDs from the [command table](../crates/saturn-rune/src/commands.rs). A custom sequence owns its prefix. A custom leader uses your own mappings instead of the default Space menu.

```rust
saturn::opt("keys.leader", "Ctrl+Space");
saturn::map("<leader>tt", "task.create");
saturn::map("<leader>td", "task.docs");
saturn::map("<leader>tr", "task.review");
saturn::map("<leader>fk", "focus:settings-keyboard");
saturn::map("Alt+Shift+K", "find.all");
```

To map another button, open its view and search for the control with Ctrl+Shift+H. Press F6 and y on a result with a focus ID to copy that ID. A focus mapping only moves focus to a matching control on screen. Press Enter to activate it. Choose stable keys such as settings-keyboard. Numbered keys can refer to a different item after a refresh. F6 and y in the command palette also copy built-in command IDs.

Set `saturn::opt("keys.navigation", false);` to opt out of plain navigation letters and Space in Saturn. Modifier shortcuts, the command palette and Tab remain available. A remote host cannot set your local shortcuts. Standalone Spaces does not execute personal scripts.

## Verify

Run from the repository root with Python, websockets, Xvfb, xdotool, Node or Bun, Git and a native graphics driver. Both scenarios use temporary homes, private displays and disposable repositories. The first uses a streaming agent fixture. The second explicitly requires an installed Codex CLI, routes its Responses requests to a loopback fixture and uses a temporary Codex home.

```sh
cargo build --locked -p saturn-daemon
cargo build --locked --manifest-path prototypes/rune/Cargo.toml --bin saturn-rune-demo
python3 -B prototypes/rune/bench/keyboard.py
python3 -B prototypes/rune/bench/keyboard_codex.py
```
