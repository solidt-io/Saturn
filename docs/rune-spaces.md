# Tasks and Spaces in Rune

The standard desktop includes the [Tasks package](../packages/rune/tasks/plugin.toml). Open **Tasks** to use an existing Markdown board. No import or new account is required. A private board, a private document library and a shared organization use separate storage.

## Choose a workspace

- **Tasks → Docs** opens private pages for the selected project. **All projects** has its own general library. Opening **Linked docs** on a saved task filters that library to its pages. Save a new page there to link the two. Open the task from the page to return.
- **Settings → Environments → Hub and Spaces** lets you join an existing [Spaces server](spaces.md) or Saturn Hub using its origin and your own member key. Choose **Open shared tasks** or return through **Tasks → Shared tasks**. The private board remains available from the back arrow.
- To host on the primary daemon, set an organization name and choose **Enable hosting**. Create a key for each member and copy it before dismissing the invitation. Revocation clears that member's assignments. Hosting also enables the Hub relay for configured machines. Use the standalone server if you only want a team board and library.

Each member can read and modify all shared issues, pages and revisions. The member key grants no access to private projects, shell commands or machine RPC. Never put a machine token in the member field. The desktop uses its primary daemon for team requests. The [standalone Rune desktop and browser clients](../clients/spaces/README.md) connect directly to that same server using only their member keys.

## Work with shared issues

Switch between columns and the list. When focus is outside a text field, press `c` to start an issue or `/` to search. Filter by title or description, label, priority or assignee, including unassigned work. Drag an issue to a column, or focus it and use Shift+Left or Shift+Right. Open it to edit its parent, labels, priority, assignee, description and status. Save with Ctrl+S or the save button. Parent cards show progress across all their sub-issues, even while filtering. A saved issue shows discussion, activity and links to its children. **Refresh comments** preserves the current draft. Press Ctrl/Cmd+Enter to post a multiline comment. Choose **Add sub-issue** to create a child. **Prepare thread** puts the ticket text in a composer draft for review. It does not start an agent.

The open board checks for changes every five seconds when no issue is being edited. If a background check fails, the board keeps its last snapshot, displays a warning and tries again. Use **Refresh** to retry immediately. When another member changes the same issue, preserve your changes in a copy or reload their revision before retrying.

## Edit documents

1. Open **Docs** for the selected workspace or **Linked docs** on a saved issue. Search matches page titles and bodies after a brief pause. Press Enter to search immediately. Clear the query and linked-task filter to see the nested library again.
2. Start a blank page, a template or a child page. Choose a parent, attach a task or insert a link to another page in the same library. Links of the form `#page-12` resolve in the current library. **Copy link** on a joined server includes its origin for teammates.
3. Edit Markdown in write, preview or split mode. Use Ctrl/Cmd+B or Ctrl/Cmd+I to format selected text and Ctrl/Cmd+S to save. The draft footer shows a word count. Titles accept up to 512 UTF-8 bytes and page bodies up to 256 KiB. Preview is limited to 64 KiB or 1,000 lines. Editing and export keep the full text. The [Markdown controls](rune-rendering.md) also support formulas, expandable diagrams and copying a table as CSV, formatted text or an image.
4. To recover an older version, choose **History**, open the revision and select **Restore as draft**. Review the draft, then save to create a new revision. If another member saved first, your draft stays open. **Save a copy** creates a separate page. Refreshing the original requires confirmation before discarding edits.
5. For **Import Markdown** and **Export**, use **Browse** or type an absolute local path ending in `.md` or `.markdown`. Picking a file only fills the field. Confirm the transfer separately. Import starts a draft titled from the filename. Export writes the current Markdown body to a new file without overwriting existing files. History, membership and task metadata stay in the original library.

Page and issue drafts are held in memory. Save or export before quitting or disconnecting. A shared workspace change drops its cached pages, issue drafts and custom board views. Disconnecting or disabling a package leaves saved documents and team records in place.

## Replace or extend the planner

