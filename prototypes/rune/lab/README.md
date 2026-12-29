# Saturn Rune lab

A standalone desktop experiment combining [Rune scripts](https://github.com/rune-rs/rune) and [Anomaly Rune UI](https://github.com/anomalyco/rune). The two dependencies have distinct Cargo aliases. It uses no TypeScript, webview, daemon, model credentials or live agent. All chats stay in memory.

From the repository root, with a recent stable Rust toolchain, run

```sh
cd prototypes/rune/lab
cargo run --locked --bin saturn-rune-lab
```

The first build fetches a pinned Anomaly revision. After that you can launch `../target/debug/saturn-rune-lab` directly. By default it reads scripts from the prototype source directory. Set `SATURN_RUNE_DIR` to point to a personal copy of the scripts.

## Try it live

1. Type a draft. Press **Swap panels**. The layout and accent change while the draft survives.
2. In **Live layout**, change `258` to `320` and click **Apply**. The editor previews changes in memory. **Reset** reads the latest disk version. Saving `ui.rn` externally replaces the preview. Use an editor for persistent changes.
3. From a second terminal in this directory, run `cp -n examples/tools.rn panels/tools.rn`. The new Tools panel appears in the sidebar. Edit its button labels, then move the file out of `panels/` to unload it. Broken panel edits leave the last working panel set mounted.
4. Click a quick prompt and send it. Edit `replies.rn` for the next message. The VM computes the answer locally and Rust reveals it incrementally.

Each regular `panels/*.rn` file exports `pub fn panel()` returning a list of up to 16 widgets. Use `ui::heading(title)`, `ui::text(body)`, `ui::prompt(label, draft)` or `ui::button(label, action)`. Known actions are `swap`, `new` and `reset`. The main script exports `layout(right)` and chooses the order of two slots, a sidebar width from 210 to 360, an RGB accent and a toolbar action.

## How it works

The host checks local files every 400 ms. On a change, rune-rs compiles the script into bytecode. The small API in `src/script.rs` returns descriptions that Rust validates before replacing the current layout. Both sidebar positions are evaluated on reload. Anomaly Rune UI draws the native elements and handles focus, editing, animations and pointer input in `src/view.rs`. New combinations of these controls require only a script. A new widget type needs a Rust binding and renderer implementation.

Use trusted scripts only. Execution has instruction and allocation budgets, but compilation and callbacks run in the app process. This experiment provides no security isolation. It targets desktop and has been tested on Linux.

## Verify

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo run --locked --bin saturn-rune-lab -- --snap /tmp/saturn.png --scale 1
cargo run --locked --bin saturn-rune-lab -- --scene swapped --snap /tmp/saturn-right.png --scale 1
```

Run the tests with the original example scripts. They use those files as fixtures in temporary directories.
