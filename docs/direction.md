# Saturn direction

The Solid desktop runs in a Linux wry host. The Expo app
opens one connection per paired machine in packages/mobile/src/store.ts. Each
saturnd owns its sessions and push registrations. Keep direct mode working
throughout migration. Hub is a server setting in the existing app. A Hub hosts one organization with revocable member keys, a Kanban board and shared Markdown pages. [Spaces](spaces.md) can host the same board and pages independently.
When hosting is enabled the Hub connects to the owner's configured machines.
Pairing the phone to only that Hub multiplexes calls and events on one socket
and consolidates Android and iOS notifications under that pairing. The upstream
keeps one generic notification state per session for catch-up. The Hub stores
a cursor. Android supports UnifiedPush and iOS uses APNs with a provider key
on the paired daemon. APNs delivery still needs verification on a signed app. The optional private
history cache stores text from loaded chats on reconnect and after completed turns.
A separate opt-in reads earlier Claude Code, Codex and pi chats from the source
machine’s files without starting an agent. The owner can read saved copies from
Sessions on desktop and on mobile. Removing a copy and excluding future
sync is one SQLite transaction. The exclusion follows the current pairing
and blocks in-flight snapshots until the owner opts back in. When a remote machine goes offline, the
phone keeps the open draft and disables live controls.
CodeMirror 6, optional Vim bindings, a per-session editor pane, temporary
highlights and recording-to-chat are available in the desktop source.
The Hyprland recorder supports a window region or a display. Automatic
submissions prioritize stroke timestamps when choosing frames. Discarding a
recording removes the local file before upload.
Linux voice dictation shares the recording transcription code. Both support
Danish, English or automatic language detection. It can send
audio to the primary daemon or the active session machine and appends the
result to the editable chat draft. Mobile supports explicit server transcription and on-device Danish or English
where the native recognizer is available. The project canvas shares revisioned
HTML, CSS, element purposes and strokes with MCP. Paired tablets render the static preview under the sketch and edit purposes by element id.
Desktop and mobile can prepare an editable message referencing the shared
revision. Agents submit proposals for review or save directly. A project
retains 20 proposals and 50 earlier revisions. A proposal based on an older
revision can merge independent changes while concurrent edits to the same
field require review. The live design only changes on a version-checked save.
The Sessions page combines search and history. Selecting a session restores its
tiled or tabbed panes and editor buffers. Open tabs remain available across pages.
Plugins can mount panels for individual sessions through the pane API.
The desktop and phone share usage calculations. A mobile client reads plan
windows and token counts on the existing connection. Terminal reports use UTC
and group usage by day, provider and model. All three use the same bundled
reference prices. Custom prices stay on the desktop. Personal
worker grants let selected Hub chats launch jobs in remote worktrees. The scheduler checks active chat counts and optional CPU and memory thresholds.
An optional commit pin records the parent HEAD at submission. Only workers
that have that commit locally are eligible. Completed results can include the
current revision and a dirty flag. Follow-ups to idle workers require an
explicit grant per machine. The SQLite queue pauses on grant changes and restarts. A committed dispatch
requires manual investigation if the remote outcome is unknown. Hub issues
include priorities, comments, sub-issues, mobile editing and desktop agent drafts.
Both clients offer Kanban and list views. Every successful issue save records
an activity entry in the same transaction. The thread shows the last 100 entries.

The sections below include longer-term design targets.

### Personal accounts on shared hardware

Treat one environment as one daemon under a single OS account. A physical
host can run several environments on distinct ports. Every person uses a
private home, worktrees, agent config and provider login. Never let a member
select another person's OS user or share daemon tokens. Saturn must not run a
privileged account-switching service. A shared issue is data, never an
instruction that runs automatically under its assignee’s account.

