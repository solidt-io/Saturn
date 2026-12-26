# Getting started

Build Saturn from a checkout, run the desktop app, or install the Linux service. Packaging, release channels and updates are in [packaging.md](packaging.md). A daemon on another machine is in [remote.md](remote.md). Tests and CI are in [development.md](development.md).

## Running it

Building needs Rust (cargo), WebKitGTK 4.1 and libsoup 3 for the desktop host, and [Bun](https://bun.sh) 1.4 or newer for the UI. Nothing needs Bun at runtime.

```sh
nix develop          # optional on NixOS: cargo, bun and the WebKitGTK libraries
bun install
bun desktop          # builds the UI, saturnd and the host, and starts the app; it starts saturnd if it isn't running
```

The host serves the UI from `SATURN_UI`, from `share/saturn/ui` next to its binary or from this checkout's `packages/desktop/dist`. It starts the `saturnd` next to its own binary, or `SATURN_DAEMON`. `SATURN_DEV_URL` points it at a Vite dev server.

To install it for yourself on Linux, run `scripts/install.sh` from the checkout, and again after pulling. It builds the binaries into `~/.local/share/saturn/app` and the UI into `~/.local/share/saturn/ui`, puts `saturn` and `saturn-desktop` in `~/.local/bin`, adds Saturn to the app menu and enables `saturnd.service` as a systemd user unit. Running it again leaves a running saturnd alone; `systemctl --user restart saturnd` switches when you are ready, and brings the running terminals back. On NixOS the script runs itself inside `nix develop` and links the flake's `saturn` package, so the binaries and the WebKitGTK they load survive a garbage collection.


## CLI without the desktop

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

