# Saturn

A terminal-first, keyboard-driven workspace for coding agents. Sessions are real terminals running the agent's own CLI (Claude Code, Codex, pi, Gemini, opencode or anything else), grouped by project and branch. Claude Code, Codex and pi sessions can also be shown as a chat, and switch to their CLI and back on the same conversation. Tests and commands are read from the files the repo already has (package.json, justfile, Makefile, composer.json and so on), and test failures link straight to `file:line` in your editor.

Saturn has two parts:

- **saturnd** is a small headless daemon. It owns the PTYs, git worktrees, test runs, usage polling and the wiki schedule. Sessions keep running when the window closes. You can run it on a server and connect from elsewhere.
- **Saturn desktop** is a lean Solid + xterm.js client in a small Rust host ([wry](https://github.com/tauri-apps/wry) + tao) around the system WebKitGTK, instead of a bundled Chromium. It talks to saturnd over a WebSocket, and so does the `saturn` CLI. The desktop host is Linux only for now.

saturnd, the CLI and the desktop host are Rust; the UI is TypeScript.

```
crates/
  saturn-base/      protocol types, paths, config, git, images
  saturn-chat/      chat drivers for Claude Code, Codex, pi and ACP agents
  saturn-forge/     GitHub/Forgejo and plan usage
  saturn-repo/      saturn.toml and detection, test runs, compose services, logs
  saturn-tools/     settle, wiki, keybindings
  saturn-daemon/    saturnd: sessions, PTYs, sqlite, the WebSocket server
  saturn-cli/       the saturn CLI, its client and the MCP server
  saturn-desktop/   the desktop host
packages/
  protocol/   shared types, RPC method map, WebSocket client for the UI
  desktop/    Solid renderer (src/) and its e2e tests
tests/        black-box tests that drive the built saturnd and saturn over the wire, and the fake agents they use
```

## Running it

Building needs Rust (cargo), WebKitGTK 4.1 and libsoup 3 for the desktop host, and [Bun](https://bun.sh) 1.4 or newer for the UI. Nothing needs Bun at runtime.

```sh
nix develop          # optional on NixOS: cargo, bun and the WebKitGTK libraries
bun install
bun desktop          # builds the UI, saturnd and the host, and starts the app; it starts saturnd if it isn't running
```

The host serves the UI from `SATURN_UI`, from `share/saturn/ui` next to its binary or from this checkout's `packages/desktop/dist`. It starts the `saturnd` next to its own binary, or `SATURN_DAEMON`. `SATURN_DEV_URL` points it at a Vite dev server.

To install it for yourself on Linux, run `scripts/install.sh` from the checkout, and again after pulling. It builds the binaries into `~/.local/share/saturn/app` and the UI into `~/.local/share/saturn/ui`, puts `saturn` and `saturn-desktop` in `~/.local/bin`, adds Saturn to the app menu and enables `saturnd.service` as a systemd user unit. Running it again leaves a running saturnd alone; `systemctl --user restart saturnd` switches when you are ready, and brings the running terminals back. On NixOS the script runs itself inside `nix develop` and links the flake's `saturn` package, so the binaries and the WebKitGTK they load survive a garbage collection.

### Updating

Once installed, Saturn updates itself from GitHub, but only when you ask. The **Updates** button next to Settings in the sidebar shows, for this machine and every machine under Settings › Environments, which build runs, what is new on its channel, and the agent CLIs with a newer version. A dot on the button means something can be updated. saturnd looks once an hour.

```sh
saturn update                  # which build runs, and what is new on its channel
saturn update nightly          # or stable, main, pr 12, branch my-feature
saturn update --rollback       # back to the install before the last one
saturn update --agent claude   # an agent CLI's own update (claude update, codex update, pi update self, …)
```

An update keeps a checkout in `~/.local/share/saturn/src`, checks out the channel's commit, runs its `scripts/install.sh` and restarts saturnd; terminals and chats come back after the restart. The install before it stays as `app.prev` for `--rollback`. The channel is saved in config.toml:

```toml
[update]
channel = "nightly"   # stable (newest v* tag), nightly (main once CI has built it), main, "pr:12" or "branch:name"
repo = "https://github.com/solidt-io/Saturn.git"
agents = true         # also look for newer agent CLIs
```

Agent CLIs installed through Nix are only reported, since your Nix config decides their version.

The Nightly workflow builds main with Nix every night and moves the `nightly` tag there once CI has passed on it; a pull request labelled `preview` is built the same way, for `saturn update pr <n>`. With a Cachix cache (the `CACHIX_NAME` variable and `CACHIX_AUTH_TOKEN` secret on the repo, and the cache as a substituter on each machine), an update downloads the build instead of compiling it:

```nix
nix.settings.extra-substituters = [ "https://<name>.cachix.org" ];
nix.settings.extra-trusted-public-keys = [ "<name>.cachix.org-1:…" ];
```

Only the CLI and daemon:

```sh
saturn daemon                 # foreground
saturn add ~/dev/my-app       # add a project (several folders = several repos)
saturn shell                  # open a shell session
saturn new -a claude "fix the flaky login test"
saturn ls
saturn search rate limit
saturn status
```

From a checkout without installing, `bun saturn …` runs the same through cargo.

### Headless on a server

saturnd listens on `127.0.0.1:7317` by default and requires a token, which is generated in `~/.local/state/saturn/token` (mode 0600). A systemd user unit looks like this:

```ini
# ~/.config/systemd/user/saturnd.service
[Unit]
Description=Saturn daemon

[Service]
ExecStart=%h/.local/share/saturn/app/bin/saturnd
KillMode=mixed
Restart=on-failure

[Install]
WantedBy=default.target
```

```sh
systemctl --user enable --now saturnd
loginctl enable-linger $USER     # keep it running after you log out
```

To use it from another machine, keep the daemon on localhost and connect through an SSH tunnel. The tunnel encrypts the WebSocket connection. Treat the token like an SSH credential because it grants shell access as the user running saturnd.

```sh
ssh -N -L 7318:127.0.0.1:7317 server &
ssh server 'saturn token'
SATURN_URL=ws://127.0.0.1:7318 SATURN_TOKEN=... saturn-desktop
SATURN_URL=ws://127.0.0.1:7318 SATURN_TOKEN=... saturn ls
```

On Tailscale, use the server's Tailscale name or IP as the SSH destination. Keep the daemon port off the public internet.

To see several machines at once, keep the desktop on your own daemon and add the others under **Settings › Environments**: a name, the address and the token `saturn token` prints there. Their projects and sessions show in the same sidebar, marked with the machine's icon, and new sessions in those projects start on that machine. The list shows which are connected and which Saturn version each runs, with a warning when it differs from this one; click the machine in the sidebar footer for a quick look and to pick another icon. Adding one saves its token to `<config>/machines/<name>.token` (mode 0600) and writes the same table you could write by hand:

```toml
[machines.odin]
url = "ws://127.0.0.1:7318"
token_file = "~/.config/saturn/odin.token"   # or token = "..."
icon = "🛰️"
```

The board, forge, wiki and keys stay on your own daemon.

### On the phone

`packages/mobile` is a phone app, built with Expo and React Native, for the chats on your machines. It lists the sessions with what each is doing, follows a chat live, answers approvals, sends messages (a message waits while the agent works, as on the desktop), stops the agent and starts a new chat in a project. Terminal sessions show in the list but open on the desktop, since the phone has no terminal; a Claude or Codex CLI can be opened as a chat from there.

The phone connects directly to saturnd. Bind the daemon to the server's Tailscale IP and restrict access to port 7317 to your devices in the tailnet's access rules. The phone uses a plain WebSocket inside the encrypted tailnet connection.

```toml
[daemon]
host = "100.x.y.z"
```

Then open **Settings › Phone** in the desktop app, or run `saturn pair` on that machine. Both show a QR code that the app scans, and the same `saturn://pair` link to open on the phone. Both contain the daemon token, so keep them private. Use `--url ws://100.x.y.z:7317` to override the address from config.toml. The app saves the token in the phone's secure storage. Use **Machines** to list or forget paired machines.

```sh
nix develop .#mobile             # the Android SDK, NDK and JDK the build needs
cd packages/mobile
bunx expo prebuild --platform android
cd android && ./gradlew assembleDebug    # app/build/outputs/apk/debug/app-debug.apk
bun run start                    # Metro for the development build, from packages/mobile
```

Outside Nix, `bun run android` in `packages/mobile` builds and installs it with your own Android SDK. iOS needs a Mac: `bun run ios`.

#### Notifications

On Android the app can tell you when a chat waits for an approval and when it finishes a turn, while the app is closed. It uses [UnifiedPush](https://unifiedpush.org), so no Google account or Saturn server is involved: a distributor app on the phone keeps one connection to a push server, and saturnd posts to that server.

1. Install a distributor, such as the [ntfy app](https://ntfy.sh) (F-Droid or Play). Point it at your own ntfy server under **Settings → Default server**, or keep ntfy.sh. Allow it to run in the background when it asks, or messages wait until it is opened.
2. In Saturn, **Machines → Notifications** turns them on and picks what to hear about. Each paired machine registers the phone by itself the next time it connects, and **Send a test** shows that the path works.

saturnd encrypts each message for the phone (RFC 8291) and signs it with its own VAPID key (RFC 8292), so the push server only sees ciphertext. The key and the registered phones are kept in `state/push.json`. A notification opens its chat, goes away when the approval is answered elsewhere, and is not shown while the app is open. Delegated tasks report to the chat that started them, not to the phone. Notifications on iPhone are not built yet.

### Sync

Each machine keeps its own settings, so a machine you sit at now and then does not get in the way of the one you use every day. **Sync** in Environments copies them from this machine to the ones you pick: the app's settings (`[app]`: appearance, Thread, machine icons), shortcuts (`keys.toml`), and plugins and themes (the plugins folder and `[plugins]`). **Sync now** copies once; **Keep in sync** sends each change made here a moment later, and catches up a machine that was offline when it is back. Only changes are sent, so a machine that starts with older settings does not overwrite the others, and a machine that already has the same writes nothing, which keeps two machines that sync to each other from echoing. Plugin files are added or replaced, never deleted, and the sync settings themselves (`sync_*`) stay on each machine. Saturn on the other machine needs the same version or newer.

## Tests and commands

Saturn reads what the repo already describes, so there is nothing new to keep in sync:

- scripts in every `package.json`: the root, workspace members (`workspaces` or `pnpm-workspace.yaml`) and folders up to two levels down with their own manifest, such as `e2e/` or `apps/web/`
- `deno.json` tasks, `justfile` and `Makefile` recipes, `composer.json` scripts
- `phpunit.xml`, `Cargo.toml`, `go.mod` and `pyproject.toml` when no script runs their tests

A script counts as a test when its name is `test`, `tests`, `e2e` or `spec`, starts with one of them and a colon (`test:unit`, `e2e:smoke`) or ends in `:test` or `:e2e`. Watch, UI, debug and dev variants (`test:watch`, `test:ui`, `e2e:headed`) are left out of tests and stay commands. Scripts in a subfolder are named after it, like `e2e/test:runtime`, and run inside that folder with the package manager its lockfile points at.

Setup for new worktrees is detected the same way: the right install command for each lockfile (`pnpm install --frozen-lockfile`, `npm ci`, `composer install`, `uv sync` and so on) and `cp -n .env.example .env`.

saturnd takes its environment from your login shell, read the way a terminal reads it (rc files included), when it starts, and adds the usual per-user tool dirs such as `~/.bun/bin`, `~/.cargo/bin` and `/opt/homebrew/bin` that exist. That way setup, terminals and chats find the same tools as your terminal, even when saturnd was started by a launcher or systemd. A failed setup step shows the last lines of its output in the chat.

Tests run with `CI=1`. When a script is a single vitest, Playwright, pytest or phpunit call, Saturn adds a JUnit reporter for that run and reads exact `file:line` locations from it. For anything else (`a && b`, custom runners) it reads the summary line and `file:line` locations from the output. Only files inside the repo are linked, and anything in `node_modules` is skipped. Inside a session, `saturn test e2e/test` runs the same test from the terminal.

### saturn.toml (optional)

You only need a `saturn.toml` to change what was detected. **Override in saturn.toml** in the session panel (or `saturn config suggest`) opens a commented template.

```toml
setup = ["pnpm install", "pnpm db:migrate"]   # replaces the detected setup
hide = ["e2e/test:debug-auth", "lint:fix"]     # drop detected entries

[commands]
dev = "pnpm dev --port 4000"                   # same name overrides the detected one

[tests.e2e]
run = "pnpm playwright test --project=chromium"
dir = "e2e"                                    # run inside a subfolder
report = "results.xml"                         # read this JUnit file instead of the output

[services]
compose = "compose.e2e.yml"
```

`saturn.local.toml` overrides `saturn.toml` and is gitignored, which suits personal ports and flags.

## Projects, branches and worktrees

A project is one or more folders, such as an app plus its infra repo. **Add project** (the + next to Projects) takes folders already on the machine, or clones a git repo: search your GitHub and Forgejo repos, or paste any URL (`https://…`, `git@host:owner/repo.git`, `file://…`) or a GitHub `owner/name`. It is cloned into `forge.clone_dir`, `~/dev` by default. GitHub repos go through `gh` when a GitHub account is set up, so private ones clone with its login; other URLs use plain `git clone` with your SSH keys and credential helper. Pasting a repo that is already cloned there just adds it. A session on the repo's current branch runs in the folder itself. A session on another branch gets a git worktree under `~/.local/share/saturn/worktrees/…`: Saturn creates the branch if it doesn't exist and runs `setup` there. The worktree path stays out of view, and the UI shows only project and branch.

## Agents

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

The built-in agents are claude, codex, pi, antigravity (`agy`), vibe (Mistral Vibe), cursor (`cursor-agent`), gemini and opencode. Vibe gets its model through `VIBE_ACTIVE_MODEL`, since its `--model` flag only applies to headless runs. **New session** (Ctrl+Shift+N) opens in the main pane as one prompt card: the agent and model picker, Chat or Terminal, access and images sit in its toolbar, and the project and branch sit under it. The current branch works in the checkout, another branch in a worktree, and a new name creates the branch in a new worktree. Enter starts the session and Shift+Enter adds a line. The picker lists the agents saturnd finds on its PATH first and marks the rest as not installed, and a terminal session shows its exact command before it runs.

### Chat or terminal

Claude Code, Codex, pi and the ACP agents below start as a chat by default: messages, streamed answers, collapsed tool calls and thinking, and an Allow / Always / Deny card when the agent asks before acting. **Ctrl+Shift+M**, the toggle in the session panel or "Open in terminal" under the input switches the same session to the agent's own CLI (`claude --resume <id>`, `codex resume <id>`, `pi --session <id>`), and back. The chat is rebuilt from the agent's own history each time, so whatever you did in the CLI shows up in the chat. The composer has the choice of view and of access: **Ask first** or **Full access** (`--dangerously-skip-permissions`, `--dangerously-bypass-approvals-and-sandbox`).

The chat speaks the agents' structured protocols, not their screens. Claude runs as `claude -p --input-format stream-json --output-format stream-json` and the history is read from `~/.claude/projects/*/<id>.jsonl` (or `$CLAUDE_CONFIG_DIR`). Codex runs its threads in a shared app-server daemon that the CLI also uses, so Saturn connects to that (`codex app-server daemon start` prints its socket) rather than starting its own, which could not resume a thread the CLI had written to. An agent process is stopped after 15 idle minutes and started again on the next message.

**Switch agent** moves a running chat to another agent or model without starting over. The agent and model tag next to the input opens the picker; picking another agent stops the current one and continues on the new one, in the same session. Every agent keeps its own thread on the session, so switching back to one resumes exactly where it left off instead of replaying anything. The first switch to an agent that has no thread yet carries the conversation over: the transcript so far goes in as the new agent's first message, with an instruction to acknowledge and continue. The agent sees the same picker as `switch_agent` on its MCP server, so an agent can also hand the whole conversation over itself. Switching needs a chat-capable agent; a terminal-only one is refused.

Images go in a chat by pasting, dropping or the paperclip next to the input, and in **New session** when it opens as a chat. Saturn scales them to 2000 px on the long side before they leave the window (a GIF is sent as is), takes PNG, JPEG, GIF and WebP up to 5 MB and ten per message, and keeps them in `<data>/images` by content hash, so the chat shows them again after a restart. Claude gets them as base64 blocks, Codex as local files, and an ACP agent only if it says it takes images; otherwise the message is held back with a notice. A CLI in a terminal takes its prompt as text, so the terminal view has no images.

**Settings › Thread** decides how the chat behaves: send with Enter or Ctrl+Enter; what happens when you send while the agent works (**Queue** holds the message and sends it when the agent is done, **Steer** stops the agent and sends it right after); whether tool calls and thinking start folded, open or hidden; the width of the conversation; whether a new session starts with the last agent, model and view or always the same ones; and whether archiving a running session asks first. Like appearance and machine icons, these live under `[app]` in this machine's `config.toml`, written by the app, so they travel with the config file:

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

### Delegating to other agents

A chat can hand work to other agents without you opening more windows. Every chat gets Saturn's MCP server (`saturn mcp`) with tools for delegating and for the [board](#board). The five for delegating: `delegate` starts another agent on a task and returns its id at once, `wait` returns its answer when it is done, `status` shows where tasks are, `send` writes a follow-up to one, and `stop` stops it. So you can ask Claude to "have Codex write the tests while you fix the parser", and it does. Two more help orchestration: `usage` shows how much of every provider's plan is spent, so an agent can check before it starts several delegates, and `switch_agent` hands this conversation over to another agent — see [Switch agent](#chat-or-terminal) above.

Each task is a chat session of its own, hidden from the sidebar and shown as a card in the chat that started it, with the agent, its status, the latest answer and Stop / Open. When a task's agent asks before acting, the Allow / Deny card shows up in that card, and `wait` tells the calling agent that it waits for you. A task works in the same folder as its caller, or in a worktree of its own when the caller gives a `branch`, and gets the caller's access setting. Tasks can start tasks two levels down, and archiving or settling a session archives its tasks with it. Only `SATURN_URL` and `SATURN_HOME` are passed to the MCP server; it reads the token from the state folder like the CLI does.

## Board

The **Board** keeps track of tasks per project, for work that spans repos or has to wait for something else first. Each task is a markdown file in the wiki, `projects/<project>/tasks/<task>.md` (or under Saturn's data folder when no wiki is set up), so you can also edit it in your editor:

```markdown
---
status: doing
blocked_by: [dinero/api-keys]
created: 2026-11-26
---

# Terminal provider

What it is and why.

## Subtasks

- [x] Sketch the protocol
- [ ] Write the client <!-- saturn session=BsS_gz59 review -->
  > codex: client written, tests pass
```

- **Columns** are Backlog, Ready, Doing, Blocked, Review, CI, Mergeable and Done. A task shows under Blocked while anything in `blocked_by` is not done; refs are `<project>/<task>`, or just `<task>` in the same project. Drag a card to move it.
- **Pull requests** move a task on by themselves. Saturn finds the open pull request from the branch a subtask's agent worked on, or from a `pr:` line (a number or URL; set it under **Pull request** in the task). While its checks run or fail the task shows under CI, while it waits for a review under Review, and once checks pass and nobody has asked for changes under Mergeable. A draft leaves the task where it is. Pull requests come from [Forge](#forge), so this needs a forge account.
- **Subtasks** are the checklist in the file. **Send to agent** starts a chat on one, in the project's folder or a worktree branch, and links the session in the file. The agent marks it for review when it is done and leaves a note; you tick it off with **Approve**. When every subtask is done or in review, the task moves to Review. Only you move a task to Done.
- **Agents** get five MCP tools for the board: `tasks_list`, `task_read`, `task_create`, `task_update` and `task_review`. An agent working on a subtask finds its task without a ref, and can file new tasks it runs into, also in other projects.

## Wiki

The wiki is a plain markdown folder in a git repo that you and your agents share. You can set it up during onboarding, under **Wiki**, or with `saturn wiki setup`.

```toml
[wiki]
path = "~/wiki"

[wiki.sync]
remote = "git@github.com:you/wiki.git"   # backup and sharing between machines
at = "03:30"                             # daily commit + pull --rebase + push

[wiki.maintainer]
run = "claude -p --permission-mode acceptEdits {prompt}"
at = "03:00"
# prompt = "..."                         # default: merge duplicates, fix links, keep index.md current
```

- **Sync** commits as "Saturn", runs `pull --rebase --autostash`, then pushes. Each machine running saturnd does the same, so the remote is how servers share the wiki. If you only want a local history, leave out `remote`.
- **Maintainer** is any CLI that takes a prompt and exits. It runs in the wiki folder as a normal session, so you can open it and read what it did. Saturn syncs when it finishes.
- Missed runs, for example while the laptop was asleep, catch up within 12 hours. **Sync now** and **Run maintainer** are on the Wiki page, and also available as `saturn wiki sync` and `saturn wiki maintain`.
- The **Wiki** page lists the pages and edits them as markdown, with a preview. Board tasks are left to the Board. If a page changed on disk after you opened it, for example because an agent edited it, saving is refused instead of overwriting; reload and edit again.
- The wiki also shows up as a project, so you can open a shell or an agent in it.

### Agents.md and skills

`AGENTS.md` at the top of the wiki and `skills/<name>/SKILL.md` next to it are shared by every agent Saturn starts, whatever the CLI. Edit them on the Wiki page under **Agents**. Saturn's MCP server, which every chat session gets, puts `AGENTS.md` and the list of skills in its instructions and adds a `skill` tool that reads one. A skill's description is the `description:` line of its frontmatter, else its first line of text.

Nothing is written to `~/.claude`, `~/.codex` or other agents' config folders, so agents you start outside Saturn are not affected. Shell sessions where you run an agent CLI yourself do not get them either.

## Settle and session search

When a session is done, **Settle** (Ctrl+Shift+E, the session panel, or `saturn settle` inside it) writes a markdown file to the project's wiki folder, stops the session and archives it:

```
~/wiki/projects/<project>/sessions/2026-11-24-add-rate-limiting.md
```

The file has frontmatter (project, branch, agent, times), your notes, the prompt, commits made during the session and uncommitted changes, the latest result of each test with its failures, and the end of the transcript. A project with its own wiki folder (`projects.update`) uses that instead, and without a wiki the files go to `~/.local/share/saturn/settled/`.

To have an agent write the summary, set a command that reads a prompt and prints markdown. If the template has no `{prompt}`, the prompt arrives on stdin:

```toml
[settle]
run = "claude -p --model haiku"
```

Saturn fills in "What was done", "Decisions" and "Open threads" when it finishes. The daily wiki sync commits the file.

**Sessions** (Ctrl+Shift+S, or `saturn search <words>`) searches every session, live, archived or settled, by title, prompt and settle summary. A settled session has **Continue**, which opens the composer on the same project, branch and agent with the summary attached.

## Snapshots

**Snapshots** (Ctrl+Alt+S, or the camera in the title bar) opens a bar above the current session for showing an agent what you see. Pick a window, draw on it with a pen, arrows or boxes, then take a **Screenshot** or **Record** it. Saturn lays a see-through window over the one you picked, so the drawing is in the picture. The frame and hint around it are not.

Everything goes to the session's tmp folder on the session's machine, `~/.local/state/saturn/tmp/<session>/snapshots/`, so a session on a server gets the files there too. A screenshot goes into a chat message as an image; a recording, or anything for a terminal session, goes in as its path. The bar keeps the session's snapshots, and from each one you can add it again, copy its path, open it or delete it. When the session is settled, its tmp folder is deleted.

**Settings › Snapshots** sets what happens after a screenshot (add it to the message, or only keep it), a countdown before it is taken, the recording's frame rate and length limit, and the pen. Snapshots need Hyprland, with `grim` for screenshots and `wf-recorder` for recordings; the Nix package brings both. Hyprland sends `wf-recorder` frames only when something on the screen changes, so a window that stays still gives an empty recording.

## Browser

**Browser** (Ctrl+Shift+O, or the globe in the session's title bar) opens a page beside the session, so you can watch the dev server the agent works on without leaving Saturn. Type an address, or words to search for. Local links from chats, terminals and Forge, such as `localhost:3000` or an address on your private network, open there too; **Settings › Browser** can send every link there, or none.

**Pick** (the arrow in the browser's bar) outlines the element under the pointer. Click one and it goes to the session in front of you: a chat gets a picture of the element with its selector and HTML in the message, a terminal session gets the picture's path. The picture is kept with the session's snapshots. Esc stops picking.

The browser is WebKitGTK in the desktop app, with its own cookies and storage under `~/.local/share/saturn/browser`, apart from Saturn and from your other browser. Pages in it don't get Saturn's host or its connection to saturnd. Ctrl+L in a page goes to the address field. Downloads go to your Downloads folder. **Settings › Browser** sets the home page, the search engine and the starting zoom, and clears the site data. In the web UI, links open in a new tab instead.

## Emulator

**Emulator** (Ctrl+Alt+D, or the phone in the title bar) shows an Android emulator beside the session, live, on the machine the session runs on. Pick a running emulator or start an AVD from the list at the top. Click and drag to touch, scroll with the wheel, and type when the screen has focus; Ctrl+V types the clipboard. Back, home and recent apps sit under the screen. The apps button opens or installs the session's own Android app (an Expo `app.json` or a Gradle `applicationId` in the checkout, with the APK it has built) and the other apps you installed.

Since an agent drives the same emulator with `adb -s <serial>`, you see what it does as it does it. **Mark up** (the pencil) takes a full-size screenshot you can draw arrows, boxes and lines on; write what's wrong and send it. A chat gets the picture with your note and the emulator's serial, a terminal session gets the note and the picture's path. It is kept with the session's snapshots.

Closing the pane leaves the emulator running; the power button stops it. Saturn starts emulators headless with gRPC on localhost behind a token, which is how it gets the screen. An emulator started elsewhere without `-grpc` can't be shown, and the pane offers to restart it. **Settings › Emulator** sets the Android SDK, if Saturn doesn't find it in `ANDROID_HOME`, `~/Android/Sdk` or where the AVD last ran from.

## Forge

**Forge** (Ctrl+Shift+G) lists what waits on you across your GitHub and Forgejo accounts: pull requests where your review is requested, your own pull requests with CI and review state, and issues assigned to you. Repos are sorted by how much needs you, and a repo you have cloned is linked to its Saturn project by its remote URL.

- **Review with agent** checks the branch out in a hidden worktree, opens a shell there and opens the composer with a review prompt and the diff against the base branch attached. The prompt tells the agent not to push or comment.
- **Open in Saturn** and **Diff** do the same with a plain shell or your editor on the diff. Pull requests from forks land on a local `pr/<number>` branch. If the local branch already exists, Saturn fast-forwards it to the pull request head, and leaves it alone when it has its own commits or uncommitted changes.
- **Approve** submits an approving review under your account, after a confirmation.
- **Start session** on an issue opens the composer on a new `issue-<number>-<title>` branch with the issue in the prompt.
- **Clone and add as project** clones a repo into `~/dev` and adds it.

GitHub goes through the `gh` CLI, so `gh auth login` is all it needs. A Forgejo or Gitea instance needs a token with read access to repositories, issues and the user, plus write on pull requests if you want Approve:

```toml
[forge]
clone_dir = "~/src"         # default ~/dev

[forge.github]
enabled = false             # GitHub is on by default; set this to hide it

[forge.home]
kind = "forgejo"
url = "https://git.example.com"
token_file = "~/.config/saturn/forgejo-token"   # or token_env = "FORGEJO_TOKEN"
```

The list refreshes when you open Forge if it is older than three minutes, or with Refresh.

## Services

**Services** (Ctrl+Shift+D, or the Services box in the session panel) runs the docker compose file of the checkout you are in. Saturn uses `compose.yaml`, `compose.yml`, `docker-compose.yml` or `docker-compose.yaml` in the repo root, then a `compose.*.yml` in the root or a package folder, or the file you name in saturn.toml. A `docker-compose.override.yml` next to it is included, as compose itself would.

Every checkout gets its own compose project, `saturn-<project>-<branch>`, so main and a worktree can run side by side. To keep their ports apart, list the port variables and use them in the compose file. Saturn adds 100 per worktree (slot 0 is the main checkout, then 1, 2 and so on) and sets the same variables in every terminal of that checkout, so `pnpm dev` in a worktree gets the shifted ports too:

```toml
# saturn.toml
[services]
compose = "compose.yaml"
ports = { API_PORT = 3000, DB_PORT = 5432 }
```

```yaml
# compose.yaml
services:
  api:
    ports: ["${API_PORT:-3000}:3000"]
```

Ports written straight into the compose file (`"3000:3000"`) are moved too. For a worktree Saturn writes a small override that publishes them 100 higher per slot and drops fixed `container_name`s, so a compose file written for one checkout still runs twice. Ports like `${API_PORT:-3000}` are read from the compose file without listing them in saturn.toml.

The page shows each service with state, ports, CPU, memory and the errors it logged in the last ten minutes, with Up all, Down all (volumes are kept), Rebuild, and Restart, Stop, Start and Shell per service. Shell opens a terminal tab inside the container.

Logs follow live. JSON lines (pino, structlog, zap and the like) are shown as level, message and fields, and plain lines get their level from words like ERROR or `level=warn`. Stack traces from Node, Bun, Python and PHP fold into the line above. Open an entry to see the full JSON and the frames from your own code. A frame opens in your editor, with container paths like `/app/src/x.ts` mapped to the file in the checkout. **Send to agent** opens the composer on the same branch with the error and its stack in the prompt.

## Usage

The Usage page and `saturn status` show plan limits for every provider you are logged in to, plus CPU, RAM, load and running agents on the machine:

| Provider | Login read from | Limits |
| --- | --- | --- |
| Claude | `~/.claude/.credentials.json` | 5 hours, week, and the per-model weekly limits |
| Codex | `~/.codex/auth.json` | 5 hours, week |
| Antigravity | `agy -p /usage`, so agy must be signed in | per model group |
| Mistral Vibe | `MISTRAL_API_KEY`, `~/.vibe/.env` or the `ai.mistral.vibe` keyring entry | month |
| Grok | `GROK_AUTH` or `~/.grok/auth.json` | credits |
| Cursor | `CURSOR_AUTH_TOKEN` or `CURSOR_API_KEY` | month |
| OpenCode Go | `~/.local/share/opencode/auth.json` or `OPENCODE_API_KEY` | per window |

A provider without a login is left out. A window turns amber when you use it faster than it resets, and red above 85%. Saturn only reads these logins and never refreshes them. If one has expired, start that CLI once. Keyring entries are read with `secret-tool`.

## Plugins

A plugin is a folder in `~/.config/saturn/plugins/<id>/` with a `plugin.toml` and a `style.css`, a `main.js` or both. The id is the folder name: lowercase letters, digits, `-` and `_`. **Settings › Plugins** lists them, makes new ones from a template and reloads them after you edit the files.

```toml
# plugin.toml
name = "Zen"
description = "Hides the sidebar"
version = "0.1.0"
kind = "plugin"   # or "theme"
```

**Themes** are plugins with `kind = "theme"` and only a `style.css`. One theme is active at a time, picked under Settings › General or Settings › Plugins. Nord and Paper are built in. A folder with the same id replaces the built-in one. A theme sets Saturn's colour tokens, the dark ones on `:root` and the light ones on `:root[data-theme="light"]`. `packages/desktop/src/styles.css` lists every token. The terminal reads `--term` for its background and `--term-foreground`, `--term-cursor`, `--term-selection-background` and `--term-<colour>` (`black`, `red` … `bright-white`) for the rest.

**Plugins** with a `main.js` run inside the app. Their code gets the same access as Saturn itself, so each one is turned on separately and asks first. Their `style.css`, if any, loads after the theme. `config.toml` keeps the choice:

```toml
[plugins]
theme = "nord"
enabled = ["zen"]   # in load order; later plugins win
```

`main.js` is an ES module whose default export gets the API:

```js
export default function activate(saturn) {
  saturn.layout({ sidebar: "right", tabs: "top" });
  saturn.slot("statusbar", (el) => saturn.effect(() => (el.textContent = `${saturn.state.projects.length} projects`)));
  saturn.view({ id: "notes", title: "Notes", icon: "wiki", mount: (el) => (el.innerHTML = "<h1>Notes</h1>") });
  saturn.command({ id: "hi", title: "Say hi", run: () => saturn.toast("hi") });
}
```

| Call | Does |
| --- | --- |
| `css(text)` | Adds a stylesheet. |
| `layout({ sidebar, inspector, tabs })` | Moves or hides parts of the window: `sidebar` is `left`, `right` or `hidden`, `inspector` `right` or `left`, `tabs` `bottom` or `top`. |
| `slot(name, mount)` | Mounts an element in `sidebar.top`, `sidebar.bottom`, `titlebar` or `statusbar`. |
| `view({ id, title, icon, mount })` | Adds a page with a link in the sidebar. `icon` is one of Saturn's icon names. |
| `command({ id, title, run })` | Adds a command to the palette. |
| `effect(fn)` | Runs `fn` again whenever the parts of `state` it read change. |
| `on(event, fn)` | Listens to a saturnd event, for example `session.changed` or `wiki.pages`. |
| `call(method, params)` | Calls saturnd, the same RPC the app uses (`packages/protocol`). |
| `open({ view })` / `open({ session })` | Shows a page (`board`, `wiki`, `<plugin>/<view>` …) or a session. |
| `toast(text, kind)` | Shows a message. |
| `state`, `id` | The app's live state, read-only, and the plugin's id. |

Every call returns a function that undoes it. Everything a plugin registered is also undone when it is turned off or reloaded, and so is a function `activate` returns. A `mount` may return a cleanup function too. Errors show next to the plugin in Settings.

## Keys

**Ctrl+Shift+/** shows every shortcut, including your own, with a filter. The app shortcuts use Ctrl+Shift or Alt, so plain Ctrl+letter still reaches the terminal (Ctrl+C, Ctrl+R, Ctrl+W in a shell or in nvim).

| Keys | Action |
| --- | --- |
| Ctrl+Shift+P | Palette: sessions, commands, tests, actions |
| Ctrl+Shift+N | New agent session |
| Ctrl+Shift+/ | Keyboard shortcuts |
| Ctrl+, | Settings |
| Ctrl+` | New shell in the current project |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Alt+1…9 | Jump to tab |
| Ctrl+Shift+W | Close tab (the session keeps running) |
| Ctrl+Shift+M | Switch a session between chat and terminal |
| Ctrl+Shift+T | Run the first test of the current session |
| Ctrl+Shift+S | Sessions: search everything |
| Ctrl+Shift+E | Settle the current session |
| Ctrl+Alt+S | Snapshots: capture a window for the session |
| Ctrl+Shift+O | Browser: open or close |
| Ctrl+Alt+D | Emulator: open or close |
| Ctrl+Shift+B | Board: tasks per project |
| Ctrl+Shift+G | Forge: reviews, pull requests, issues |
| Ctrl+Shift+D | Services for the current checkout |
| Ctrl+Shift+U | Usage |
| Ctrl+Shift+C / Ctrl+Shift+V | Copy / paste in the terminal |
| Ctrl+Enter | Start, in the composer |
| Esc | Close a dialog, or go back to the workspace |
| F12 | Developer tools |

**Settings** (Ctrl+,) lets you change or clear any of them and add your own: a key that runs a repo command or a test in the active checkout, a shell command, an agent prompt, or opens a page. A key needs Ctrl, Alt or Super (or is an F-key), so it never swallows normal typing, and a key that is already taken is refused. Everything is saved in `~/.config/saturn/keys.toml`, which you can edit by hand:

```toml
[bindings]
"view.wiki" = "Ctrl+Shift+K"
"tab.close" = ""                    # unbind

[[custom]]
keys = "Ctrl+Alt+G"
label = "Pull"
action = "shell"                     # command, test, shell, prompt or view
value = "git pull --rebase"
```

## Development

```sh
bun typecheck
cargo test --workspace            # the Rust tests
bun run test                      # builds saturnd and saturn, then runs tests/ against them and the TypeScript unit tests
bun test:all                      # both
bun e2e                           # the built UI in WebKit against a real saturnd
bun --filter @saturn/desktop dev:renderer    # Vite with hot reload on :5199
bun --filter @saturn/desktop dev             # the app pointed at it (second terminal)
```

`SATURN_HOME=/tmp/x` puts config, state and data under one folder, which is useful for trying things without touching your real setup. F12 opens the webview's developer tools.

The tests in `tests/` and the e2e run start `target/debug/saturnd` (under `CARGO_TARGET_DIR` if that is set) in a temporary `SATURN_HOME`, or the binary in `SATURN_DAEMON_BIN`, with the `saturn` CLI next to it. `bun test` on its own skips the build and fails if the binaries are missing.

`bun e2e` builds the UI, starts saturnd in a temporary `SATURN_HOME` and drives the app in a headless browser. It adds a project, types into a shell, runs a project command from the palette, chats with a fake agent and checks that a reload or a daemon restart keeps everything. Only the host bridge (`window.ipc`) is replaced, by a stub with the same interface. WebKit is the default, since the app renders with WebKitGTK; `SATURN_E2E_BROWSER=chromium` checks the UI in a second engine. Outside Nix, run `bunx playwright install webkit` once. Inside `nix develop`, the browsers come from nixpkgs. `SATURN_E2E_TRACE=trace.zip` saves a Playwright trace you can open with `bunx playwright show-trace trace.zip`.

GitHub Actions (`.github/workflows/ci.yml`) runs typecheck (the phone app included), `cargo test`, `bun test` and `bun e2e` in WebKit and Chromium on every pull request and every push to main. A failed e2e run uploads its trace. A third job bundles the phone app for Android and iOS and builds its Android app, so a change that breaks the phone fails there.

## Not built yet

Per-session token counts. They are drawn in the design canvas.

Notifications on iPhone; the phone app shows what waits on you there only while it is open.

## License

MIT, see [LICENSE](LICENSE).
