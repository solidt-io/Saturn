# Saturn

A desktop workspace for coding agents. Run Claude Code, Codex, pi, Gemini, opencode and other CLIs as real terminal sessions, grouped by project and branch. Claude Code, Codex and pi can also open as a chat, then switch back to the agent's own CLI on the same conversation.

Saturn is built for people who already live in agent CLIs and want one place for the work around them: branches and worktrees, tests that jump to `file:line`, pull request review, and sessions that keep running when the window closes or the machine is a server.

> **Pre-release.** Saturn is under active development and is not yet packaged for general release. Packaged desktop installers and a general-release download are coming soon. Until then, build from source or use the Linux install script below. Preview and nightly builds may break.

[What makes Saturn different](#what-makes-saturn-different) · [Trying it](#trying-it) · [Documentation](#documentation) · [Architecture](#architecture)

## What makes Saturn different

- **Your agents, grouped by project and branch.** Sessions run the agent's own CLI — Claude Code, Codex, pi, Gemini, opencode, Cursor, Antigravity, Mistral Vibe, or a command you define — in a real terminal. A session on another branch gets its own git worktree, so main and a feature branch can run side by side.
- **Chat and terminal on the same conversation.** Claude Code, Codex and pi can open as a chat, then switch to the agent's CLI and back with `Ctrl+Shift+M`. The chat is rebuilt from the agent's own history, so work you did in the terminal shows up when you return. Gemini, opencode and Vibe chat over the Agent Client Protocol.
- **A persistent headless daemon.** `saturnd` owns the PTYs, worktrees, test runs and wiki schedule. With the Linux user service, sessions keep running when the window closes. Run the daemon on a server and connect from the desktop, CLI or phone.
- **Tests and commands from the repo you already have.** Saturn reads `package.json`, `justfile`, `Makefile`, `composer.json` and similar files. Failures link to `file:line` in your editor. A `saturn.toml` is optional, only when you want to override what was detected.
- **Vim-driven pull request review.** Code review lists GitHub and Forgejo pull requests waiting on you, with unified or split diffs, viewed-file tracking and Vim keys for moving through files, hunks and lines.
- **Desktop, server and phone.** The native Linux host uses a Rust window with WebKitGTK. Linux AppImage, macOS DMG and Windows installer builds share the same Solid UI. A companion phone app follows chats, answers approvals and can review pull requests on a paired machine.

Keyboard shortcuts and mouse controls both work. App shortcuts use Ctrl+Shift or Alt, so plain Ctrl+letter still reaches the terminal.

## Trying it

Saturn is not on a general-release download page yet. The current path is a source checkout.

### Rune desktop

Run `./scripts/saturn-rune.sh --sample` to try the [native Rune desktop](prototypes/rune/README.md) with an isolated conversation and editor. Run `./scripts/saturn-rune.sh --live` to connect to a running `saturnd`. Anomaly Rune UI owns the window. Edit [ui.rn](prototypes/rune/ui.rn) while the sample runs to change the layout with rune-rs. The launcher builds the Rust client on first use and accepts `--build` after Rust changes.

### Build from source

Building needs Rust (`cargo`), WebKitGTK 4.1 and libsoup 3 for the native Linux host, and [Bun](https://bun.sh) 1.4 or newer for the UI. Nothing needs Bun at runtime.

```sh
nix develop          # optional on NixOS: cargo, bun and the WebKitGTK libraries
bun install
bun desktop          # builds the UI, saturnd and the host, then starts the app
```

`bun desktop` starts `saturnd` if it is not already running.

### Install on Linux

From the checkout:

```sh
scripts/install.sh
```

The script builds into `~/.local/share/saturn`, puts `saturn` and `saturn-desktop` in `~/.local/bin`, adds Saturn to the app menu and enables `saturnd.service` as a systemd user unit. Run it again after pulling. On NixOS it runs itself inside `nix develop` and links the flake's `saturn` package, so the binaries and the WebKitGTK they load survive a garbage collection.

Full build, install, CLI and environment notes: [docs/getting-started.md](docs/getting-started.md).

### Deeper guides

| Topic | Guide |
| --- | --- |
| Desktop packages, preview / nightly / stable channels, Linux updates | [docs/packaging.md](docs/packaging.md) |
| Headless daemon, SSH tunnels, extra machines | [docs/remote.md](docs/remote.md) |
| Phone app, pairing, Android updates, notifications | [docs/mobile.md](docs/mobile.md) |
| Typecheck, unit tests, e2e and CI | [docs/development.md](docs/development.md) |
| Crate and package layout | [docs/architecture.md](docs/architecture.md) |

## Documentation

The rest of the manual lives in [`docs/`](docs/README.md):

- [Getting started](docs/getting-started.md) — build, run, Linux and NixOS install, CLI
- [Packaging and updates](docs/packaging.md) — AppImage, DMG, Windows installer, release channels
- [Remote daemons](docs/remote.md) — servers, extra machines, settings sync
- [Phone app](docs/mobile.md) — pairing, Android updates, notifications
- [Provider plugins and Mistral Vibe](docs/rune-providers.md) — use a subscription model or ship a new chat driver without rebuilding Saturn
- [Agents, chat and bots](docs/agents.md) — command templates, chat/terminal switching, delegation, orchestrator
- [Rune UI plugins](docs/rune-plugins.md) — inspect installed packages, [change a component](docs/rune-layout.md) or [replace Tasks](docs/rune-packages.md)
- [Desktop migration](docs/rune-migration.md) — check classic extensions and switch clients without changing their source
- [Personal Rune commands](docs/rune.md) — experimental live reload, session commands and test hooks
- [Rune desktop](prototypes/rune/README.md) — change Saturn’s Anomaly Rune UI layout, theme and key bindings with live Rune scripts
- [Projects, tests, commands and services](docs/projects.md) — worktrees, detection, `saturn.toml`, Docker Compose
- [Workspace, sessions and capture](docs/workspace.md) — panes, editor, snapshots, browser, emulator, voice
- [Tasks and wiki](docs/tasks.md) — local boards, markdown tasks, shared wiki and skills
- [Saturn Spaces](docs/spaces.md) — self-hosted team tasks and Markdown documents in a browser or separate desktop app
- [Saturn Hub](docs/hub.md) — shared issues, one phone connection, personal workers
- [Code review](docs/forge.md) — GitHub and Forgejo review, diffs, reviewers
- [Usage](docs/usage.md) — plan limits, tokens and cost
- [Plugins, themes and keys](docs/plugins.md) — desktop extensions and shortcuts
- [Development and testing](docs/development.md) — typecheck, unit tests, e2e and CI
- [Architecture](docs/architecture.md) — daemon, hosts, crates and packages
- [Product direction](docs/direction.md) — remaining work
- [T3 Code comparison](docs/t3-parity.md) — workflows checked against T3 Code

## Architecture

Saturn has two main parts:

- **`saturnd`** is a small headless Rust daemon. It owns PTYs, git worktrees, test runs, usage polling and the wiki schedule. Clients talk to it over WebSocket.
- **Saturn desktop** is a Solid + xterm.js client. The Linux service install uses a native Rust host. The AppImage, macOS DMG and Windows installer use Electron with the same renderer. The `saturn` CLI uses the same daemon API.

The daemon, CLI and [new native clients](docs/rune-plan.md) use Rust. The existing desktop uses TypeScript and `packages/mobile` contains the Expo app. See [the architecture guide](docs/architecture.md) and the [migration inventory](docs/rune-inventory.md).

## License

MIT, see [LICENSE](LICENSE). Upstream T3 Code portions are under [LICENSE-T3](LICENSE-T3).
