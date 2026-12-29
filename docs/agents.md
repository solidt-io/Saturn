# Agents, chat and bots

Agent command templates, switching between chat and the agent's own CLI, delegation, extra Codex accounts, bots and the orchestrator.

## Agents

In the Rune desktop, **Settings → Providers** lists both agent commands and independently installed providers. [Set up the Mistral Vibe provider](rune-providers.md) to use the models in your Vibe account catalog, including DeepSeek when available. Choose **Mistral Vibe** for the app-server plugin or **vibe** for the original ACP connection. The same guide covers creating an adapter for another CLI.

Agents are command templates. `{prompt}` becomes a single argument, so quotes and shell characters are passed through unchanged. An empty `{model}` is dropped together with the flag before it.

```toml
# ~/.config/saturn/config.toml
[daemon]
port = 7317
name = "laptop"          # shown in usage; defaults to the hostname
# shell = "/bin/zsh"

[editor]
command = "nvim +{line} {file}"     # failures and `saturn open` use this, in a new tab

[agents.claude]
run = "claude --model {model} {prompt}"
models = ["opus", "sonnet", "fable", "haiku"]

[agents.aider]
run = "aider --model {model} --message {prompt}"
models = ["sonnet"]

disabled_agents = ["gemini"]
```

The built-in agents are claude, codex, pi, antigravity (`agy`), vibe (Mistral Vibe), cursor (`cursor-agent`), gemini and opencode. Vibe gets its model through `VIBE_ACTIVE_MODEL`, since its `--model` flag only applies to headless runs. **New thread** (Ctrl+Shift+N) opens in the main pane as one prompt card: the agent and model picker, Chat or Terminal, access and images sit in its toolbar, and the project and branch sit under it. The current branch works in the checkout, another branch in a worktree, and a new name creates the branch in a new worktree. Enter starts the session and Shift+Enter adds a line. The picker lists the agents saturnd finds on its PATH first and marks the rest as not installed, and a terminal session shows its exact command before it runs.

### Chat or terminal

The Codex model picker reads the reasoning levels advertised by each account's model cache. Choose **Persistent** under **Reasoning** on supported models such as `gpt-6.3-astra`. Saturn saves the level with the session and sends it on subsequent turns. Changing models clears incompatible choices.

Select **✦ Suggest next prompt** in a Claude Code or Codex chat to enable follow-up suggestions for that session. This uses the agent on the session's own machine and may consume extra plan quota. It starts off disabled and requires a provider version that supports predictions. The agent can return no suggestion.

With an empty draft, press **Tab** or **→** to accept a suggestion, **Esc** to dismiss it, or click the suggestion. On mobile, tap it or enter a single space in the empty field. Accepting puts the text in an editable draft. Only sending adds it to the conversation.

Claude Code, Codex, pi and the ACP agents below start as a chat by default: messages, streamed answers, collapsed tool calls and thinking, and an Allow / Always / Deny card when the agent asks before acting. **Ctrl+Shift+M**, the toggle in the session panel or "Open in terminal" under the input switches the same session to the agent's own CLI (`claude --resume <id>`, `codex resume <id>`, `pi --session <id>`), and back. The chat is rebuilt from the agent's own history each time, so whatever you did in the CLI shows up in the chat. The composer lets you choose the view and access mode. Pi's **Auto edits** allows built-in reads and edits inside the workspace. It asks before commands and other tools. **Ask first** also asks before edits. Claude and Codex have their own Auto policies. **Full access** skips Saturn's approval prompts (`--dangerously-skip-permissions`, `--dangerously-bypass-approvals-and-sandbox`).

The chat speaks the agents' structured protocols, not their screens. Claude runs as `claude -p --input-format stream-json --output-format stream-json` and the history is read from `~/.claude/projects/*/<id>.jsonl` (or `$CLAUDE_CONFIG_DIR`). Codex runs its threads in a shared app-server daemon that the CLI also uses, so Saturn connects to that (`codex app-server daemon start` prints its socket) rather than starting its own, which could not resume a thread the CLI had written to. An agent process is stopped after 15 idle minutes and started again on the next message.

**Session actions › Send to machine** starts a separate Ask first chat in a fresh destination worktree. Choose an online machine, project and agent, review the conversation text and add an instruction. Tools, image attachments, terminal processes and agent permissions stay on the original machine.

**Include Git history and working files** is available for a live source and matching Git origins. Select a destination branch for comparison. **Review Git snapshot** creates a temporary Git index and a sync commit if the working tree differs from HEAD. The original branch and staging area stay intact. The packed history includes local commits, and the snapshot records current working file contents, deletions and non-ignored new files. It does not preserve the staged/unstaged split. Review for secrets, unrelated edits and files in shared checkouts. Ignored untracked files, submodule contents and external Git LFS objects are excluded. The candidate history is limited to 2,048 commits per side when looking for a common base. Without a common base the full reachable history is sent. The preview lists up to 500 net changed paths, not every file in past commits. **Send and open chat** copies the pack directly through the desktop in 3 MiB chunks (512 MiB maximum, 30 minute expiry) and starts at the snapshot commit. No push is needed. Later edits require another snapshot.

