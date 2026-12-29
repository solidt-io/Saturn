#!/usr/bin/env python3
"""Exercise the resolved key map with an isolated real daemon and terminal."""
import argparse
from pathlib import Path
import tempfile
from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, OUT, click, wait_for, replace


def exercise(home, binary, daemon):
    OUT.mkdir(parents=True, exist_ok=True)
    config = home / "config"
    modules = config / "rune"
    modules.mkdir(parents=True)
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n[rune]\nenabled=true\n")
    (config / "init.rn").write_text("mod keys; pub fn setup() { keys::setup(); }")
    initial = '''
    pub fn setup() {
        saturn::opt("keys.leader", "Ctrl+Space");
        saturn::opt("editor.font", 16);
        saturn::command("user.test", "Test this checkout", run);
        saturn::map("<leader>tr", "user.test");
        saturn::map("<leader>fk", "focus:settings-keyboard");
        saturn::map("Ctrl+Shift+F", "test.first");
    }
    pub fn run(ctx) {
        saturn::sequence([saturn::tests::run(ctx.suites[0]), saturn::action("test.results")])
    }'''
    keymaps = modules / "keys.rn"
    keymaps.write_text(initial)
    (config / "keys.toml").write_text('[bindings]\n"test.first" = ""\n"view.settings" = "Ctrl+Shift+J"\n')
    (config / "ui.rn").write_text("mod body; pub fn layout(){body::build()}")
    layout = modules / "body.rn"
    original = (ROOT / "ui.rn").read_text().replace("pub fn layout()", "pub fn build()")
    layout.write_text(original)
    repo = home / "demo"
    repo.mkdir()
    (repo / "saturn.toml").write_text("[tests.unit]\nrun='echo one >> proof'\n[tests.other]\nrun='echo two >> proof'\n")
    proof = repo / "proof"
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Rune")
            sid = call(ws, "sessions.create", projectId=project["id"], kind="shell", title="Key test")["id"]
            args = ["--live", "--ui", config / "ui.rn", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(binary, home, args, 1496, 1000, env) as win:
                def show(key):
                    return wait_for(win, lambda e: key in e, key)

                def press(key):
                    show(key)
                    click(win, key)

                try:
                    press("home-thread-" + sid)
                    press("terminal-grid")
                    win.x("type", "--delay", "20", "echo same")
                    win.key("ctrl+space")
                    show("keys-continuations")
                    win.key("t", "Escape")
                    win.x("type", "--delay", "20", " > shell")
                    win.key("Return")
                    eventually(lambda: (repo / "shell").is_file(), "terminal input after cancelling leader")
                    assert (repo / "shell").read_text().strip() == "same"
                    win.key("ctrl+shift+t", "ctrl+shift+f")
                    # The disabled script binding leaves the built-in text finder available.
                    show("editor-picker")
                    win.key("Escape")
                    assert not proof.exists()
                    win.key("ctrl+space", "t")
                    show("keys-continuations")
                    win.snap(OUT / "leader.png")
                    win.key("r")
                    show("inspector-panel")
                    eventually(lambda: proof.exists() and proof.read_text().strip() == "one", "run first suite once")
                    replace(keymaps, initial.replace("suites[0]", "suites[1]"))
                    eventually(lambda: call(ws, "rune.status")["revision"] >= 2, "reload imported module")
                    win.wait(0.35)
                    win.key("ctrl+space", "t", "r")
                    eventually(lambda: proof.read_text().splitlines() == ["one", "two"], "second suite once")
                    old = show("saturn")["saturn"]["fill"]
                    replace(layout, original.replace("0x101113", "0x171217"))
                    wait_for(win, lambda e: "diagnostic" not in e and "inspector-panel" in e
                             and e["saturn"]["fill"] != old, "reloading only an imported UI module")
                    replace(layout, "pub fn build() { bad(")
                    show("diagnostic")
                    assert "terminal-grid" in show("inspector-panel")
                    replace(layout, original)
                    wait_for(win, lambda e: "diagnostic" not in e, "UI module recovery")
                    win.key("ctrl+shift+j")
                    show("settings-keyboard")
                    win.key("ctrl+space", "f", "k")
                    wait_for(win, lambda e: e.get("settings-keyboard", {}).get("focused"), "Rune focus mapping")
                    assert "command-filter" not in show("settings-keyboard")
                    win.key("Return")
                    press("command-filter")
                    win.x("type", "--delay", "25", "test.first")
                    win.wait(0.3)
                    win.snap(OUT / "key-inspector.png")
                    assert any("Unbound in keys.toml" in (e.get("text") or "") for e in win.inspect()["tree"]["elements"])
                    press("settings-rune")
                    show("setting-link-config.check")
                    win.snap(OUT / "rune-diagnostics.png")
                    assert proof.read_text().splitlines() == ["one", "two"]
                    print("Verified leader cancel, terminal typing, unbinding, test rule edits, UI modules and shortcut sources.")
                    press("settings-keyboard")
                    press("command-filter")
                    win.x("type", "--delay", "15", "test.first")
                    press("key-edit-test.first")
                    press("key-record")
                    win.key("ctrl+shift+r")
                    win.wait()
                    assert any("belongs to" in (e.get("text") or "") for e in win.inspect()["tree"]["elements"])
                    win.key("F8")
                    win.wait()
                    press("key-save")
                    eventually(lambda: call(ws,"keys.get")["bindings"].get("test.first")=="F8", "record shortcut")
                    press("settings-close")
                    press("terminal-grid")
                    win.key("F8")
                    eventually(lambda: len(proof.read_text().splitlines())==3, "recorded shortcut executes once")
                    win.key("ctrl+shift+j")
                    press("settings-keyboard")
                    press("key-edit-custom:new")
                    press("key-label")
                    win.x("type","--delay","16","Draft a review")
                    press("key-value")
                    win.x("type","--delay","16","Please check my branch")
                    press("key-record")
                    win.key("F10")
                    win.wait()
                    win.snap(OUT/"shortcut-form.png")
                    press("key-save")
                    eventually(lambda: len(call(ws,"keys.get")["custom"])==1,"save a custom prompt")
                    press("settings-close")
                    win.key("F10")
                    show("dialog-cancel")
                    assert any("Please check my branch" in (e.get("text") or "") for e in win.inspect()["tree"]["elements"])
                    press("dialog-cancel")
                    assert len(call(ws,"sessions.list"))==1
                    win.key("ctrl+shift+j")
                    press("settings-keyboard")
                    press("command-filter")
                    win.x("type","--delay","15","Draft a review")
                    press("key-edit-custom:0")
                    press("key-delete")
                    eventually(lambda:call(ws,"keys.get")["custom"]==[], "remove custom prompt")
                    press("command-filter")
                    win.key("ctrl+a")
                    win.x("type","--delay","15","test.first")
                    press("key-edit-test.first")
                    press("key-unbind")
                    eventually(lambda:call(ws,"keys.get")["bindings"]["test.first"]=="", "explicit unbind")
                    assert call(ws,"keys.get")["bindings"]["view.settings"]=="Ctrl+Shift+J"
                    print("Verified recording, conflict handling, one test run, prompt preview, removal and unbinding.")
                except Exception:
                    win.snap(OUT / "commands-error.png")
                    raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-commands-") as root:
        exercise(Path(root), args.binary, args.daemon)
