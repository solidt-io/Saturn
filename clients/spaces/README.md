# Standalone Spaces with Rune UI

The standalone app opens a team's shared board and Markdown library with a member key. It works independently of Saturn, a daemon, an agent or a checked-out project. Both native and browser builds use the same Rust implementation of [issues](../../prototypes/rune/src/pages/spaces/issues.rs), [documents](../../prototypes/rune/src/pages/docs.rs) and [Markdown](../../prototypes/rune/src/chat/markdown.rs) as the integrated desktop.

Anomaly Rune UI draws the desktop window and the browser canvas. The web build runs WebAssembly and loads a small JavaScript bootstrap and generated browser bindings. The app builds without Node, Bun, TypeScript or Electron. The standalone app does not load daemon extensions. Use [Tasks inside Saturn](../../docs/rune-spaces.md) for private boards, agent handoff and Rune script extensions.

## Open a workspace

1. Ask a team administrator for the server origin and your own member key. For a first local team, follow the [Spaces server guide](../../docs/spaces.md).
2. Run `bin/saturn-spaces-desktop` from a native Saturn archive or `saturn-spaces-desktop` from a standalone archive. On Windows the executable ends in `.exe`. Enter the HTTPS origin, for example `https://spaces.example.com`. Plain HTTP works only on loopback, including `http://127.0.0.1:7490`. Give the app the final origin without a path. Browser users open the server URL directly.
3. Paste your member key and select **Connect**. Under **Tasks**, use **New issue** or press `c` outside a text field. Use `/` to search. Choose **List** or **Kanban**, combine filters, move issues by dragging or with Shift+Left and Shift+Right, and open a saved issue to add a sub-issue, comment or copy the issue. Parent cards count completed sub-issues. **Refresh comments** preserves drafts. Press Ctrl/Cmd+Enter to post a multiline comment.
4. Choose **Linked docs** on an issue to see or create its pages. **Docs** opens the whole library. Select a template, choose a parent and edit in Markdown. Ctrl/Cmd+B and Ctrl/Cmd+I format a selection. Ctrl/Cmd+S saves. Use **Copy link** to share a page. A link like `https://spaces.example.com/#page-7` opens after the recipient signs in.
5. The board checks for changes every five seconds when open without an issue editor. For documents, use **Refresh**. If someone saved first, keep your version with **Save a copy**. To recover a previous version choose **History**, **Restore as draft**, then save. **Export** transfers a page body as Markdown. The desktop asks for a local path and refuses to overwrite a file. Browsers download the file. **Import Markdown** opens a draft for review.
6. Save or export before leaving. Edits live in this window until saved. Sign out on shared devices. A request already sent can still complete on the server. Late responses from a previous login are disconnected from the current workspace.

Every member can edit every issue and page in the organization. The Rust [member client](src/member.rs) supports only authenticated POST requests to `/hub/issues` and `/hub/docs`. The browser uses its own origin. Both clients refuse redirects and limit responses to 32 MiB with a 15-second request timeout. The client never saves the key. A request in progress retains its key in memory until completion. Server-side revocation blocks subsequent requests. Previously viewed information can remain visible.

The [Markdown controls](../../docs/rune-rendering.md) include source and zoom controls for Mermaid, local formula typesetting, code wrapping and a table copy menu. The server bundles the renderer’s assets. No browser extension or external CDN is needed. The web clipboard requires browser permission and HTTPS or a loopback origin. Document code cannot launch a terminal.

The browser stores only theme and board layout in local storage. The standalone desktop also remembers the last successfully joined server. Its `saturn-spaces/preferences.json` file lives under `$XDG_CONFIG_HOME` or `~/.config` on Linux, `~/Library/Application Support` on macOS and `%APPDATA%` on Windows.

## Build from the repository root

Use stable Rust and Git. The app has an independent workspace and lockfile. On Linux use the [native graphics dependencies](../../prototypes/rune/README.md).

```sh
cargo run --locked --manifest-path clients/spaces/Cargo.toml --bin saturn-spaces-desktop
cargo build --release --locked --manifest-path clients/spaces/Cargo.toml --bin saturn-spaces-desktop
```

The second command creates `clients/spaces/target/release/saturn-spaces-desktop` by default. To share the main Rune desktop dependency cache, add `--target-dir prototypes/rune/target` to native builds and tests. The [Linux archive script](../../scripts/package-native.py) uses that location.

### Native mobile

Spaces has its own identifier, `dev.saturn.spaces`, on Android and iOS. Use a dedicated HTTPS origin reachable from the phone and one Spaces member key per person. A loopback URL on a phone refers to the phone itself. A Saturn machine token is a different credential. A browser can open the same HTTPS origin directly. Choose the [Saturn mobile app](../../docs/rune-mobile.md) separately for agent chat.

The app uses the Rune renderer, the shared Rust board and document components and the member-only transport. It takes the screen insets and software keyboard into account. App preferences remember the origin, theme and list layout. Paste a member key again after restarting. The app does not install a daemon, mount a workspace, run extensions or send chat.

**Android.** Install JDK 21, Gradle 9.4.1, Android SDK 36 with build tools 36.0.0, NDK 29.0.14206865 and Rust with the ARM64 target. Set ANDROID_HOME and run the following at the repository root.

```sh
rustup target add aarch64-linux-android
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/29.0.14206865"
bash clients/spaces/android/build.sh
```

The build checks JNI exports, alignment and the debug signature. Look for `saturn-spaces/android/spaces-arm64-debug.apk` under `CARGO_TARGET_DIR`, which defaults to `prototypes/rune/target`. Keep the local test keystore private if you want to install updates with the same test identity. Only the development variant is enabled.

