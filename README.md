# Saturn

See the [product direction](docs/direction.md) for the current Hub and session features and the remaining work.

A desktop workspace for coding agents with keyboard shortcuts and mouse controls. Sessions are real terminals running the agent's own CLI (Claude Code, Codex, pi, Gemini, opencode or anything else), grouped by project and branch. Claude Code, Codex and pi sessions can also be shown as a chat, and switch to their CLI and back on the same conversation. Tests and commands are read from the files the repo already has (package.json, justfile, Makefile, composer.json and so on), and test failures link straight to `file:line` in your editor.

Saturn has two parts:

- **saturnd** is a small headless daemon. It owns the PTYs, git worktrees, test runs, usage polling and the wiki schedule. With a persistent service, sessions keep running when the window closes. You can run it on a server and connect from elsewhere.
- **Saturn desktop** is a Solid + xterm.js client. The Linux service installation uses a Rust host with [wry](https://github.com/tauri-apps/wry), tao and WebKitGTK. The Linux AppImage, macOS DMG and Windows installer use Electron with the same renderer. Both clients and the `saturn` CLI connect to saturnd over WebSocket.

The daemon, CLI and native Linux host use Rust. The UI uses TypeScript.

```
crates/
  saturn-base/      protocol types, paths, config, git, images
  saturn-chat/      chat drivers for Claude Code, Codex, pi and ACP agents
  saturn-hub/       organization issues, member keys and transcript storage
  saturn-forge/     GitHub/Forgejo and plan usage
  saturn-repo/      saturn.toml and detection, test runs, compose services, logs
  saturn-tools/     settle, wiki, keybindings
  saturn-daemon/    saturnd: sessions, PTYs, sqlite, the WebSocket server
  saturn-cli/       the saturn CLI, its client and the MCP server
  saturn-desktop/   the native Linux desktop host
packaging/desktop/   Electron host, installer configuration and release channels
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

### Desktop packages and release channels

[Desktop release](https://github.com/solidt-io/Saturn/actions/workflows/desktop-release.yml) packages the shared desktop UI and a private copy of saturnd. Linux gets an x86-64 AppImage, macOS an Apple Silicon DMG and Windows an x64 installer. Windows runs local projects in the default WSL 2 distribution (use Ubuntu 24.04). Alternatively set `SATURN_URL` to a trusted WebSocket endpoint and `SATURN_TOKEN` to its token to use an existing daemon. Use wss outside loopback. The packaged app has its own data directory and stops its local service when the window closes. The packaged app does not yet include the native Linux browser, capture or voice integrations. The Linux installation above retains those integrations and the persistent systemd service.

On main, select **Run workflow** and choose a channel.

- **preview** builds the current commit and keeps the installers as Actions artifacts for 14 days.
- **nightly** publishes a prerelease for the newest CI-approved `nightly` commit. This runs automatically after the Nightly workflow succeeds. Unchanged commits are skipped. These builds may break.
- **stable** rebuilds the last published desktop nightly commit as `vMAJOR.MINOR.PATCH`. The first version is 0.1.0. Subsequent releases increment the patch number. Promote only after testing the nightly on all three platforms.

In the packaged app, open **Updates → Desktop app** to choose Stable or Nightly. Saturn checks GitHub Releases at startup and once per hour. Downloads and restarts require confirmation. Switching back to Stable waits for a newer version. AppImage and Windows use the release update manifests. macOS opens the release for manual installation. macOS packages are ad-hoc signed without notarization and Windows packages are unsigned, so operating systems may block them.

### Updating the Linux service installation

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
channel = "nightly"   # stable (newest vMAJOR.MINOR.PATCH tag), nightly (main once CI has built it), main, "pr:12" or "branch:name"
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

For a standalone Android test build with bundled JavaScript, run `NODE_ENV=production ./gradlew assembleRelease -PreactNativeArchitectures=arm64-v8a` inside the generated Android directory. The generated Expo configuration uses the debug signing key. Keep this build for local testing.

Outside Nix, `bun run android` in `packages/mobile` builds and installs it with your own Android SDK. iOS needs a Mac: `bun run ios`.

#### Android releases on GitHub

Install the ARM64 APK from the [Android releases](https://github.com/solidt-io/Saturn/releases?q=android-). Under **Machines → Android updates**, choose **Use GitHub Releases**. Stable is the default. **Try Nightly** also includes prereleases, which may break. Switching back waits for a stable version with a higher build number. The app checks hourly while open and can resume interrupted downloads. It checks the SHA-256 digest, package name, version and Android signing certificate before offering installation. Earlier builds need a one-time manual upgrade using the same signing key. Keep using a paired server for apps signed with another key.

For maintainers, the **Android release** workflow checks for new commits daily at 03:40 UTC. Run it manually on main with the stable channel for a public stable release. Forks can configure an environment named `android-release` restricted to main. Store a base64-encoded PKCS12 keystore with alias `saturn` in `ANDROID_KEYSTORE_BASE64` and its password in `ANDROID_KEYSTORE_PASSWORD`. The signing runner receives the built APK and has no project checkout. The build embeds the public repository name from GitHub Actions.

#### Self-hosted Android updates

Use the privately signed ARM64 build on Android phones and tablets. An existing Expo debug build uses another certificate. Android may require uninstalling that build first, which removes local pairings, drafts and settings. Save any local work and make sure you can pair again. The server keeps its sessions. These instructions are for direct distribution outside the Play Store.

1. From the repository root, run `nix develop .#mobile -c scripts/android-release.sh`. On the first build it creates a private keystore and password under `$XDG_CONFIG_HOME/saturn-android` (normally `~/.config/saturn-android`). Back up both securely. Reuse this directory on the signing machine for every release. Set `SATURN_ANDROID_KEYS` to an existing protected directory to choose another location. Never copy the key or password to the distribution server. The default build number counts seconds since January 2020. Override it with a higher `SATURN_ANDROID_CODE` if needed.
2. Install `target/android-release/saturn.apk` once. To publish on the build machine, run `python3 scripts/publish-android.py` as the daemon owner. For a separate Hub, transfer only `latest.json` and the actual file behind the `saturn.apk` symlink into a staging directory. On that host run `python3 scripts/publish-android.py /path/to/staging` with the daemon’s `SATURN_HOME` or XDG environment. Requires Python 3.11+. The script verifies size, digest and increasing build number, then atomically switches the manifest under the daemon's state directory. No restart is required after publishing. Older APKs stay there until removed. For a local test against a temporary daemon, run `bun tests/android-release.mjs`.
3. Pair an updated daemon or Hub. Choose **Machines › Use for Android updates** on one direct connection. While Saturn is open it checks the selected server on connection and hourly, including on mobile data. **Check now** checks immediately. A newer build downloads over the paired socket. Saturn verifies the file digest, package name, signing certificate and version before offering **Install**. After a connection failure, the next check resumes from the last complete block if the cached file is still available. A different digest or size starts a fresh download.
4. On Android 12 and later, **Enable automatic installation** also requests installation when Saturn moves to the background. Grant the Android install permission and repeat the action if prompted. This can close the app and discard unsent drafts. Saturn requests automatic installation once per build. If Android still needs approval, use **Install** in Machines. Android 9–11 use the manual installer after downloading. The [Android PackageInstaller rules](https://developer.android.com/reference/android/content/pm/PackageInstaller.SessionParams#setRequireUserAction(int)) determine when confirmation is required.

#### Notifications

**Direct from Hub** is the default for new Android setups. Your phone connects directly to one paired Saturn machine and creates local notifications for approvals and completed turns. No central service, Google account or distributor app is required.

1. Update both the Android app and the daemon on your Hub. Pair that machine under **Machines**. Use WSS or a trusted private network. Enable hosting on the Hub to include its other environments.
2. Open **Machines → Notifications → Direct from Hub**. Saturn suggests the only paired Hub with relayed environments, or the only paired machine. Select the connection you want, turn on notifications and allow them in Android.
3. **Test local notification** checks Android separately. Once connected, **Send a test from Hub** checks the round trip. Tap a chat alert to open its session. Normal alerts are suppressed while Saturn is in the foreground. Previews are off by default.

Android shows an ongoing connection notification while the [foreground service](https://developer.android.com/develop/background-work/services/fgs/service-types#special-use) runs. Keeping the socket open can use extra battery. Network loss and Android power management can delay alerts. Reopen Saturn after a force stop or reboot. On reconnect the Hub can replay the most recent state per chat for up to 256 chats and 24 hours. Replays always omit chat text. A new connection without a saved cursor or a restarted Hub only replays outstanding approvals.

**UnifiedPush** remains optional. Existing enabled subscriptions keep using it. Switching delivery methods turns alerts off until you enable the new method.

1. Install a distributor, such as the [ntfy app](https://ntfy.sh) (F-Droid or Play). Point it at your own ntfy server under **Settings → Default server**, or keep ntfy.sh. Allow it to run in the background when it asks, or messages wait until it is opened.
2. In Saturn, select **Machines → Notifications → UnifiedPush** and turn on notifications. Each paired machine registers the phone by itself the next time it connects, and **Send a test** shows that the path works.

saturnd encrypts each message for the phone (RFC 8291) and signs it with its own VAPID key (RFC 8292), so the push server only sees ciphertext. The key and the registered phones are kept in `state/push.json`. A notification opens its chat, goes away when the approval is answered elsewhere, and is not shown while the app is open. Delegated tasks report to the chat that started them, not to the phone. **Machines › Notifications › Privacy** hides chat previews by default. Android applies this setting locally even before an updated server acknowledges it. With previews off, updated servers send generic text as well.

#### iPhone and iPad

Saturn uses [the native APNs device token](https://docs.expo.dev/push-notifications/sending-notifications-custom/) and a direct HTTP/2 request from the paired daemon to Apple. A personally hosted Hub can handle all configured machines with one device registration. Apple receives a generic alert and an opaque route id. No chat title, command, machine name or answer is included. Tapping the alert resolves its route on an authenticated connection. The daemon keeps up to 2,048 routes in memory for 24 hours. An expired route or a daemon restart can leave you on Sessions. A completed turn uses the same collapse id as its approval. A dismissal alone cannot remove an alert already displayed on iOS.

1. Enable Push Notifications on the Apple App ID matching the iOS bundle identifier and sign the app with that capability. The app configuration requests the development entitlement. Use a matching distribution profile for production.
2. Follow [Apple’s provider key setup](https://developer.apple.com/documentation/usernotifications/establishing-a-token-based-connection-to-apns). Keep the private key on the paired daemon, readable only by its OS account. Set these environment variables for that daemon and restart it.

```sh
SATURN_APNS_KEY_FILE=/private/path/AuthKey.p8
SATURN_APNS_KEY_ID=YOUR_KEY_ID
SATURN_APNS_TEAM_ID=YOUR_TEAM_ID
SATURN_APNS_TOPIC=dev.saturn.mobile
SATURN_APNS_ENV=sandbox
```

3. Use `production` for distribution builds, including TestFlight. The daemon supports one APNs environment and app topic at a time. Open **Machines › Notifications**, allow notifications, then use **Send a test**. Server acceptance does not guarantee delivery. See [Apple’s APNs request guide](https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns).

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

**Switch agent** moves a running chat to another agent or model without starting over. The agent and model tag next to the input opens the picker; picking another agent stops the current one and continues on the new one, in the same session. Every agent keeps its own thread on the session, so switching back to one resumes exactly where it left off instead of replaying anything. The first switch to an agent that has no thread yet carries the conversation over: the transcript so far goes in as the new agent's first message, with an instruction to acknowledge and continue. The agent sees the same picker as `switch_agent` on its MCP server, so an agent can also hand the whole conversation over itself. Switching needs a chat-capable agent; a terminal-only one is refused.

Images go in a chat by pasting, dropping or the paperclip next to the input, and in **New thread** when it opens as a chat. Saturn scales them to 2000 px on the long side before they leave the window (a GIF is sent as is), takes PNG, JPEG, GIF and WebP up to 5 MB and ten per message, and keeps them in `<data>/images` by content hash, so the chat shows them again after a restart. Claude gets them as base64 blocks, Codex as local files, and an ACP agent only if it says it takes images; otherwise the message is held back with a notice. A CLI in a terminal takes its prompt as text, so the terminal view has no images.

In a chat, select text to quote it or ask about it in a side chat. Type `@thread:` to find another conversation or drag a thread into your draft. Saturn asks before including that conversation in a message. The prompt stash saves text and attachments on this device. Existing chats also keep unsent drafts, attachments and queued messages locally. A recovered queue stays paused until you resume it.

To compare models, start a new chat in a new worktree on a specific machine. Choose the first model and effort, press **＋**, then choose the next. Check the models and run count before confirming. Each chat uses its own branch and worktree and can incur separate charges.

Right-click a thread to snooze it on this device. The agent continues working. Approvals, questions and failures bring the thread back early. Use the globe above the projects to filter by machine.

**Settings › Thread** decides how the chat behaves: send with Enter or Ctrl+Enter; what happens when you send while the agent works (**Queue** holds the message and sends it when the agent is done, **Steer** passes instructions to Pi during its current turn and stops other agents before sending); whether tool calls and thinking start folded, open or hidden; the width of the conversation; whether a new session starts with the last agent, model and view or always the same ones; and whether archiving a running session asks first. Like appearance and machine icons, these live under `[app]` in this machine's `config.toml`, written by the app, so they travel with the config file:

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

A chat can hand work to other agents without you opening more windows. Every chat gets Saturn's MCP server (`saturn mcp`) with tools for delegating and for the [board](#board). The five for delegating: `delegate` starts another agent on a task and returns its id at once, `wait` returns its answer when it is done, `status` shows where tasks are, `send` writes a follow-up to one, and `stop` stops it. So you can ask Claude to "have Codex write the tests while you fix the parser", and it does. Two more help orchestration: `usage` shows how much of each supported provider's plan is spent, so an agent can check before it starts several delegates, and `switch_agent` hands this conversation over to another agent — see [Switch agent](#chat-or-terminal) above.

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

## Saturn Hub and shared issues

On the machine that will host the board, open **Settings › Environments › Host on this machine**. Name the organization and create a member key per person. This enables issues in the existing daemon and keeps its current listener. For remote use, publish only POST `/hub/issues` behind HTTPS with an Authorization header. Other machines can join under **Settings › Environments** with the HTTPS origin and their personal key. Plain HTTP is accepted only for loopback IPs.

Open **Tasks › Shared tasks**. Press **C** to create a ticket or **/** to search by id, title, description, member or label. Switch between a Kanban board and a compact list grouped by status. Drag a card between columns or change status in the dialog. With a card focused, use the arrows to navigate, **Enter** to edit and **Shift+Left/Right** to move it to the previous or next status. Filter by priority, assignee and label. Each column puts urgent issues first. Open **Activity** on an issue to see up to 100 recent saves, their authors, changed fields and status transitions. The Hub starts recording changes after the upgrade. The activity log omits earlier description text. The desktop checks for changes every five seconds while the board is visible and no issue is open.

Open a saved issue to post a comment, create a sub-issue, or prepare a session with the title and description. Review the project and prompt before starting the agent. Parent cards show direct sub-issue progress. The server rejects circular relationships. Comments have a server-assigned author and can be posted independently of open edits. **Refresh comments** preserves those edits. All members can read and edit all tickets. Conflicting saves fail. Copy your draft before reopening a stale issue. The local Markdown board remains separate.

On a paired phone, go to **Machines › Hub issues** on the hosting or joined daemon. Switch between a list and a horizontally scrolling Kanban board. Filter either view by label, priority or assignee and the list by stage. Create and edit issues, add sub-issues and post comments through the existing connection. Pull down to refresh the list. A paired phone uses its daemon’s identity on the shared board.

Each daemon hosts one organization or joins one. Disabling hosting keeps its database and keys. Revoke a member to invalidate their key. The host stores key digests. A joining daemon keeps its own key in its private state directory. Protect that directory and its backups.

**Keep machine tokens private.** They grant control over the user's daemon and shell. A member key only works on the issues endpoint. For two people on one physical server use two OS accounts, private homes, distinct daemon ports, separate checkouts and separate provider logins. Run each daemon as its owner. For example, Alice can host on port 43101 and Bob can run his daemon on port 43102 and join Alice’s Hub at `http://127.0.0.1:43101` with his issue key. Do not pair each other's machines to share a board. Provision the accounts outside Saturn. Provider sign-in stays on the executing machine. A shared board grants no access to personal workers.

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

## Design canvas

Open **Design canvas** beside **Snapshots** in the session toolbar. The focused session selects the project and chat. The project daemon stores one versioned document shared with its agents and paired devices. Draw on the 1200 × 800 surface, edit HTML and CSS and use **Purpose** to describe elements with an HTML id. Missing ids keep their notes. Preview supports a subset of static elements and inline styling. It excludes scripts and external resources. **Save design** publishes the draft. Unsaved changes stay in this app window. Independent changes to HTML, CSS, individual purposes and new pen strokes merge into the draft on refresh. If two people change the same field differently, copy your draft before reloading.

Focus a purpose field on desktop or edit it on a tablet to highlight the matching element in the preview. If an id appears more than once, all matches share the same purpose. Give each element a unique id to describe separate actions. The highlight is local and is never saved to the design.

Use **Add to chat** to prepare a request for an unpublished design. Agents use `design_propose` with the current revision. Under **Proposals**, preview a submission, dismiss it, or choose **Use as draft**. Save to publish the draft and remove that proposal. Independent edits since the proposal merge into the preview. Conflicting edits require a fresh proposal. Each project keeps up to 20 proposals. Agents can still publish directly with `design_update`, so asking for a proposal is a workflow choice, not an access restriction.

Open **History** after saving to inspect up to 50 earlier revisions on the project machine. **Restore as draft** brings back HTML, CSS, purposes and pen strokes together. Review and choose **Save design** to create a new revision. History starts when you first save with an updated daemon. Agents can call `design_history` and pass a returned number to `design_read` as `revision`.

In a paired phone or tablet, select **Sketch** beside a project on the Sessions screen. Add strokes with touch or a pen and tap **Share strokes**. Use **Review** on mobile to preview agent proposals and earlier revisions, inspect their source and notes, or publish a new revision after confirmation. Choose **Agent** to share pending strokes and prepare an editable message in a project chat. Use **Purpose** to add a note by HTML id or edit an existing one. The same static preview sits under the drawing on desktop and tablet. Touches reach the pen layer. The tablet lists HTML ids under **Purpose**. The tablet refreshes the drawing and notes every few seconds. On the desktop, **Add to chat** saves the design and prepares a message to the selected chat. Review and send it. Saturn MCP tools `design_read` and `design_update` use the project's current revision. Updates preserve the drawing and any omitted fields. Issue member keys do not expose the canvas.

## Talk to the orchestrator

On the phone's home screen tap **Talk**. It opens the orchestrator bot on a machine you paired directly, usually your Hub, and starts listening. Pause to end your turn. The bot's answer is read aloud while it is written, and then it listens again, so approvals and new work can be handled without touching the phone. Tap the circle to pause, to cut in while it speaks, or to stop it while it works. A failed message is also said aloud and can be sent again. **New** starts a new thread. **Bots › Talk** does the same for any other bot.

Choose any language the phone can recognize. **On device** never sends your voice off the phone and needs the phone's offline model for that language, which **Download for offline use** requests on Android 13 or later. **Online allowed** lets the phone's speech service use the network. Answers use the phone's text-to-speech voice for the same language. The transcript is sent to the bot as a normal message.

The screen stays on while you talk. Saturn stops listening when you leave the screen, lock the phone or go about a minute or more without speaking.

## Voice dictation

In the mobile composer tap **Dictate**. Pick Danish or English for on-device recognition where available. Android requires version 13 or later for this path. Install the offline language model on your device. If local recognition fails, the app leaves the choice of server processing to you. **Server…** records up to a minute and asks where to send the audio after stopping. Choose the session machine or its Hub. Discarding the recording or leaving the recording screen cancels the draft recording. Rebuild the native app after updating the speech and audio modules.

Set **Settings › Snapshots › Speech language** to Auto, Dansk or English for server dictation and narration. On mobile, tap the language before submitting a server recording. In a Linux desktop chat choose **Dictate** or press **Ctrl+Alt+V** to start and stop. The default PulseAudio input is captured on the desktop for up to one minute. **Discard** or switching away while recording cancels capture. When using a remote session, choose between the primary daemon and the session machine before recording. Stopping sends the audio to the displayed machine and appends the transcript to your draft for review. Use a private connection or WSS for remote audio.

The desktop needs `parec`. The chosen daemon needs `ffmpeg`, `whisper-cli` and `SATURN_WHISPER_MODEL` pointing to a multilingual whisper.cpp model. The Nix environment supplies the programs. Supply your own model. Temporary audio is removed when processing ends.

## Attachments and linked chats

The desktop composer streams up to ten files totalling 1 GiB per batch. Wait for the upload to finish before closing the session.

Right-click a chat in the sidebar and choose **Copy thread**. Paste the link into another chat and confirm sharing when you send. Saturn includes recent user and assistant text from up to five threads, dividing 80,000 characters between them. The agent receives a snapshot at send time. Links in that snapshot are not followed.

Use **Resume once** to retry after the next usage reset or **Night mode · repeat** to retry after each reset. Choose **Auto-resume off** to stop automatic retries.

## Session tabs and panes

In Tabs mode, press **Ctrl+A**, release it, then choose **T** for a terminal, **E** for an editor or **S** for a side chat. To split the current window, press **V** (side by side) or **−** (stacked) before choosing the pane type. For example, **Ctrl+A**, **V**, **E** opens an editor alongside the current pane.

After **Ctrl+A**, use **1–9** to select a window, **N** or **Shift+N** to cycle windows, **H J K L** to move focus, **,** to rename the session or **P** to open Snapshots.

A desktop session starts with a main chat by default. Choose **+ Side chat** for a separate conversation in that project. The composer starts on the focused checkout and lets you choose a different worktree. Two chats on the same checkout can both edit the same files.

Click **Handoff** in a side chat or type `/handoff Implement the approach we discussed`. Review the selected user and assistant messages, edit the instruction and choose **Add to main draft**. The latest exchange is selected initially. The main chat keeps its existing draft. Review and send when ready. Handoff transfers text only. It does not merge branches, copy files or automatically send a message.

Use **+** on the inner tab bar to open a terminal, add an editor, attach another chat or shell from the same project and machine, or detach a tab into its own session. Hidden tabs can be reopened there. **Split terminal** opens a shell in the focused checkout. Choose columns, rows, grid or tabs above the panes. Drag pane labels to reorder them. Drag the divider between two panes or focus it with Tab and use the arrow keys to resize. Double-click to reset. Layouts and tab groups are saved on this desktop.

| Shortcut | Action |
| --- | --- |
| Ctrl+Shift+Space | Control the windows with plain keys |
| Ctrl+C | The same, outside terminals and editors and with nothing selected |
| Ctrl+Alt+T | Split terminal |
| Ctrl+Alt+E | Toggle editor |
| Ctrl+Alt+Arrow | Focus a neighboring pane |
| Ctrl+Alt+Shift+Arrow | Swap with a neighboring pane |
| Ctrl+Alt+Enter | Zoom or restore |
| Ctrl+Alt+L | Cycle layout |
| Ctrl+Alt+W | Hide focused secondary pane |

While you control the windows, a bar lists the keys and the focused pane has a frame. Arrows or **H J K L** focus a pane, and with Shift they move it. **1–9** go to a pane, **+** and **−** resize two panes, **Z** zooms, **Space** changes the layout, **T** splits a terminal, **E** toggles the editor, **X** hides the pane, and **N** and **P** switch session tabs. **Esc** or Enter returns to the pane.

### Session editor

Use the pencil button or **Ctrl+Alt+E** to open the editor. Choose a file from the tree, press **Ctrl+P** to search, or type a path relative to the session. Vim mode starts enabled for new profiles. Change it in **Settings → Keyboard → Vim mode**. This setting applies to session files, Skills, AGENTS.md, Wiki pages and Code review. The colored status line at the bottom of each Vim buffer shows its current mode and a shortcut. Press **Space** in normal mode to see the available commands. Type a key or click a command. **Backspace** goes up one level and **Esc** dismisses the menu. **Ctrl+S** and Vim's `:w` save. **Add to chat** puts the selection or current line in the session's message draft.

| Keys | Action |
| --- | --- |
| Ctrl+H / Ctrl+L | Focus the file tree / buffer |
| Ctrl+B or Space E | Show or hide the tree |
| J / K, H / L, Enter | Move, collapse or expand folders, open a file |
| Q / Esc in the tree | Hide the tree / return to the buffer |
| Space S F / Space S . | Find files / recent files |
| Space S G / Space S W | Search the Git working copy / look up the word under the cursor |
| Space Space / Space / | Switch buffers / find a line in the buffer |
| Space W / Space X | Save / close the active buffer |

Use the Space sequences in Vim normal mode. Working-copy search is literal and case-insensitive. It includes untracked files that Git does not ignore and returns up to 150 matches.

Open several paths to switch buffers without losing edits. The last selected path reopens from disk after restart. Unsaved changes and undo history stay in memory. Save before closing the app. Existing UTF-8 files up to 2 MiB are supported. If an agent changes the file, save refuses to overwrite it. Copy unsaved edits before reopening the file.

## Tasks

Open **Tasks** and click **+** beside the project name to create a project. Choose a name and a color. Saturn creates a working folder under its data directory in `workspaces/` unless you choose an existing folder. In the project menu you can search by name, switch boards and see each project's task count. The project color follows that project's sessions and is stored on this device.

On the Kanban board, use **Filter by priority** to show urgent, high, medium, low or unprioritized work. Use the project selector for **All projects** or switch to **List** for a compact view. **Overview** shows deadlines, work in progress and items awaiting review. Open a card to edit its details alongside the board. Use **Area** to group related tasks under **Areas** in the sidebar. Each task can have one area and several comma-separated labels. The Markdown key for **Area** is still `module`. **Saved views** remembers a search, filters, sort order and layout on this device.

**History** shows up to 100 changes per task made through Saturn since the upgrade. Direct file edits and earlier changes are outside that history.

The local **Tasks** view keeps track of tasks per project, for work that spans repos or has to wait for something else first. Each task is a markdown file in the wiki, `projects/<project>/tasks/<task>.md` (or under Saturn's data folder when no wiki is set up), so you can also edit it in your editor:

```markdown
---
status: doing
module: Payments
labels: [API, Backend]
work_type: feature
priority: high
due: 2027-01-15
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

- **Columns** are Backlog, Ready, Doing, Blocked, Review, CI, Mergeable and Done. A task shows under Blocked while anything in `blocked_by` is not done; refs are `<project>/<task>`, or just `<task>` in the same project. Drag a card to move it. Empty Ready, Blocked, CI and Mergeable columns appear on demand under **Board settings › Show all workflow columns**.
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
- The **Wiki** page lists the pages and edits them as markdown, with a preview. Project tasks live under **Tasks**. If a page changed on disk after you opened it, for example because an agent edited it, saving is refused instead of overwriting; reload and edit again.
- The wiki also shows up as a project, so you can open a shell or an agent in it.

### Agents.md and skills

`AGENTS.md` at the top of the wiki and `skills/<name>/SKILL.md` next to it are shared by every agent Saturn starts, whatever the CLI. Edit them on the Wiki page under **Agents**. Saturn's MCP server, which every chat session gets, puts `AGENTS.md` and the list of skills in its instructions and adds a `skill` tool that reads one. A skill's description is the `description:` line of its frontmatter, else its first line of text.

Nothing is written to `~/.claude`, `~/.codex` or other agents' config folders, so agents you start outside Saturn are not affected. Shell sessions where you run an agent CLI yourself do not get them either.

## Project threads and Settled

Click **Needs you** or **Working** above the sidebar to filter its thread list while keeping your current chat open. Click the same button again or choose **Clear filter** to return to the list.

On desktop, **Projects** groups agent threads by project. Use **Projects › … › Show standalone terminals** to include independent shells and commands in the sidebar. Click a project name to see recent activity or start a thread. The clock beside **Projects** opens thread history. Each project also folds out its own settled threads under the open ones. **Settled** at the bottom of the sidebar folds out the threads you settled in every project, newest first, and brings in more as you scroll. Click one to open it again, or use its menu to continue in a new thread or read the summary. Archiving alone does not write a summary.

In **Settings › Thread**, choose **Detailed**, **Compact** or **T3 default**. Drag fields between rows or move them with the arrow keys. Choose **All threads together** for one list across projects. Tap **Ctrl+Tab** to return to the last thread, or hold Ctrl and press Tab to browse recent threads. Shift reverses the order. Escape cancels the switch. In a workspace with several panes these shortcuts move between panes.

In chat, type `$` for skills on the selected machine. Expand **Worked for** to review completed steps. Find in conversation also reveals matching steps. **Workspace changes** shows uncommitted files in the session directory, including edits made outside the conversation. Expand a file and click a line number to quote it in the draft. This leaves the file untouched and lets you edit the question before sending.

Choose `/clear` to make the next message start a fresh chat with the same project files, provider, model and access setting. The previous chat remains available. Choose **Keep current chat** to cancel before sending.

Use **Plan** or choose `/plan` in a Claude, Codex or Pi chat to inspect the project with read-only tools. Pick **Revise** to draft a follow-up, or **Implement plan** to put the proposal in the composer and return to the thread’s usual access setting. Review the draft before sending it. You can also copy the proposal, download Markdown or save a new Markdown file in the session directory. Saving never replaces an existing file.

**Changes during this turn** compares Git workspace content before and after a reply. This includes other edits made at the same time. It does not count unrelated changes that were already present. Open a file to quote a line or confirm **Undo change**. Saturn checks the file contents before applying undo or redo. Rewinding a conversation still leaves the files alone.

Turn previews are kept in the local daemon database for up to 200 replies and 4 MiB per session. Binary, large and common credential files are omitted. Git-ignored untracked files are excluded. Folders without Git and very large working sets can lack a preview. A preview contains source text, so treat the database with the same care as the workspace.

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

Use ↑ and ↓ to select a session in search, Enter to open it and Escape to return. Restoring an archived session requires selecting Restore first. Open session tabs remain available across pages. Select a tab to return to its chat, editors and terminals. On a Hub with private history enabled, choose **Sessions → Session source → Saved** to read a copy even while its machine is offline.

**Thread history** (Ctrl+Shift+S, or `saturn search <words>`) searches every session, live, archived or settled, by title, prompt and settle summary. A settled session has **Continue**, which opens the composer on the same project, branch and agent with the summary attached.

### Moving from T3 Code

```sh
saturn import t3 --dry-run   # what would come over
saturn import t3
```

This brings the machine's T3 Code threads over as sessions: open ones as open chats, settled ones under **Settled**, and a project for each folder Saturn does not have yet. T3's own data is only read, and running it again only brings what is new. Claude and Codex threads continue the same conversation as long as the agent still has it. Otherwise the text comes over, and your next message points the agent at it. Other agents' threads come over as text; switch to an agent with a chat view to continue one. Subagents' threads are left out.

Continue each thread in one app only, since both would write to the same conversation.

## Snapshots

If an upload fails, reopen Snapshots in the original session and choose **Retry upload**, **Retry and send** or **Discard local copy**. Keep the desktop app open. The retry window lasts 15 minutes from the first upload attempt. Saturn never automatically repeats a delivery to an agent after losing the response. Check the conversation before sending again. Updated servers hide unfinished transfers and clean up stale parts when listing snapshots or starting another upload.

**Snapshots** (Ctrl+Alt+S, or the camera in the title bar) opens a bar above the current session for showing an agent what you see. Pick a window or an entire display, draw on it with a pen, arrows or boxes, then take a **Screenshot** or **Record** it. Saturn lays a see-through window over the one you picked, so the drawing is in the picture. The frame and hint are hidden during capture. An entire display includes all visible apps and notifications, even when switching workspaces.

Choose **Global shortcuts** in the Snapshots bar to request system-wide Stop and Draw controls from the [Linux desktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html). Saturn requests Ctrl+Alt+R and Ctrl+Alt+Shift+D and displays the triggers assigned by your desktop. These controls can stop a recording or toggle drawing on a selected target. They cannot start recording. Click the bindings again or close Snapshots to release them. The toolbar remains available on desktops without portal support.

Recording controls stay visible across pages and session switches. In drawing mode, move the pointer to the bottom of the overlay to reveal pen, ten-second highlight, arrow, box, undo, clear, interact and stop controls. Move away to hide them during recording. They may appear in the video while visible. **Interact** returns pointer input to the underlying window. Toggle drawing again from Saturn or with the assigned shortcut. **Discard recording** deletes the local capture before upload. The clock tool highlights a stroke for ten seconds. **Ctrl+Alt+R** stops recording while Saturn or its drawing overlay has focus. Check **Mic** to include the default PulseAudio input in the file uploaded to the session machine. It starts off.

In a chat, **Record for agent** automatically submits up to eight sampled frames with timestamps when recording stops. Automatic sending prioritizes completed strokes and fills remaining slots with context. Multiple strokes close together share a frame. Manual retries use evenly spaced frames. The session machine needs ffmpeg and ffprobe. To include narration, install whisper-cli there and set `SATURN_WHISPER_MODEL` to a local multilingual model file in the daemon environment. If processing fails, use the recording menu to retry with or without narration. Temporary audio is removed after processing. The session daemon deletes the raw Record for agent video once the chat accepts the message, even if the desktop disconnects before receiving the reply. A failed submission leaves the recording in Snapshots. Check the conversation before retrying an interrupted submission. Ordinary recordings and manual retries retain the original until settlement or deletion. Sent images and text become part of the chat history.

Everything goes to the session's tmp folder on the session's machine, `~/.local/state/saturn/tmp/<session>/snapshots/`, so a session on a server gets the files there too. A screenshot goes into a chat message as an image; a recording, or anything for a terminal session, goes in as its path. The bar keeps the session's snapshots, and from each one you can add it again, copy its path, open it or delete it. When the session is settled, its tmp folder is deleted.

**Settings › Snapshots** sets what happens after a screenshot (add it to the message, or only keep it), a countdown before it is taken, the recording's frame rate and length limit, and the pen. Snapshots need Hyprland, with `grim` for screenshots and `wf-recorder` for recordings; the Nix package brings both. Saturn requests continuous capture with `wf-recorder --no-damage` so static windows also produce frames. Window capture records the visible screen region. Keep the target visible and avoid moving it while recording.

## Browser

**Browser** (Ctrl+Shift+O, or the globe in the session's title bar) opens a page beside the session, so you can watch the dev server the agent works on without leaving Saturn. Type an address, or words to search for. Local links from chats, terminals and Forge, such as `localhost:3000` or an address on your private network, open there too; **Settings › Browser** can send every link there, or none.

**Pick** (the arrow in the browser's bar) outlines the element under the pointer. Click one and it goes to the session in front of you: a chat gets a picture of the element, its selector, a filtered HTML excerpt and selected computed CSS properties in the draft, a terminal session gets the picture's path. The picture is kept with the session's snapshots. Esc stops picking.

**Annotate page** (the pencil beside Pick) works with an open chat. Click up to 12 elements in the visible area. Click one again to remove it. Choose **Draw and review** to freeze the visible page, including any private information on screen. You can also skip element selection and draw directly on the screenshot. Use the pen, black out rectangles, undo strokes and write notes for the numbered elements. The page cannot receive pointer input while you draw.

Review the screenshot and the text under **HTML and CSS**. Blacking out pixels leaves text unchanged. Uncheck **Include page details** to omit the URL, title, selectors, HTML and CSS. **Add to draft** appends the image and your notes locally. Check the draft before sending it. **Discard** cancels the review.

The browser is WebKitGTK in the desktop app, with its own cookies and storage under `~/.local/share/saturn/browser`, apart from Saturn and from your other browser. Pages in it don't get Saturn's host or its connection to saturnd. Ctrl+L in a page goes to the address field. Downloads go to your Downloads folder. **Settings › Browser** sets the home page, the search engine and the starting zoom, and clears the site data. In the web UI, links open in a new tab instead.

## Emulator

**Emulator** (Ctrl+Alt+D, or the phone in the title bar) shows an Android emulator beside the session, live, on the machine the session runs on. Pick a running emulator or start an AVD from the list at the top. Click and drag to touch, scroll with the wheel, and type when the screen has focus; Ctrl+V types the clipboard. Back, home and recent apps sit under the screen. The apps button opens or installs the session's own Android app (an Expo `app.json` or a Gradle `applicationId` in the checkout, with the APK it has built) and the other apps you installed.

Since an agent drives the same emulator with `adb -s <serial>`, you see what it does as it does it. **Mark up** (the pencil) takes a full-size screenshot you can draw arrows, boxes and lines on; write what's wrong and send it. A chat gets the picture with your note and the emulator's serial, a terminal session gets the note and the picture's path. It is kept with the session's snapshots.

Closing the pane leaves the emulator running; the power button stops it. Saturn starts emulators headless with gRPC on localhost behind a token, which is how it gets the screen. An emulator started elsewhere without `-grpc` can't be shown, and the pane offers to restart it. **Settings › Emulator** sets the Android SDK, if Saturn doesn't find it in `ANDROID_HOME`, `~/Android/Sdk` or where the AVD last ran from.

## Forge

**Code review** (Ctrl+Shift+G) lists what waits on you across your GitHub and Forgejo accounts: pull requests where your review is requested, your own pull requests with CI and review state, and issues assigned to you. Filter by repository, author, branch, title or number. Saturn matches cloned repositories to projects by their remote URL.

Read the description and discussion in **Summary**, review comments in **Timeline**, and inspect the commit history in **Commits**. **Code** shows changed files and line comments in unified or split view. Mark files **Viewed** to track progress locally for this revision. Reading the review leaves your working copy alone.

Choose **Reviewers** on a PR to see pending requests. Search for people and teams with repository access, or enter an exact username. Review the additions and removals and select **Save reviewers** to send them to the host. **Cancel** discards your selection. Your account needs permission to change review requests.

With Vim mode enabled, **Space R** opens the reviewer picker in Code review. Use **J** and **K** (Shift held) for the next and previous inbox item, **j** and **k** to scroll, and **c** to open Code. In the diff, **j** and **k** move by line, **J** and **K** switch files, **]c** and **[c** jump between hunks, **gg** and **G** go to the ends, **v** toggles Viewed, and **Enter** opens the selected line in a local checkout. Press **q** to return to Summary.

- **Review with agent** checks the branch out in a hidden worktree, opens a shell there and opens the composer with a review prompt and the diff against the base branch attached. The prompt tells the agent not to push or comment.
- **Open in Saturn** opens the editor with a PR tab in a separate worktree at the fetched head. Open files from the diff or jump to a new line number or linked comment. Returning to the same revision reuses the worktree and preserves edits. Local edits are separate from the committed diff.
- **Approve** submits an approving review under your account, after a confirmation.
- **Start from issue** opens the composer on a new `issue-<number>-<title>` branch with the issue in the prompt.
- **Clone repository** clones a repo into the configured clone directory and adds it as a project.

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

**Docker Compose** (Ctrl+Shift+D, or the Docker Compose box in the thread panel) runs the docker compose file of the checkout you are in. Saturn uses `compose.yaml`, `compose.yml`, `docker-compose.yml` or `docker-compose.yaml` in the repo root, then a `compose.*.yml` in the root or a package folder, or the file you name in saturn.toml. A `docker-compose.override.yml` next to it is included, as compose itself would.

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

The Usage page and `saturn status` show plan limits for supported providers, plus CPU, RAM, load and running agents on the machine:

| Provider | Source | Limits |
| --- | --- | --- |
| Claude Code | Local signed-in CLI via `get_usage` and live rate-limit events | Reported windows, including model-specific limits |
| Codex | Local `codex app-server` via `account/rateLimits/read` and updates, asked once per [extra Codex account](#more-than-one-codex-account) | Reported windows |
| Antigravity | `agy -p /usage`, so agy must be signed in | per model group |
| Mistral Vibe | `MISTRAL_API_KEY`, `~/.vibe/.env` or the `ai.mistral.vibe` keyring entry | month |
| Grok | `GROK_AUTH` or `~/.grok/auth.json` | credits |
| Cursor | `CURSOR_AUTH_TOKEN` or `CURSOR_API_KEY` | month |
| OpenCode Go | `~/.local/share/opencode/auth.json` or `OPENCODE_API_KEY` | per window |

Sign in with the vendor CLI on each environment. Claude Code and Codex handle their own credentials. Saturn asks them for usage metadata without sending a prompt. An unavailable or incompatible CLI may report no limits. Other providers may use `secret-tool` to read keyring entries.

On a paired phone, open **Machines › Usage** on the desired machine. The selected period and model apply to recorded activity. Plan limits show the latest available windows for the whole account. Hub connections use the existing socket.

For JSON on one environment, run `saturn usage limits`, `saturn usage tokens` or `saturn usage cost`. The latter two group records by UTC day, provider and model. They default to today in UTC. For an inclusive range use e.g. `saturn usage cost --since 2026-12-01 --until 2026-12-14`. CLI and mobile use reported costs and bundled reference rates. Custom price overrides apply only on the desktop where you set them.

On **Usage › Agents**, filter by environment, provider, session or model. Select today, 24 hours, 7 days, 30 days or 90 days. The 24-hour view includes the current partial hour and 23 previous hourly buckets. The other views use local calendar days. With focus outside a form, press **C** for cost, **T** for tokens or **L** for limits. **Ctrl+Shift+1** through **4** select 24 hours, 7 days, 30 days and 90 days respectively. Cache savings estimate the difference between regular and cached input rates. Missing rates are marked separately. Switch the chart between processed tokens and estimated cost. Cache hit is the fraction of total input served from cache. Codex estimates for supported models use [standard short-context rates](https://developers.openai.com/api/docs/pricing/) from December 2026 with 30-minute cache writes. They omit speed and long-context adjustments. Model prices override USD rates per million tokens on this desktop. Reset removes the override. Unpriced records count towards activity and are flagged separately. A single user turn can produce several records across models or tool calls. Estimates cover recorded Saturn chat turns on responding machines, exclude outside CLI history and do not represent subscription invoices.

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
  saturn.pane({
    id: "scratch",
    title: "Scratchpad",
    mount(el, sessionId) {
      const field = document.createElement("textarea");
      field.placeholder = "Notes for " + sessionId;
      el.append(field);
    }
  });
  saturn.command({ id: "hi", title: "Say hi", run: () => saturn.toast("hi") });
}
```

| Call | Does |
| --- | --- |
| `css(text)` | Adds a stylesheet. |
| `layout({ sidebar, inspector, tabs })` | Moves or hides parts of the window: `sidebar` is `left`, `right` or `hidden`, `inspector` `right` or `left`, `tabs` `bottom` or `top`. |
| `slot(name, mount)` | Mounts an element in `sidebar.top`, `sidebar.bottom`, `titlebar` or `statusbar`. |
| `view({ id, title, icon, mount })` | Adds a page with a link in the sidebar. `icon` is one of Saturn's icon names. |
| `pane({ id, title, mount })` | Adds a panel to Session actions and the command palette. Each open session gets its own `mount(element, sessionId)`. |
| `command({ id, title, run })` | Adds a command to the palette. |
| `effect(fn)` | Runs `fn` again whenever the parts of `state` it read change. |
| `on(event, fn)` | Listens to a saturnd event, for example `session.changed` or `wiki.pages`. |
| `call(method, params)` | Calls saturnd, the same RPC the app uses (`packages/protocol`). |
| `open({ view })` / `open({ session })` | Shows a page (`board`, `wiki`, `<plugin>/<view>` …) or a session. |
| `toast(text, kind)` | Shows a message. |
| `state`, `id` | The app's live state, read-only, and the plugin's id. |

Open **Scratchpad** from Session actions or the command palette. Panes keep their DOM while you switch between open sessions. Closing the pane or its session tab, disabling the plugin or reloading it runs any cleanup returned by `mount`. Session layouts remember pane positions. Plugins handle persistence of their own content.

Each registration returns a function that undoes it. Everything a plugin registered is also undone when it is turned off or reloaded, and so is a function `activate` returns. A `mount` may return a cleanup function too. Errors show next to the plugin in Settings.

## Keys

**Ctrl+Shift+/** shows every shortcut, including your own, with a filter. The app shortcuts use Ctrl+Shift or Alt, so plain Ctrl+letter still reaches the terminal (Ctrl+C, Ctrl+R, Ctrl+W in a shell or in nvim).

| Keys | Action |
| --- | --- |
| Ctrl+Shift+P | Palette: sessions, commands, tests, actions |
| Ctrl+Shift+N | New agent session |
| Ctrl+Shift+/ | Keyboard shortcuts |
| Ctrl+, | Settings |
| Ctrl+` | New shell in the current project |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab in the current session, or switch sessions when only one tab is visible |
| Alt+1…9 | Jump to tab |
| Ctrl+Shift+W | Close tab (the session keeps running) |
| Ctrl+Shift+M | Switch a session between chat and terminal |
| Ctrl+Shift+T | Run the first test of the current session |
| Ctrl+Shift+S | Search threads and archives |
| Ctrl+Shift+E | Settle the current session |
| Ctrl+Alt+S | Snapshots: capture a window for the session |
| Ctrl+Shift+O | Browser: open or close |
| Ctrl+Alt+D | Emulator: open or close |
| Ctrl+Shift+B | Tasks |
| Ctrl+Shift+G | Code review and assigned issues |
| Ctrl+Shift+D | Docker Compose for the current checkout |
| Ctrl+Alt+U | Usage |
| Ctrl+Shift+C / Ctrl+Shift+V | Copy / paste in the terminal |
| Ctrl+Enter | Start, in the composer |
| Esc | Close a dialog or return to the current session |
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

GitHub Actions (`.github/workflows/ci.yml`) runs typecheck (the phone app included), `cargo test`, `bun test` and `bun e2e` in WebKit and Chromium on every pull request and every push to main. The WebKit job also launches the native Linux app with a temporary home and a local daemon on a virtual display. Run `nix develop -c scripts/test-desktop.sh` after `bun run build` on Linux to check the native window and connection locally. Add `--browser` to test navigation, site storage, host isolation and downloads in the embedded WebKit view against a temporary local site. A failed e2e run uploads its trace. A third job bundles the phone app for Android and iOS and builds its Android app, so a change that breaks the phone fails there.

## License

MIT, see [LICENSE](LICENSE).
