# Remote daemons, extra machines and sync

Run `saturnd` on a server, connect from another machine, and copy settings between environments. The phone app is in [mobile.md](mobile.md).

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

On Tailscale, use the server's Tailscale name or IP as the SSH destination. Keep the daemon port off the public internet. If your phone connects directly over a private VPN, [use --also-loopback](rune-mobile.md#keep-a-desktop-and-a-phone-on-the-same-daemon) to retain access for desktop clients on the same computer.

To see several machines at once, keep the desktop on your own daemon and add the others under **Settings › Environments**: a name, the address and the token `saturn token` prints there. Their projects and sessions show in the same sidebar, marked with the machine's icon, and new sessions in those projects start on that machine. The list shows which are connected and which Saturn version each runs, with a warning when it differs from this one; click the machine in the sidebar footer for a quick look and to pick another icon. Adding one saves its token to `<config>/machines/<name>.token` (mode 0600) and writes the same table you could write by hand:

```toml
[machines.odin]
url = "ws://127.0.0.1:7318"
token_file = "~/.config/saturn/odin.token"   # or token = "..."
icon = "🛰️"
```

The board, forge, wiki and keys stay on your own daemon.


### Sync

Each machine keeps its own settings, so a machine you sit at now and then does not get in the way of the one you use every day. **Sync** in Environments copies them from this machine to the ones you pick: the app's settings (`[app]`: appearance, Thread, machine icons), shortcuts (`keys.toml`), and plugins and themes (the plugins folder and `[plugins]`). **Sync now** copies once; **Keep in sync** sends each change made here a moment later, and catches up a machine that was offline when it is back. Only changes are sent, so a machine that starts with older settings does not overwrite the others, and a machine that already has the same writes nothing, which keeps two machines that sync to each other from echoing. Plugin files are added or replaced, never deleted, and the sync settings themselves (`sync_*`) stay on each machine. Saturn on the other machine needs the same version or newer.

