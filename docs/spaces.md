# Saturn Spaces

Spaces runs a team board and a Markdown library on one server. A teammate can open the web client in a browser, use the standalone native client on a desktop or Android phone, or join from Saturn. The server needs no Saturn daemon, repository, agent, cloud account or central service. Each server hosts one organization.

## Try it on Linux

Extract the Linux x86-64 server archive, open a terminal in the extracted directory and run the following commands. The server binary includes the web client.

```sh
./saturn-spaces init "My team"
./saturn-spaces invite "Alice"
./saturn-spaces serve
```

Copy the key printed by the second command. Open <http://127.0.0.1:7490> and paste the key. The server uses the local directory `spaces-data` and listens on loopback by default. Stop it with Ctrl+C and run the last command again to resume. To keep the data somewhere else, pass the same `--data /path/to/private-directory` before each command.

The optional [Rune desktop app](../clients/spaces/README.md) runs as `saturn-spaces-desktop` or `saturn-spaces-desktop.exe`. Enter the server origin and your member key. It remembers the server address, theme and board layout. The member key stays in memory. Sign out on shared devices. The preview has no automatic updater.

For the legacy Linux app, make the AppImage executable and launch it. On NixOS use `appimage-run ./Saturn-Spaces-*.AppImage`.

## Private Unix socket

On Linux and macOS, the server can also serve HTTP on a Unix domain socket. This starts one standalone Spaces instance without opening any TCP port. It serves the same website, issues and docs. Run the server and your reverse proxy under the same user account. Give the proxy a separate HTTPS origin, for example `https://spaces.example.com`. Both the browser and the native client use that origin.

```sh
mkdir -p -m 700 "$HOME/.local/run/spaces"
./saturn-spaces --data "$HOME/.local/share/spaces" init "My team"
./saturn-spaces --data "$HOME/.local/share/spaces" invite "Alice"
./saturn-spaces --data "$HOME/.local/share/spaces" serve "unix:$HOME/.local/run/spaces/team.sock"
```

Check the listener from a second terminal.

```sh
curl --fail --unix-socket "$HOME/.local/run/spaces/team.sock" http://localhost/health
```

Caddy can proxy HTTP to a local socket. The Rune server archive includes `Caddyfile.example`. Adjust the domain and absolute socket path for the service user. Validate the adapted site with `caddy adapt --config Caddyfile.example --adapter caddyfile` before adding it to your Caddy configuration.

```caddyfile
spaces.example.com {
    reverse_proxy unix//home/spaces/.local/run/spaces/team.sock
}
```

The socket is private (0600). Its parent directory must exist and only its owner may have write permission. The server refuses to overwrite an existing socket or file. Ctrl+C and SIGTERM clean up the socket. After a crash, check that the old server has exited before removing any stale socket. Use a distinct data directory and socket path for each organization. Invitations and revocations apply to a single data directory.

## Docker Compose

From the repository root, build and initialize a new server once. Use the same Compose file and project name for each command. For the Rune web client select `compose.rune.yaml`. The legacy build uses `compose.yaml`.

```sh
cd packaging/spaces
export COMPOSE_FILE=compose.rune.yaml
docker compose build
docker compose run --rm spaces init "My team"
docker compose run --rm spaces invite "Alice"
docker compose up -d
```

Compose publishes port 7490 on the host's loopback interface. The container runs as UID 10001 and stores the database in a named volume mounted at `/data`. Check the server with `curl --fail http://127.0.0.1:7490/health`. Use `docker compose down` to stop it. Removing the volume also deletes the workspace. Both builds use the same named volume under the same Compose project. To switch clients, stop the existing deployment and back up the data first. Select the other Compose file and run `docker compose up -d --build`. Existing teams keep their memberships and database. Skip initialization and new invitations.

For team use, put a TLS reverse proxy in front of this listener. Give Spaces its own HTTPS origin at the root path. Forward the Authorization header. An example Caddy configuration for a proxy running on the host follows.

```caddyfile
spaces.example.com {
    reverse_proxy 127.0.0.1:7490
}
```

Only publish the standalone Spaces listener. It serves the web application, health check, and two authenticated endpoints, `POST /hub/issues` and `POST /hub/docs`. It has no route to a shell, machine RPC, repository or chat history. Set limits on request rates and keep access logs free of credentials. Test your TLS endpoint before inviting the team.

