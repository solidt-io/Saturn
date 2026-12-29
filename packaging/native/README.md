# Saturn native preview

The `licenses` directory contains the desktop fonts' terms. The renderer and its bundled math fonts have their notices in `licenses/rune`. Both desktop executables use these resources.

This optional build contains the Rust CLI, daemon, Rune UI desktop and standalone Spaces client. Launch Spaces directly with `bin/saturn-spaces-desktop`. No Node, Bun, browser shell or JavaScript bundle is required to launch either desktop. Browser development tools may separately open a browser engine. Use the existing stable client for workflows still under migration.

Verify the archive against a trusted checksum before running its installer. The included manifest detects incomplete files. It does not authenticate a publisher.

```sh
python3 install.py --verify
bin/saturn desktop --rune --sample --bundled
python3 install.py
```

The installer reports the path to the new CLI. It keeps existing commands, service units, configurations and worktrees intact. Start the new daemon with `bin/saturn daemon` only if no daemon is already serving your chosen Saturn home. Run `bin/saturn desktop --rune` to attach to that daemon. Use `--window-id work` for an independent desktop window. The desktop can be closed while agents continue.

With the updated CLI on PATH use `saturn desktop --set-default rune` or `python3 install.py --select` to make `saturn desktop` prefer Rune. Use `saturn desktop --legacy` for one launch of the existing `saturn-desktop`. Use `saturn desktop --set-default legacy` to reset the preference. `python3 install.py --rollback` switches to the preceding native package on disk. It leaves active processes and previous service installations running.

For a clean trial set `SATURN_HOME` to a private, empty directory before launching any commands. The app’s **Bundled** mode (`--bundled`) bypasses personal desktop layouts and packages. Start the daemon with `--no-rune` to disable personal daemon scripts independently.
