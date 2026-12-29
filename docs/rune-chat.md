# Starting and planning work in Rune

**New thread** sends each operation to the daemon that owns the selected project. The installed agents, model labels, reasoning options and access levels come from that machine. Packaged providers such as Vibe use Chat. The adapter and credentials stay on the host.

| Mode | What happens when you start |
| --- | --- |
| Chat | `compose.start` opens a conversation with the selected model and access. |
| Terminal | Saturn previews the configured CLI invocation, then sends `compose.start` with `view = "terminal"` when you start it. |
| Plan | `compose.plan` requests a read-only planning turn using Claude, Codex or Pi. The selected session access is preserved for subsequent work. |

In a Git repository, choose **New worktree** and a base branch, or **Current checkout** and a branch. If the selected folder reports neither a current branch nor any available branches, Saturn shows **Current folder** and skips branch arguments. **Check again** retries the probe. Moving back to a Git repository keeps the preferred worktree setting. A failed or pending probe cannot silently authorize work in the current folder.

Terminal preview calls `compose.preview` after 120 ms without an edit. It sends the draft to the selected host so Saturn can display its real CLI arguments. No process starts until you choose **Start terminal**. A model, host, permission or prompt change invalidates the previous result. The preview shows the first 4 KiB of a long command. **Copy command** copies the entire display string, including the prompt and any session placeholders.

## Review a plan

Choose **Plan** in a new thread, or use the **Plan** toggle by the message field. The daemon applies its planning policy to the turn. Saturn displays a proposal only for an assistant reply whose ID corresponds to a plan in `chat.turns`. A Markdown heading in a regular answer cannot activate plan controls. Reopening an eligible chat uses the latest recorded mode until you make an explicit choice.

- **Collapse** shows the first ten nonblank lines of a long plan. **Copy plan** copies the original Markdown.
- **Save to workspace** asks before creating a Markdown file in the session directory. For a worktree this is the worktree directory. For a remote connection the file lives on that machine. The host enforces the 512 KiB limit, writable session and new filename through `chat.savePlan`.
- **Download .md** opens a local save dialog. Both destinations preserve existing files. A title such as “Sæt Øst Åben” suggests `saet-ost-aben.md`. A plan with no heading suggests `plan.md`.
- **Revise** appends the plan and an editable request for changes. It keeps Plan on.
- **Implement plan** appends an editable implementation prompt and turns Plan off. Review the text and access before sending. Both actions preserve the existing draft and attachments.

With an empty message field, press Up to recall a previous prompt. Down moves forward and clears the field after the newest entry. Editing a recalled prompt returns the arrow keys to normal text navigation. Consecutive duplicates appear once. The planning instructions added by the daemon stay out of displayed user messages, copies and recalls.

## Recover files and branch the conversation

Expand **Changes during this turn** and a file to review its patch. **Undo change** and **Redo change** require confirmation and compare the file with the recorded revision. Changes from another editor during the captured turn are included. A later modification prevents the restore. A new untracked file can be removed. Deleted files, incomplete or unavailable patches and read-only sessions have no restore button.

Hover over a prompt and choose **Rewind to prompt**. **Rewind chat** creates another conversation with the earlier history and puts the selected text into its composer as a draft. Reattach any files or images. **Fork from reply** includes that reply in the new conversation. Both paths keep the original conversation.

Type `/clear` in a main chat to stage a fresh conversation in the same workspace for your next message without sharing earlier turns, or choose **Keep current chat** to cancel. In a side chat, choose **Handoff** or type `/handoff` to review a frozen snapshot of messages and append only the selected excerpts to the main chat's existing draft without sending automatically.

When every turn back to the selected prompt has a complete checkpoint, **Review files** lists the affected paths. **Rewind files** verifies the current suffix of the conversation and the file revision chain. On daemons advertising `chat.rewindBranch`, the daemon performs the restore and branch under one chat lifecycle lock, including rollback on a branch error. Review the workspace if a failure interrupts rollback. Older daemons retain text-only branching. An unanswered request is never replayed automatically.

## Attach files and annotate images

Paste into **New thread** or the active chat with Ctrl+V or Cmd+V. You can also drop files or choose **Attach**. An ordinary text paste still edits the prompt. Attachments stay with the selected draft until you submit it. Changing the project clears the file list. Restart recovery restores prompt text and asks you to reattach local files.

Click a thumbnail for a larger view or choose its pencil to edit a still. Press **D** to draw, **A** for arrows, **B** for boxes, **M** for an opaque black rectangle, **T** to type a label and **E** to erase the mark under the pointer. The color swatches, hex field and brush width apply to new marks. Select **Undo** or **Redo** or press Ctrl+Z and Ctrl+Shift+Z outside a text field. On macOS use Cmd. **Apply to attachment** replaces the pending picture with a PNG in memory. The original workspace file stays unchanged. Cancel or Escape discards the markup.

Saturn accepts up to ten attachments, 1 GiB of ordinary files and 5 MiB per encoded image. The combined encoded images must fit the transport message. Large PNG, JPEG and WebP stills are reduced to a 2,000-pixel longest side, with a JPEG fallback for files still over the limit. The source decoder accepts files up to 32 MiB and 24 megapixels. GIFs retain the original animation and have no edit button. The terminal composer accepts ordinary files. Choose a chat model with image support to send pictures.

A staged file uploads in 2 MiB chunks. Use **Cancel** while preparing or uploading to retain your draft. After interruption, **Edit** moves the queued message and files back to an empty composer. **Send now** starts a fresh upload. When the final send is unconfirmed, check the conversation before retrying. Reconnection does not resend a held message.

## Pictures in replies

Local Markdown images load on the machine that owns the active conversation. Automatic previews require `images.workspace` and are limited to ordinary files inside the workspace. Explicitly open paths outside the workspace or on older daemons. Web images are links. The client never fetches a remote picture on receipt of a message. Click a preview for a larger view and press Escape to return.

## Usage and retries

The context indicator reflects the current conversation. At 85% it highlights the option to compact when the driver supports it. Compaction requires confirmation and can use tokens or omit details.

A provider usage limit has a separate **Limited** status. Each daemon supplies its own initial `chat.limited` list and subsequent events. A fresh event wins over a late initial response. A reconnect refreshes the list. Auto-resume is off by default. **Resume once** and **Night mode · repeat** use the daemon's `chat.resume` settings. The displayed reset or retry time uses the local timezone. The daemon can estimate this time when a provider omits its reset date.

## Verification

Run the following from the repository root in the [native Linux test environment](../prototypes/rune/README.md).

```sh
cargo build --locked --bin saturnd
cd prototypes/rune
cargo test --locked --bin saturn-rune-demo
cargo build --locked --bin saturn-rune-demo
python3 -B bench/plans.py
python3 -B bench/rewind.py
python3 -B bench/images.py
```

[The live test](../prototypes/rune/bench/plans.py) uses a private X display, temporary Git and plain folders, a real local daemon and [the legacy CLI fixture](../tests/fake-claude.mjs) through Node or Bun. It checks the terminal preview against the daemon, verifies the read-only CLI arguments, saves a plan without overwriting a file, prepares and sends an implementation, observes a tracked change and reconnects while limited. No model account is required. The local file writer has a separate no-overwrite test. The system save dialog still needs OS-specific interaction testing.

[The image test](../prototypes/rune/bench/images.py) also needs Pillow and python-xlib. It owns a clipboard on a private Xvfb display, verifies annotation pixels against the PNG returned by the daemon, exercises workspace image previews and interrupts a multi-part upload on a loopback test server. Pass `--no-snapshots` to skip ImageMagick.