**Running terminals** in the sidebar footer lists live terminal sessions, including shells hidden from the sidebar. Direct connections take precedence. With an owner connection to a Saturn Hub, you can also attach through that Hub to its configured online machines, without sharing their credentials with the client. A relayed terminal opens in a separate panel. Detach leaves the shell running on its original host. Connected users share the same shell, terminal dimensions and input. This requires an updated desktop and Hub.

Powering off a machine interrupts its active turn. After restart the chat is idle. Check its history and working tree before continuing. A network interruption alone may leave work running. With the source offline, use the text still visible in the open desktop app or open a saved conversation under thread history and choose **Send to machine**. Hub copies require private history to have synced earlier. If a launch loses its connection, inspect the destination before retrying.

**Switch agent** moves a running chat to another agent or model without starting over. The agent and model tag next to the input opens the picker; picking another agent stops the current one and continues on the new one, in the same session. The chat keeps one visible history across agents. Switching sends no message. With your next message, Saturn includes the earlier conversation as text context for a new agent, or just what a returning agent missed while away. Each agent keeps its own native thread. The agent sees the same picker as `switch_agent` on its MCP server, so an agent can also hand the whole conversation over itself. Switching needs a chat-capable agent; a terminal-only one is refused.

Images go in a chat by pasting, dropping or the paperclip next to the input, and in **New thread** when it opens as a chat. Saturn scales them to 2000 px on the long side before they leave the window (a GIF is sent as is), takes PNG, JPEG, GIF and WebP up to 5 MB and ten per message, and keeps them in `<data>/images` by content hash, so the chat shows them again after a restart. Claude gets them as base64 blocks, Codex as local files, and an ACP agent only if it says it takes images; otherwise the message is held back with a notice. A CLI in a terminal takes its prompt as text, so the terminal view has no images.

In a chat, select text to quote it or ask about it in a side chat. Type `@thread:` to find another conversation or drag a thread into your draft. Saturn asks before including that conversation in a message. The prompt stash saves text and attachments on this device. Existing chats also keep unsent drafts, attachments and queued messages locally. A recovered queue stays paused until you resume it.

To compare models, start a new chat in a new worktree on a specific machine. Choose the first model and effort, press **＋**, then choose the next. Check the models and run count before confirming. Each chat uses its own branch and worktree and can incur separate charges.

Right-click a thread to snooze it on this device. The agent continues working. Approvals, questions and failures bring the thread back early. Use the globe above the projects to filter by machine.

**Settings › Thread** decides how the chat behaves: send with Enter or Ctrl+Enter; what happens when you send while the agent works (**Queue** holds the message and sends it when the agent is done, **Steer** passes instructions to Pi and providers with steering support during the current turn and stops other agents before sending); whether tool calls and thinking start folded, open or hidden; the width of the conversation; whether a new session starts with the last agent, model and view or always the same ones; and whether archiving a running session asks first. Like appearance and machine icons, these live under `[app]` in this machine's `config.toml`, written by the app, so they travel with the config file:

```toml
[app]
send_key = "mod-enter"
while_busy = "steer"
tool_calls = "hidden"
```

A custom agent that is a wrapper around one of them can chat too, and a built-in one can be kept terminal-only:

```toml
[agents.mycodex]
run = "mycodex --model {model} {prompt}"
chat = "codex"            # or "claude"

[agents.claude]
chat = false
```

pi chats over its RPC mode (`pi --mode rpc`), one process per chat, and the conversation is reloaded from pi's own session. The model picker lists every model `pi --list-models` knows, local ones included, as `provider/model`, and reasoning sets pi's thinking level. Saturn's MCP server reaches pi through a small extension Saturn writes to its state dir, so pi can delegate like the others. pi has no sandbox or permission prompts of its own, so access does not change what it may do; dialogs from pi extensions such as a permission gate (`select`, `confirm`, `input`) show up in the chat as questions.