For a completely different interface and database, [replace Tasks with Shortlist](rune-packages.md#replace-tasks-without-migrating-its-data). It publishes a Rune panel at the existing Tasks destination and keeps an independent SQL schema. Disable both halves to return to the original board. The following example retains the document interface and changes how it is used.

The [Focus board example](../examples/rune/extensions/focus-board/) uses the public package interface. Copy its directory to `~/.config/saturn/extensions/focus-board` on the primary daemon, or to `$SATURN_HOME/config/extensions/focus-board` when using a private home.

1. Open **Settings → Plugins** in a live window. Find **Focus board** among available features. Use **Install**, inspect the grants and replacement declarations, and approve the preview.
2. In **Tasks**, choose **focus-board · Focus**. The example groups open work into **Now** and **Up next**. Run it again after changing filters to regroup the current snapshot. **Default** returns to the built-in layout.
3. Open a document and choose **focus-board · Add next step**. Inspect the proposal and select **Apply to draft**. The page changes on the server only after **Save**.
4. The example can keep the Tasks entry point working with the bundled Tasks package disabled. Re-enable Tasks and disable the example to return to the original provider. Disabling both removes the planner and its aliases. Restoring one makes the existing records available again.

The [manifest](../examples/rune/extensions/focus-board/plugin.toml) declares `views = ["tasks"]`, `replaces = ["tasks"]` and public aliases for private Markdown, document and shared issue operations. It requests write and delegation grants to cover those aliases, including `board.send`. For an add-on that only contributes commands, omit the replacement, view ownership and aliases. Request `commands.publish`, `ui.views` and the relevant read grants. Use `documents.read` for private data and `issues.read` for team data. Review the full package before granting wider access. A command with independent write grants can perform its own authorized operations.

### Command contract

Register commands in `entry.actions` with `saturn::command`, as in [actions.rn](../examples/rune/extensions/focus-board/actions.rn). The desktop invokes them through `packages.run` on user selection. It does not invoke them as part of drawing or polling. Input is capped at 240 KiB of serialized JSON including all fields.

| Context | Fields in `ctx.args` |
| --- | --- |
| Private project | `source: "private"` and `project: "project:<id>"`. The package workspace is the project ID. |
| All projects | `source: "private"` and `project: "general"` |
| Joined team | `source: "team"` and `expectedHub` set to the joined origin |
| Locally hosted team | `source: "team"` and `expectedHub: null` |

Keep the source and workspace with each reference. Private and shared pages can both have ID 1. The daemon checks the expected Hub before forwarding a team request and keeps credentials out of the action payload. The older protocol remains usable without the guard on daemons predating package support.

**Board views** use a command ID starting with `board.view.`. The extra `items` array contains up to 1,024 visible rows. Each row has a string `id`, a `title` shortened to 512 UTF-8 bytes, `status` and `priority`. Return one to 32 ordered groups with names up to 128 bytes. A view can omit rows, but each returned ID must occur in the input and appear at most once in the output.

```json
{"groups":[{"name":"Now","items":["1"]},{"name":"Later","items":[]}]}
```

**Document actions** start with `document.action.`. The additional `page` contains `id`, `version`, `parent`, `task`, `title` and `body`, including unsaved edits. Return a proposed `title`, `body` or both. The command result cannot replace the ID, task, parent or version. The desktop checks that the original draft, provider and workspace are still current before offering the change.

```json
{"body":"## Next step\n\n- [ ] Choose an owner"}
```

## Verification

Run the integrated tests from the repository root. The [Rune desktop build notes](../prototypes/rune/README.md) describe the Linux native test environment. See the [standalone test instructions](../clients/spaces/README.md#verify-the-clients) for the direct member clients, WebAssembly build and rollback test.

```sh
cargo build --locked -p saturn-spaces -p saturn-daemon -p saturn-cli
cargo test --locked -p saturn-hub -p saturn-spaces
cargo build --locked --manifest-path clients/spaces/Cargo.toml --target-dir prototypes/rune/target --bin saturn-spaces-desktop
cd prototypes/rune
cargo test --locked --bin saturn-rune-demo pages::
cargo build --locked --bin saturn-rune-demo
python3 -B bench/spaces.py --member target/debug/saturn-spaces-desktop --no-snapshots
```

The [native window test](../prototypes/rune/bench/spaces.py) uses a temporary daemon and two members of a separate local Spaces server. Alice uses Saturn and Bob uses standalone Spaces, each with a private X display and home directory. Omit `--no-snapshots` to capture both windows with ImageMagick 7. Omit `--member` to exercise the second member directly through the HTTP API. It covers hosting, joining, revocation, issue polling, same-ID private and shared pages, concurrent edits, revision recovery, links, Markdown transfer, a replacement planner and recovery after disabling both providers.