Keep sign-in in the original vendor CLI. Never collect Claude OAuth tokens.
Before enabling distributed execution check the requested provider's terms,
the account owner, billing method and permission to run on the target.
Restrict personal jobs to their owner's environments. Use supported API or
cloud authentication for managed inference. Do not pool subscriptions or
route one person's requests through another person's quota. See
[Anthropic's authentication guidance](https://code.claude.com/docs/en/legal-and-compliance)
and [OpenAI's European terms](https://openai.com/policies/eu-terms-of-use/).


## First release test

Pair a laptop and a workstation to a self-hosted Hub. Pair a phone once. With
one foreground WebSocket, open both chats, even if the sessions have identical
local IDs. Disconnect the laptop. Show its last synced conversation with the
sync time and disable live controls. Continue chatting on the workstation.
Answer a workstation approval from desktop and clear it on the phone.
Reconnect the laptop and recover missed turns without a duplicate notification.
Restart the Hub during a run and verify the run continues. Repeat with a second
user who can see a shared ticket but cannot read either transcript.

### Build in this order

1. Give environments stable IDs and revocable pairing credentials. Have each
   daemon dial out over WSS. Start with a personal organization. Authenticate
   users separately. Derive organization, owner and environment on the server.
   Check membership and resource permissions on every read, subscription and
   command. Revoke active subscriptions when membership changes.
2. Persist a monotonically increasing revision alongside each source snapshot.
   Retry the same revision until acknowledged after commit. Send a ready
   ChatState at initial sync, reconciliation and turn boundaries. Never replace
   history with a loading state. Stream live deltas separately. A restored
   machine that lost revision state must re-pair under a fresh identity.
   The live relay currently stores only user and assistant text with explicit
   opt-in, using receipt times. Add redaction, retention, durable deletion
   tombstones and private attachment access before extending replication.
   Image IDs alone do not replicate images. Raw terminal sessions need a
   separate opt-in log policy. Never mirror terminal keystrokes.
3. Add a scoped session index and resumable event feed. Page history and
   subscribe to live output only for visible panes. Bound per-stream buffers
   so a noisy terminal cannot stall approvals. Start mobile with read-only
   history. Then route commands to the owning daemon with request IDs and
   deduplication there. Expire approvals and recheck them at the source.
4. Register devices once at the Hub. Commit push work with the event, deduplicate
   by source event and device, and collapse approval and dismissal by approval ID.
   Disable direct push for migrated devices. Use generic lock-screen text.
   Test background delivery independently on Android and iOS.

## Shared issues from day one

Ship Issues in the first shared release. The Hub owns organizations, invites,
memberships, projects, workflow states, issues, labels, comments and activity.
A project member can file an issue with a key like SAT-42, assign a teammate,
filter by label, switch list/board, move it by drag or command, and start an
agent in a selected repo. Link its PR and review before closing. A link to a
session grants no shell or chat access. Share selected excerpts explicitly.
Use version checks for concurrent edits and one permission path for UI and MCP.

Saturn already has BoardView, Markdown tasks, blockers, subtasks, PR tracking
and task MCP tools. Keep existing files usable. Preview an import with stable
source IDs, map statuses and preserve original files. Repeat imports must not
duplicate tickets. Solidt's apps/tasks and crates/tasks implement Notatis
Markdown, labels, priority, saved queries and ordered board states. Use its
FORMAT.md as a second import contract. Test both formats with fixtures before
migrating. Defer subscription billing.

## The session is the workspace

Keep the existing chat and xterm. Store tabs, split trees, ratios, focused leaf,
open files, cursor and scroll per user, environment, session and device class.
Leaf IDs point to live resources. Switching sessions hides panes without killing
PTYs. On restore, show unavailable resources with reconnect or close actions.
Keep unsaved buffers local and detect conflicting remote saves.

Start with chat left and editor right. Split below for a terminal, move focus
and swap panes by direction, then switch away and back. Test the same sequence
with menus, drag handles and shortcuts. Register each action once for buttons,
palette, help and rebinding. Scope keys to the focused pane and preserve shell
and editor input. Extend the CodeMirror 6 pane with file navigation and multiple buffers. Test
normal, insert, visual, motions, registers, undo and Danish keyboard input.
Send a selected range with path, revision and question to the owning agent.
Offer actual Neovim in a terminal for personal config and plugins.

Keep existing plugin hooks and bundled themes. Inventory local extensions
before promotion to built-ins. Expose pane factories, commands and theme tokens.
Require explicit trust for executable extensions. Organization membership
alone must never install code on a member's machine.

## Distributed delegation

Extend the existing delegate, status, wait, send and stop MCP tools. The parent
stays on its machine. The Hub matches jobs to permitted environments advertising
repo, base commit, agent, model, tools and free slots. Reserve CPU and memory
headroom and enforce per-provider concurrency limits. With ten jobs and four
slots, queue six. Run each in its own worktree. Return a summary, test results
and a commit or patch. The parent reviews integration conflicts. Never assume
uncommitted files exist remotely. Reconcile lost leases before retrying work
with side effects. Keep provider credentials on the executing machine.

## Recording, design and speech

- Bind Record for agent to the starting session. Pick screen or window and mic.
  On Linux prototype portal capture and PipeWire first. Verify overlay placement
  and input interception under Hyprland. Offer an annotated preview where
  global overlays are unavailable. A bottom toolbar switches between click-through,
  ten-second highlights and persistent drawing that consumes pointer events.
  Composite time-stamped strokes into captured frames exactly once, including
  window-only capture. Stop by key or button and send to the original agent.
  Cancel discards. Retry failed delivery with a visible expiry. Delete temporary
  media after acknowledgement or expiry.
- Default to timestamped speech and selected annotated frames around gestures
  and scene changes. Use raw video only when the actual agent adapter accepts
  it. Test that “this button” resolves to the frame with the circle still visible.
- Share a revisioned design document between desktop, tablet and MCP clients.
  Store stylus paths in canvas coordinates and HTML/CSS in a sandboxed preview
  with network and host access disabled. Keep purpose, expected action and
  states keyed by stable element IDs. Flag orphaned notes after edits.
  Evaluate Solidt Ink's stroke geometry and shape recognition. Give agents
  scoped tools to read a revision, inspect selection and intent, propose a patch
  and render a preview. Reject stale writes. Test two agents editing one button.
- Use one speech interface for dictation and recordings. Insert dictation into
  an editable draft. Offer on-device or explicit server processing. Check locale
  and offline availability at runtime. Never silently upload audio. Benchmark
  Danish with English code identifiers, latency and punctuation on both phones.
