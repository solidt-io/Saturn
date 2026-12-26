# Desktop packages, release channels and updates

How packaged desktop builds, Linux service updates and release channels work. Start from [getting-started.md](getting-started.md) if you are building from a checkout.

### Desktop packages and release channels

[Desktop release](https://github.com/solidt-io/Saturn/actions/workflows/desktop-release.yml) packages the shared desktop UI and a private copy of saturnd. Linux gets an x86-64 AppImage, macOS an Apple Silicon DMG and Windows an x64 installer. Windows runs local projects in the default WSL 2 distribution (use Ubuntu 24.04). Alternatively set `SATURN_URL` to a trusted WebSocket endpoint and `SATURN_TOKEN` to its token to use an existing daemon. Use wss outside loopback. The packaged app has its own data directory and stops its local service when the window closes. The packaged app does not yet include the native Linux browser, capture or voice integrations. The Linux installation in [getting-started.md](getting-started.md) retains those integrations and the persistent systemd service.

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

