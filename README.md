# Saturn

A desktop workspace for coding agents. Run Claude Code, Codex, pi, Antigravity, Gemini, opencode and other CLIs as real terminal sessions, grouped by project and branch. Claude Code, Codex, pi and ACP agents (including Antigravity, Gemini and Vibe) also open as a native chat with full tool approvals, reasoning streams, citations and side chats — then switch back to the agent's own CLI on the same conversation.

Saturn is built for people who already live in agent CLIs and want one place for the work around them: branches and worktrees, tests that jump to `file:line`, pull request review, embedded browser element picking, screen recording with live drawing overlays, isolated per-provider logins, and sessions that keep running when the window closes or the machine is a server.

[What makes Saturn different](#what-makes-saturn-different) · [Trying it](#trying-it) · [Release channels](#release-channels) · [Documentation](#documentation) · [Architecture](#architecture)

## What makes Saturn different

- **Your agents, grouped by project and branch.** Sessions run Claude Code, Codex, pi, Antigravity, Gemini, opencode, Cursor, Mistral Vibe, or any custom command. A session on another branch gets its own git worktree, so main and a feature branch run side by side.
- **Chat and terminal on the same conversation.** Switch between native chat and the agent's own CLI with `Ctrl+Shift+M`. Highlight text to **Cite**, **Quote**, or **Ask in side chat**, then hand off selected messages back to your main draft.
- **Isolated provider accounts.** Sign in to Antigravity, Claude, Codex or pi directly from **Settings → Providers** with each account stored in its own isolated Saturn provider directory (separate from your terminal CLIs), or add multiple isolated accounts side by side.
- **A persistent headless Bun daemon.** `saturnd` (`packages/daemon`) owns PTYs, git worktrees, test runs, usage polling, Hub sync and the wiki schedule. Run it locally or on a remote server and connect from desktop, CLI or phone.
- **Snapshots with live drawing overlay.** Take window, screen or region screenshots and `wf-recorder` video recordings on Hyprland with a transparent drawing overlay (pen, arrow, box, highlight), or cross-platform screenshots via Electron `desktopCapturer`.
- **Embedded browser & visual canvas.** Open local apps inside Saturn's Electron `WebContentsView`, pick DOM elements straight into chat with screenshots + CSS/HTML, or iterate visually in the Design canvas.
- **Vim-driven pull request review & Spaces.** Review GitHub and Forgejo pull requests with unified/split diffs, and share Tasks & Docs across machines via Saturn Hub / Spaces.

Keyboard shortcuts and mouse controls both work. App shortcuts use `Ctrl+Shift` or `Alt`, so plain `Ctrl+<key>` still reaches the terminal.

## Reporting a bug

Open **Report a bug** from the thread menu, Settings or the command palette. Describe what you tried and what you expected. Review or delete the diagnostic details. They include connection and session state, tool counts and build information. Saturn leaves out messages, raw logs, file paths and account names.

**Copy report** works offline. **Copy & open GitHub** opens a [public issue draft](https://github.com/solidt-io/Saturn/issues/new). Paste the report, add a title and check any screenshots for private details before submitting. If Saturn cannot open, use the same link directly.

## Trying it

### Build and run from source

Saturn is pure TypeScript/Bun + Electron — no Rust toolchain is required for the daemon, CLI, or desktop app.

Requires [Bun](https://bun.sh) 1.4+ and Electron (or `nix develop` on NixOS).

```sh
nix develop          # optional on NixOS: bun, electron, ffmpeg, grim, slurp, wf-recorder
bun install
bun run desktop      # builds the UI + Electron host and starts Saturn (auto-starts saturnd)
```

### Install on Linux

From the checkout:

```sh
scripts/install.sh
```

The script installs `saturn`, `saturnd`, and `saturn-desktop` into `~/.local/share/saturn`, links wrappers in `~/.local/bin`, adds Saturn to the app menu, and enables `saturnd.service` as a systemd user unit. Previous installs are kept as `app.prev` for instant rollback via `saturn update --rollback`.

### Package installers (AppImage, `.deb`, `.dmg`, `.exe`)

```sh
bun --filter @saturn/desktop package
```

## Release channels

Saturn ships two open-source release channels:

- **Nightly (`nightly`)** — fast, frequent automated builds published from `main` whenever CI passes (`typecheck`, unit tests, and Chromium e2e).
- **Stable (`vX.Y.Z`)** — manually promoted from a verified nightly build once features are tested and settled.

Switch channels from **Updates** or run `saturn update nightly` or `saturn update stable`.

For local development, run `saturn update --local` inside a trusted Saturn checkout or pass its path as `saturn update --local /path/to/saturn`. This builds the working tree including uncommitted changes, checks desktop startup in Chromium, saves the previous install for rollback and restarts the managed daemon. Finish active terminal work first and reopen the desktop afterwards. The configured channel stays unchanged. A later channel update replaces the local build.

## Documentation

The full manual lives in [`docs/`](docs/README.md):

- [Getting started](docs/getting-started.md) — build, run, Linux and NixOS install, CLI
- [Packaging and updates](docs/packaging.md) — AppImage, DMG, Windows installer, release channels
- [Remote daemons](docs/remote.md) — servers, extra machines, settings sync
- [Phone app](docs/mobile.md) — pairing, Android updates, notifications
- [Agents, chat and bots](docs/agents.md) — command templates, ACP, chat/terminal switching, delegation, orchestrator
- [Projects, tests, commands and services](docs/projects.md) — worktrees, detection, `saturn.toml`, Docker Compose
- [Workspace, sessions and capture](docs/workspace.md) — panes, editor, snapshots, browser, emulator, voice
- [Tasks and wiki](docs/tasks.md) — local boards, markdown tasks, shared wiki and skills
- [Saturn Spaces](docs/spaces.md) — self-hosted team tasks and Markdown documents
- [Saturn Hub](docs/hub.md) — shared issues, one phone connection, personal workers
- [Code review](docs/forge.md) — GitHub and Forgejo review, diffs, reviewers
- [Usage](docs/usage.md) — plan limits, tokens and cost
- [Plugins, themes and keys](docs/plugins.md) — desktop extensions and shortcuts
- [Development and testing](docs/development.md) — typecheck, unit tests, e2e and CI
- [Architecture](docs/architecture.md) — daemon, desktop host, protocol and packages

## Architecture

Saturn is a TypeScript/Bun monorepo:

- **`packages/daemon`** (`saturnd`) — headless Bun WebSocket + SQLite daemon owning PTYs, git worktrees, chat drivers (Claude, Codex, pi, ACP), isolated provider auth, Snapshots, Hub, Forge, Wiki and updates.
- **`packages/cli`** (`saturn`) — Bun CLI talking to `saturnd` over the same protocol, plus MCP server integration.
- **`packages/desktop`** — SolidJS + xterm.js + CodeMirror renderer hosted in Electron (`packages/desktop/electron/`) with `WebContentsView`, element picking, and transparent Hyprland/cross-platform drawing overlay.
- **`packages/protocol`** — shared RPC types, WebSocket client, visual design schema and utilities.
- **`packages/mobile`** — Expo / React Native companion app.

## License

MIT, see [LICENSE](LICENSE).
