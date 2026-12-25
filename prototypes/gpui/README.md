# Saturn on gpui, a prototype

A native window (Rust, gpui) whose layout, sidebar and chat can be replaced by native Rust plugins while it runs.
The plugin system is [gpui-plug](../../../dev/gpui-plug/README.md), expected in `~/dev/gpui-plug` next to `~/Saturn`.
It connects to the saturnd on this machine and to every machine under `[machines]` in Saturn's `config.toml`, so the
threads and the messages you send are real. `SATURN_HOME`, `SATURN_URL` and `SATURN_TOKEN` work as they do for the CLI.

    cd prototypes/gpui
    nix develop path:$PWD --command cargo run --release

Add `-- --sample [transcript.jsonl]` for made-up threads, or a Claude Code transcript, without saturnd.

Still only in the ordinary window: new threads, terminals, answering an agent's questions, sending images, diffs,
choosing model, machine or worktree, sub-agents and settings. The app does not start saturnd, and it reads the machines
only when it starts.

`sdk/` is what plugins see and `app/` is the program, with Core in `app/src/core`. Build the plugins from `nix develop path:$PWD`, and install
them while the app is open:

    cargo install --path ~/dev/gpui-plug/crates/cli
    gpui-plug sdk --package saturn-sdk --out sdk-dist
    cd examples/chat-terminal
    gpui-plug build --sdk ../../sdk-dist --install ~/.config/saturn-gpui/plugins

Saturn asks before it uses a new plugin. "Plugins" in the sidebar, or Ctrl+, (⌘, on macOS), opens the list. What Saturn comes
with is one entry there, Core, whose parts can be turned off one by one; the layout can only be replaced. Turning a plugin
off brings Core's part back. The choices are in `choices.json` next to the plugins.

`examples/layout-right` moves the sidebar. Pack the SDK again after
changing `sdk/` or gpui-plug; until then the app says that the plugins are for another version.

`bench/run.ts` measures start-up, memory and frames, with Saturn's chat built in (`own`) and the same source file as a
plugin (`plugin`). It needs `bench/same-chat` and `examples/chat-terminal` built.
