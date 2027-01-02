# Development and testing

Typecheck, unit tests, black-box daemon tests, desktop e2e and CI. Building and installing from a checkout is in [getting-started.md](getting-started.md).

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

`bun run daemon:bun` starts the TypeScript daemon against that home: it reads `state/token` and `state/saturn.db`, answers the desktop handshake (`hello`, `projects.list`, `sessions.list`, `wiki.status`) and serves the `design.*` methods. The Rust `saturnd` is still the default for PTYs and the rest of the protocol.

The tests in `tests/` and the e2e run start `target/debug/saturnd` (under `CARGO_TARGET_DIR` if that is set) in a temporary `SATURN_HOME`, or the binary in `SATURN_DAEMON_BIN`, with the `saturn` CLI next to it. `bun test` on its own skips the build and fails if the binaries are missing.

`bun e2e` builds the UI, starts saturnd in a temporary `SATURN_HOME` and drives the app in a headless browser. It adds a project, types into a shell, runs a project command from the palette, chats with a fake agent and checks that a reload or a daemon restart keeps everything. Only the host bridge (`window.ipc`) is replaced, by a stub with the same interface. WebKit is the default, since the app renders with WebKitGTK; `SATURN_E2E_BROWSER=chromium` checks the UI in a second engine. Outside Nix, run `bunx playwright install webkit` once. Inside `nix develop`, the browsers come from nixpkgs. `SATURN_E2E_TRACE=trace.zip` saves a Playwright trace you can open with `bunx playwright show-trace trace.zip`.

GitHub Actions (`.github/workflows/ci.yml`) runs typecheck (the phone app included), `cargo test`, `bun test` and `bun e2e` in WebKit and Chromium on every pull request and every push to main. The WebKit job also launches the native Linux app with a temporary home and a local daemon on a virtual display. Run `nix develop -c scripts/test-desktop.sh` after `bun run build` on Linux to check the native window and connection locally. Add `--browser` to test navigation, site storage, host isolation and downloads in the embedded WebKit view against a temporary local site. A failed e2e run uploads its trace. A third job bundles the phone app for Android and iOS and builds its Android app, so a change that breaks the phone fails there.