Gemini CLI, opencode and Vibe chat over the [Agent Client Protocol](https://agentclientprotocol.com) (`gemini --experimental-acp`, `opencode acp`, `vibe-acp`). Antigravity only runs as `agy` in a terminal, since Google does not allow other clients on its login. Saturn signs in with the agent's first login method, so log in once in its own CLI first. The conversation is reloaded with `session/load`, the model is set through the session's model option, and with Full access Saturn answers the agent's permission requests itself. The Terminal toggle needs a command that opens a conversation by id, which Saturn knows for opencode (`opencode --session {ref}`). Any other ACP agent can be added the same way:

```toml
[agents.myagent]
run = "myagent --model {model} {prompt}"
chat = "acp"
acp = "myagent acp"                     # default: "<binary> acp"
resume = "myagent --resume {ref}"       # optional; enables the Terminal toggle
```

Saturn also notices Claude Code or Codex running in any terminal, including one you typed into a plain shell, and which conversation it is on. Claude Code registers each running CLI in `~/.claude/sessions/<pid>.json`; Codex keeps no such registry, so Saturn takes the thread whose rollout in `~/.codex/sessions` was last written to from the CLI's folder since it started. The chat toggle appears once the agent has a conversation, and settling such a session uses the agent's own history instead of the screen.

### More than one Codex account

`home` gives an agent its own `CODEX_HOME`, and with it its own login. That is all a second account needs; the command and models are those of `codex` unless you set them:

```toml
[agents.codex-personal]
home = "~/.codex_personal"
```

Sign in once with `CODEX_HOME=~/.codex_personal codex login`. The account is then an agent like any other, in the picker, for **Switch agent** and `delegate`, and with its own limits on the Usage page.

A T3 Code shadow home works as it is. Its `sessions` folder links to the main home, so both accounts share threads and settings and only `auth.json` differs. The shared app-server daemon runs on the main account's login, so for such a home Saturn starts a private app-server, passes `--no-daemon` to the CLI and sets `CODEX_SQLITE_HOME` to the main home.

### Delegating to other agents

A chat can hand work to other agents without you opening more windows. Every chat gets Saturn's MCP server (`saturn mcp`) with tools for delegating and for the [board](tasks.md). The five for delegating: `delegate` starts another agent on a task and returns its id at once, `wait` returns its answer when it is done, `status` shows where tasks are, `send` writes a follow-up to one, and `stop` stops it. So you can ask Claude to "have Codex write the tests while you fix the parser", and it does. Two more help orchestration: `usage` shows how much of each supported provider's plan is spent, so an agent can check before it starts several delegates, and `switch_agent` hands this conversation over to another agent — see [Switch agent](#chat-or-terminal) above.

Each task is a chat session of its own, hidden from the sidebar and shown as a card in the chat that started it, with the agent, its status, the latest answer and Stop / Open. When a task's agent asks before acting, the Allow / Deny card shows up in that card, and `wait` tells the calling agent that it waits for you. A task works in the same folder as its caller, or in a worktree of its own when the caller gives a `branch`, and gets the caller's access setting. Tasks can start tasks two levels down, and archiving or settling a session archives its tasks with it. Only `SATURN_URL` and `SATURN_HOME` are passed to the MCP server; it reads the token from the state folder like the CLI does.

## Bots

Open **Bots** and choose the machine that should run the work. Pin individual bots to this desktop’s sidebar to open their latest available thread. The menu beside a pin opens its profile or removes the shortcut. **New bot** saves a name, a project (none for an [orchestrator](#orchestrator)), chat agent, optional model, instructions and editable memory on that machine. Memory is text you maintain. Each run includes it in the prompt, so keep credentials out of it. People with access to the machine can read and edit profiles. The agent provider receives the prompt and the thread retains it.

Enter a task and choose **Run bot**. The bot starts a new chat in the selected project's normal checkout using Ask permissions. It can edit files there. Open the latest thread to answer approvals or stop the agent. Older threads are listed in Projects or thread history. Deleting a bot removes its schedule and notes while preserving existing threads and their copies of the prompt.

**Manual** is the default. To repeat a task, save a default task and an interval. The first run is one interval after saving. The daemon checks every 30 seconds, waits while the latest run is busy and runs a missed interval once after restarting. Manual runs leave the schedule unchanged. Scheduled runs consume agent usage even with the apps closed. Choose Manual again to pause.

### Orchestrator

Turn on **Orchestrator for all sessions** to let a bot oversee your other chats. It belongs to no project: its own threads run in an empty folder in Saturn’s data directory, stay out of the project list and open from the bot, which is pinned to the sidebar when you create it. Saturn suggests the name J.A.R.V.I.S, which you can change. Create it on your Hub and its threads reach every connected machine. On a machine that is not a Hub it only reaches that machine. Ask it what needs your attention, have it start a chat in any project, send a message to an idle chat, stop one, or answer an approval or question. Terminal sessions are out of its reach.

Each action is prepared first and described to you. The daemon refuses to run it until you have written in the thread again, and discards it after 15 minutes. The agent still judges whether your reply was a yes. An approval is checked again before it is given, so a changed request needs a new confirmation. It can allow or deny once. Standing permission and secrets must be given in the chat itself. Chats it starts use Ask permissions and a new worktree unless you ask for the normal checkout.

The bot’s agent provider receives the text it reads from other chats. Access lasts while the bot exists with this setting on and covers its 30 latest threads. Continue in the latest thread to keep the conversation. **Run bot** starts a new one.

On mobile, use the bottom shortcuts for **Bots**, **Settled**, **Tasks**, **Review** and **Usage**. Tasks opens project boards with project creation, area filters, priorities, task editing and a link to shared Hub tasks. Review opens pull requests with discussion, commits, line-numbered diffs, reviewer requests and approval. Update the Hub before accessing these features through a relayed environment. Pair directly to manage bots or settle work on a machine. Relayed environments support Usage and chat. Under **Machines**, choose Dark, Light or System for the phone.