**iOS.** Use macOS with Xcode and Apple's SDK. The simulator build targets Apple Silicon. A device build requires your own development identity and a matching profile for `dev.saturn.spaces`.

```sh
rustup target add aarch64-apple-ios-sim aarch64-apple-ios
bash clients/spaces/ios/build.sh sim
# With IOS_SIGN_IDENTITY and IOS_PROFILE set
bash clients/spaces/ios/build.sh device
```

### Keyboard

On Tasks, press `c` to create an issue or `/` to search. Enter focuses the first match. Press Enter again to open it. Use `j k`, `h l` and `gg G` to move. Shift+Left and Shift+Right change the stage. Press `d` for Docs. In Docs use `/` to search titles and text, `j k` to move, `h l` to fold and expand branches, `c` to create, `i` to edit the open page and `t` to return to Tasks. Save with Ctrl/Cmd+S. F6 leaves a text field in the native client. In browsers F6 can belong to the browser. Tab also leaves a single-line input.

### Server with the Rune browser client

Use Python 3, Rust's WebAssembly target and the wasm-bindgen CLI matching `Cargo.lock`. The helper prints one absolute directory to stdout. Cargo embeds a fixed list of public assets and the generated JS snippets into the server. The build also compiles the Mermaid worker from the same locked Rune checkout and copies the typesetter and font pack into the bundle. Keep the entire folder together. Runtime notices are available at `/notices.txt`.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked --bin wasm-bindgen
web="$(python3 -B clients/spaces/build_web.py)"
SATURN_SPACES_RUNE_UI="$web" cargo build --release --locked -p saturn-spaces
./target/release/saturn-spaces --help
```

Run the resulting server with the [usual init, invite and serve commands](../../docs/spaces.md). The optional [Unix domain socket](../../docs/spaces.md#private-unix-socket) allows a same-user reverse proxy to serve both the browser client and the member API without a public TCP listener on the backend. For teams, use a dedicated HTTPS origin and forward the authorization header. A browser needs JavaScript and WebAssembly enabled. The server serves WebAssembly as `application/wasm` and negotiates gzip for both the application and Mermaid modules. Its public files revalidate using ETags. Member responses use `Cache-Control: no-store`.

### Docker and rollback

From the repository root use the following commands for a **new** team.

```sh
docker compose -f packaging/spaces/compose.rune.yaml build
docker compose -f packaging/spaces/compose.rune.yaml run --rm spaces init "My team"
docker compose -f packaging/spaces/compose.rune.yaml run --rm spaces invite "Alice"
docker compose -f packaging/spaces/compose.rune.yaml up -d
```

Both Compose files use the same named volume under the same Compose project. To switch an existing deployment, stop its service, back up the entire private data directory or volume and start the other build against that same data. Run only one server per database. Preserve the project name, volume, port and origin. Skip `init` and `invite` when reopening a team. For the legacy browser build use `packaging/spaces/compose.yaml` with `up -d --build`. Never remove the data volume when switching clients.

A source build with `SATURN_SPACES_UI` selects the [legacy browser UI](../../docs/spaces.md). A build with neither variable produces the API-only server. Setting both UI variables is rejected. All three builds share the Spaces membership and database code. The optional [Spaces downloads workflow](../../.github/workflows/spaces.yml) packages the Linux x86-64 server and separate native desktop executables for the Linux, macOS and Windows runners alongside the earlier downloads. These are preview archives without a publisher signature or an automatic updater.

## Verify the clients

Use disposable local databases. These commands exercise the Rust tests and a private Linux window. The desktop test uses Xvfb, xdotool, a Vulkan driver such as Mesa lavapipe, and Python with `websockets`. The optional `--out DIRECTORY` saves screenshots.

```sh
cargo test --locked -p saturn-hub -p saturn-spaces
cargo test --locked --manifest-path clients/spaces/Cargo.toml --lib
cargo build --locked --manifest-path clients/spaces/Cargo.toml --bin saturn-spaces-desktop
cargo build --locked -p saturn-spaces
python3 -B clients/spaces/tests/desktop.py \
    --binary clients/spaces/target/debug/saturn-spaces-desktop \
    --spaces target/debug/saturn-spaces
```

The [integrated regression](../../docs/rune-spaces.md#verification) also opens a second private window running Saturn. It checks concurrent edits across both applications and keeps a member signed in while the Saturn user disables and restores the planner.

The browser regression uses Node 24 and Playwright as test tools. Set `SATURN_E2E_EXECUTABLE` to a local Chrome or Chromium executable with its sandbox available. Run this after building the release server with `SATURN_SPACES_RUNE_UI`.

```sh
runner="$(mktemp -d)"
npm install --prefix "$runner" --ignore-scripts --no-save playwright@1.64.1
NODE_PATH="$runner/node_modules" SATURN_E2E_EXECUTABLE="$(command -v google-chrome)" \
    SPACES_BINARY="$PWD/target/release/saturn-spaces" \
    node --test clients/spaces/tests/web.mjs
```

The test uses two independent browser contexts, blocks external requests and covers linked tasks, conflicts, drafts, narrow screens, formula and diagram assets, zoom, copying a table image, history, file selection, downloads and revocation. Set `SPACES_E2E_OUT` to save screenshots. To verify a cold upgrade and rollback with two unpacked release archives on Linux, run the following against the two server binaries.

```sh
python3 -B clients/spaces/tests/upgrade.py \
    --legacy legacy/saturn-spaces --rune rune/saturn-spaces
```

That test creates a fresh team and reopens its database four times. It checks active and revoked keys, issue activity, comments, assignment cleanup, links, stale writes and earlier revisions.
