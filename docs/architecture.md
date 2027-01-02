# Architecture

How Saturn is split between the daemon, desktop clients, CLI and phone app. See also [product direction](direction.md) for remaining work.

A desktop workspace for coding agents with keyboard shortcuts and mouse controls. Sessions are real terminals running the agent's own CLI (Claude Code, Codex, pi, Gemini, opencode or anything else), grouped by project and branch. Claude Code, Codex and pi sessions can also be shown as a chat, and switch to their CLI and back on the same conversation. Tests and commands are read from the files the repo already has (package.json, justfile, Makefile, composer.json and so on), and test failures link straight to `file:line` in your editor.

Saturn has two parts:

- **saturnd** is a small headless daemon. It owns the PTYs, git worktrees, test runs, usage polling and the wiki schedule. With a persistent service, sessions keep running when the window closes. You can run it on a server and connect from elsewhere.
- **Saturn desktop** is a Solid + xterm.js client. The Linux service installation uses a Rust host with [wry](https://github.com/tauri-apps/wry), tao and WebKitGTK. The Linux AppImage, macOS DMG and Windows installer use Electron with the same renderer. Both clients and the `saturn` CLI connect to saturnd over WebSocket.

The daemon, CLI and native Linux host use Rust. The UI uses TypeScript.

The design domain is being ported to TypeScript/Bun in `packages/daemon`. It provides versioned design documents, history, proposals and a WebSocket transport that can open the same `SATURN_HOME` token and `saturn.db` as saturnd. The Bun daemon also answers the desktop handshake, project and session listing, shell PTYs, workspace file review, and Claude-style chats. The Rust `saturnd` remains the default runtime until the remaining protocol surface is ported.

```
crates/
  saturn-base/      protocol types, paths, config, git, images
  saturn-chat/      chat drivers for Claude Code, Codex, pi and ACP agents
  saturn-hub/       organization issues, documents, member keys and transcript storage
  saturn-spaces/    standalone team tasks and docs server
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
  mobile/     Expo phone app
tests/        black-box tests that drive the built saturnd and saturn over the wire, and the fake agents they use
```