## Membership and backup

A server administrator manages members from the host. For Compose, substitute `docker compose run --rm spaces` for `./saturn-spaces`.

```sh
./saturn-spaces members
./saturn-spaces invite "Bob"
./saturn-spaces revoke "Bob"
```

Each member has a unique key. Send it privately. Only its digest is stored on the server. To replace a lost key, revoke the member and invite them again. Revocation also clears their issue assignments. A page already loaded in a client can remain visible after revocation. Subsequent requests require a valid key.

**Every member can read and edit all team tasks and pages, including deleting pages and reading their previous versions.** Existing Saturn Hub member keys gain the same access to shared pages when the Hub is upgraded. Use separate servers and data directories for teams that need isolation. Machine tokens are never needed in Spaces.

Stop the server before copying its entire data directory, including `spaces.sqlite`, or use SQLite's online backup API. Keep backups private. Restore to a stopped server with the same directory permissions. Make a backup before replacing the binary or rebuilding the container. Run one server per database on local storage.

## Connect Saturn

Use a Saturn desktop and daemon build with Docs support. Under **Settings → Environments → Join a Hub or Spaces server**, enter the server origin and your own member key. For local testing, use `http://127.0.0.1:7490`. Open **Tasks → Shared tasks → Docs**. The browser and Saturn now see the same pages and tickets. A Saturn daemon can host its own Hub or join one server at a time. Joining leaves existing local data in place.

**Tasks → Docs** in the project sidebar opens a private library on your own daemon. Each project and the general All projects view have their own library. Personal tasks and documents stay private. To share a document, export its Markdown and import it in the team library. A Markdown file contains the body. The page title supplies the filename. Set the parent and task again in the destination library and review internal links, which refer to local page IDs.

## Write and share

- Start from a blank page, a project brief, meeting notes or a decision record. Select a parent to nest the page. Search matches both titles and Markdown bodies.
- Use **Preview** to check headings, tables, lists, task boxes, code and quotes. Raw HTML is displayed as text and remote images are suppressed. Page bodies have a 256 KiB limit.
- Save with Ctrl+S or Cmd+S. Choose **Link page** for a reference that survives a rename. **Copy link** in Spaces produces a web address with a page ID. Recipients sign in with their own key.
- Choose **Linked docs** on a saved task to see its pages or create one with the task already selected. The task button under the page title reopens the ticket.
- Use **Refresh** to fetch a teammate's latest edit. If another member saved first, keep your draft with **Save a copy**. Use **History → Restore as draft** to restore earlier content as a new version. Page placement follows the current tree. Move children before deleting a page. Deletion removes the page and its revision history.

This preview supports versioned edits. There is no live co-editing, per-page access policy, attachment storage or offline synchronization. The [separate Spaces app](../clients/spaces/README.md#native-mobile) has an ARM64 Android development build and an iOS build recipe. The Saturn mobile chat client remains a separate install with separate credentials. Browser users can also open Spaces on a phone.

## Build from source

For the native desktop and WebAssembly app, follow the [Rust and Rune build instructions](../clients/spaces/README.md#build-from-the-repository-root). The server embeds the Rune web folder when built with `SATURN_SPACES_RUNE_UI`. Set only one web folder variable per build. With neither variable, Cargo builds an API-only server.

The manual **Spaces downloads** workflow builds the standalone native desktop archives and Linux x86-64 server with the Rune browser client. It also retains the legacy archives and tests both server variants against one temporary database.

### Legacy client for rollback

From the repository root, install Bun and Rust, then run the following commands.

```sh
bun install --frozen-lockfile
bun --filter @saturn/desktop build:spaces
SATURN_SPACES_UI="$PWD/packages/desktop/dist-spaces" cargo build --release --locked -p saturn-spaces
./target/release/saturn-spaces --help
```

The legacy desktop client is packaged separately after the web build.

```sh
cd packaging/desktop
npm ci --ignore-scripts
npx electron-builder --config spaces-builder.cjs --publish never
```

The legacy workflow jobs produce Linux AppImage, macOS universal DMG, Windows installer and Linux x86-64 server artifacts. These downloads are separate from the Saturn stable and nightly channels. Preview builds are unsigned on Windows and ad-hoc signed on macOS.
