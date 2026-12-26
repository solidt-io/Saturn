# Saturn Hub, shared issues and personal workers

Host or join a Hub, share issues, pair a phone through one connection, place new chats automatically, and grant personal workers.

## Saturn Hub and shared issues

Open **Tasks › Docs** for private project pages. Open **Tasks › Shared tasks › Docs** for the team library. All member keys, including existing keys, can read, edit and delete team pages. See [Saturn Spaces](spaces.md) for standalone hosting, access control, backups, Markdown editing and linked tasks.

On the machine that will host the board, open **Settings › Environments › Host on this machine**. Name the organization and create a member key per person. This enables issues in the existing daemon and keeps its current listener. For remote use, publish only `/hub/issues` and `/hub/docs` behind HTTPS with POST and OPTIONS support and forward the Authorization header. Other machines can join under **Settings › Environments** with the HTTPS origin and their personal key. Plain HTTP is accepted only for loopback IPs.

Open **Tasks › Shared tasks**. Press **C** to create a ticket or **/** to search by id, title, description, member or label. Switch between a Kanban board and a compact list grouped by status. Drag a card between columns or change status in the dialog. With a card focused, use the arrows to navigate, **Enter** to edit and **Shift+Left/Right** to move it to the previous or next status. Filter by priority, assignee and label. Each column puts urgent issues first. Open **Activity** on an issue to see up to 100 recent saves, their authors, changed fields and status transitions. The Hub starts recording changes after the upgrade. The activity log omits earlier description text. The desktop checks for changes every five seconds while the board is visible and no issue is open.

Open a saved issue to post a comment, create a sub-issue, or prepare a session with the title and description. Review the project and prompt before starting the agent. Parent cards show direct sub-issue progress. The server rejects circular relationships. Comments have a server-assigned author and can be posted independently of open edits. **Refresh comments** preserves those edits. All members can read and edit all tickets. Conflicting saves fail. Copy your draft before reopening a stale issue. The local Markdown board remains separate.

On a paired phone, go to **Machines › Hub issues** on the hosting or joined daemon. Switch between a list and a horizontally scrolling Kanban board. Filter either view by label, priority or assignee and the list by stage. Create and edit issues, add sub-issues and post comments through the existing connection. Pull down to refresh the list. A paired phone uses its daemon’s identity on the shared board.

Each daemon hosts one organization or joins one. Disabling hosting keeps its database and keys. Revoke a member to invalidate their key. The host stores key digests. A joining daemon keeps its own key in its private state directory. Protect that directory and its backups.

**Keep machine tokens private.** They grant control over the user's daemon and shell. A member key grants access to the shared task and document endpoints. For two people on one physical server use two OS accounts, private homes, distinct daemon ports, separate checkouts and separate provider logins. Run each daemon as its owner. For example, Alice can host on port 43101 and Bob can run his daemon on port 43102 and join Alice’s Hub at `http://127.0.0.1:43101` with his member key. Do not pair each other's machines to share a board. Provision the accounts outside Saturn. Provider sign-in stays on the executing machine. A shared board grants no access to personal workers.

### One connection from your phone

Enable hosting on your own Hub, add your own machines under **Settings › Environments** and pair only that Hub to the phone. The Hub connects to each configured machine. Sessions and approvals still run there. Each direct pairing opens another socket, so remove old direct pairings while the machines are reachable to unregister their push endpoints. Update the daemons and Android app together. The Hub forwards approval and completion alerts to its registered devices and dismissals to Android. With updated daemons the Hub catches up after reconnecting. The source keeps only the last notification state per session in memory, up to 256 sessions, and replays events no older than 24 hours. Catch-up messages are generic. A new pairing or a restarted source only replays outstanding approvals. The Hub stores a cursor per machine, independently of private chat history. Delivery is best effort. A failed push request can be missed and an interruption during delivery can cause a repeat.

If a session machine disconnects while a chat is open on the phone, Saturn shows the saved Hub text with its timestamp or falls back to messages already in memory. Live controls return on reconnect. Unsent drafts stay in the open screen.

**Private chat history** is off by default. Enabling it copies the text of loaded remote conversations on connection and after completed turns. Copies in the Hub's SQLite database may include secrets. They omit tool events, reasoning and attachments. While the Hub is reachable, **Machines › Saved chats** shows the last copy and sync time even when the source is offline. Reconnecting refreshes chats still loaded on the source. **Include earlier chats** also reads saved Claude Code, Codex and pi files for unarchived Saturn chats on updated environments, without starting agents. Disabling that option stops future file imports and keeps existing copies. Disabling hosting pauses sync. Turning off private history deletes the Hub copies. Protect backups separately.

Open a saved conversation on desktop or mobile and choose **Delete Hub copy** to remove just that copy. The Hub keeps the session id in an exclusion list for this connection. The source conversation stays intact. Exclusions survive a restart and turning private history off and on. They are scoped to the machine name, address and pairing credential. If any of those change or you add the same machine twice, review private history before connecting. **Resume saving** allows sync again. Refresh saved chats after the source reconnects. Other open clients may still display previously loaded text until refreshed.

### Automatic placement for new desktop chats

In **Settings › Environments**, mark machines that normally stay powered on as **Always on**. This describes availability and leaves power settings unchanged. Turn off **Auto chats** to exclude a machine from automatic placement on this desktop. Each machine has its own chat limit (default four), optional CPU ceiling and minimum available RAM. These controls are independent of Personal worker grants.

In **New thread › Environment**, choose **Automatic** for all eligible online machines, **Always on only** for machines marked Always on, or a specific machine. Manual selection is the default. Saturn remembers automatic mode per project after a successful start. Manual selection bypasses automatic limits. Automatic mode requires a new worktree and a matching project, base branch, agent and model on an online machine. The destination uses its own branch revision. Local changes are not transferred. If no machine qualifies, the draft stays open. Side chats remain on their parent machine.

### Personal workers

On the Hub, open a top-level chat and choose **Session actions › Personal workers**. Select only your own environments. Choose a project, chat agent and model for each. Saving grants that chat permission to start jobs and read their answers until the Hub restarts, hosting is disabled, or you revoke access. Each remote project needs a Git checkout with a default branch. The worker starts in Ask mode in a new worktree on that branch. Uncommitted files and local branches do not transfer. A remote checkout may be at a different revision. Choose **Start from this session’s current commit** in the queue or set `sameCommit: true` on `worker_start` or `worker_enqueue` to pin the starting revision. Saturn records HEAD at submission and checks which approved repositories already have it. It does not push code or fetch missing commits. A pinned queue entry waits for a matching worker, even after the parent moves to another revision. Its short commit id appears in the queue.

**Settings › Environments** compares Linux CPU and available RAM over one hour, one day or one week. Under **Personal workers**, expand **Show resource history** on a worker to preview CPU and memory limits before saving. Dashed lines show limits within the chart range. Counts use recorded interval averages, which can hide short spikes. They exclude gaps and do not account for concurrent jobs or repository eligibility. Placement uses live capacity.

Each machine defaults to four active chats per grant. Choose a limit from 1 to 32. The count includes unrelated active chats and pending approvals. Set a CPU ceiling or minimum available memory to keep capacity free. A machine with a missing required measurement waits. CPU requires two readings on Linux. Measurements describe the host and do not reserve resources. Selection checks the machines in parallel, prefers the lowest fraction of the chat limit in use, then considers CPU and memory pressure and past assignments.

**Personal workers › Queue** accepts a brief for one machine or automatic selection. It holds up to 100 pending briefs per chat, each up to 64 KiB. Pending text is stored in the Hub’s local SQLite database. Protect the database and backups. Cancel a pending item to remove it. On dispatch the Hub clears the queued text and records the machine before contacting it. The remote session retains the brief. If the result is uncertain, check the remote machine before submitting again. The Hub never automatically repeats a claimed launch.

After restarting, changing access or disabling hosting, pending entries pause. Restore access to the same personal machines, projects, agents and models, then review and resume each job. Limits can be changed. A replaced machine credential requires a fresh submission. Revoking access leaves already started sessions running. Dismissing a record only removes it from the queue view. Open the remote session for approvals or interruptions.

**Allow follow-ups** is optional on each destination. It lets the approved parent send more messages to an idle job by its job id. The remote daemon checks that the original project and agent are still selected, that the chat uses Ask mode and that capacity is available. The limit includes worktrees still running setup. A waiting approval must be handled in the remote session. Revoke access to prevent further messages. A request already delivered may still run.

Choose **Check result** beside an accessible job to see its current status and answer. For completed or failed jobs on updated machines, Saturn also checks the current Git commit and flags uncommitted changes, including untracked files. **Refresh result** checks again. This is a snapshot of the worktree at inspection time. A clean worktree does not establish that the commit is pushed, reviewed or merged. A slow or missing checkout can leave Git details unavailable.

The parent agent can use these MCP tools while its grant is active.

| Tool | Purpose |
| --- | --- |
| `workers` | List approved destinations and limits |
| `worker_enqueue` | Queue an independent brief and return the job id immediately |
| `worker_queue` | Inspect queue status for this grant |
| `worker_start` | Start directly, optionally waiting up to 60 seconds for capacity |
| `worker_jobs` | Recover launched job ids and session links |
| `worker_send` | Send a follow-up to an idle worker in its original worktree when enabled |
| `worker_result` | Read progress, the final answer and available Git status from a launched session |

