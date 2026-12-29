#!/usr/bin/env python3
"""Exercise a real Rust daemon with a private test home and a local /bin/sh.

No configured agents, project files, or installed Saturn service are required.
The window is isolated by native.Window. The only commands run by the daemon
write proof files inside the disposable test directory.
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import selectors
import subprocess
import tempfile
import time

from websockets.sync.client import connect

from native import Window
from workspace import ROOT, click, near, replace, wait_for


@contextlib.contextmanager
def local_daemon(binary, home):
    with (home / "daemon.log").open("w") as log:
        env = {k: os.environ[k] for k in ("PATH", "LD_LIBRARY_PATH", "LANG", "TZ") if k in os.environ}
        env.update(HOME=str(home), SATURN_HOME=str(home), SHELL="/bin/sh", GIT_CONFIG_NOSYSTEM="1")
        proc = subprocess.Popen(
            [binary.resolve(strict=True), "--host", "127.0.0.1", "--port", "0", "--desktop-child"],
            env=env, cwd=home, stdout=subprocess.PIPE, stderr=log, stdin=subprocess.PIPE, text=True)
        try:
            with selectors.DefaultSelector() as poll:
                poll.register(proc.stdout, selectors.EVENT_READ)
                if not poll.select(timeout=15):
                    raise RuntimeError("The test daemon did not start")
            ready = proc.stdout.readline().strip()
            if " listening on 127.0.0.1:" not in ready:
                raise RuntimeError((home / "daemon.log").read_text()[-2000:])
            yield f"ws://127.0.0.1:{int(ready.rsplit(':', 1)[1])}"
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=8)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def call(ws, method, /, **params):
    # One request at a time on the observer connection, with events interleaved.
    ws.send(json.dumps(dict(id=1, method=method, params=params)))
    while True:
        response = json.loads(ws.recv(timeout=10))
        if response.get("id") != 1:
            continue
        if "error" in response:
            raise RuntimeError(f"{method} failed with {response['error']}")
        return response["result"]


def eventually(check, reason):
    until = time.monotonic() + 8
    while time.monotonic() < until:
        if result := check():
            return result
        time.sleep(0.06)
    raise AssertionError(reason)


def exercise_plugins(window, ws, layout):
    def installed():
        return {p["id"]: p for p in call(ws, "plugins.get")["plugins"]}

    click(window, "settings-plugins")
    wait_for(window, lambda e: "installed-classic-lens" in e and "installed-daemon-tasks" in e, "one live installed plugin inventory")
    click(window, "package-tab-desktop")
    toggle = "plugin-toggle-lens"
    tree = wait_for(window, lambda e: toggle in e and not e[toggle]["inert"],
                    "the local plugin inventory")
    assert "Code Lens" in tree[toggle]["label"]
    assert "plugin-theme-nord" in tree and "plugin-theme-paper" in tree
    lens = installed()["lens"]
    assert lens["js"] and not lens["builtin"] and not lens["active"]

    # A new on-disk manifest must appear on refresh, even if it is broken.
    broken = layout.parent / "plugins/broken/plugin.toml"
    broken.parent.mkdir()
    broken.write_text('kind = "unknown"\n')
    assert "plugin-broken" not in tree
    click(window, "plugin-refresh")
    tree = wait_for(window, lambda e: "plugin-toggle-broken" in e and not e["plugin-refresh"]["inert"],
                    "refreshing newly installed plugins")
    assert tree["plugin-toggle-broken"]["inert"]
    error = installed()["broken"]["error"]
    assert error and any(el.get("text") == error and "/plugin-broken/" in el["path"]
                         for el in window.inspect()["tree"]["elements"])

    click(window, "plugin-filter")
    window.x("type", "--delay", "28", "lens")
    wait_for(window, lambda e: toggle in e and "plugin-broken" not in e and "plugin-theme-nord" not in e,
             "filtering installed plugins")
    click(window, toggle)
    wait_for(window, lambda e: "plugin-trust" in e, "JavaScript trust prompt")
    assert not installed()["lens"]["active"]
    click(window, "plugin-cancel")
    wait_for(window, lambda e: "plugin-trust" not in e, "cancelling activation")
    assert not installed()["lens"]["active"]
    click(window, toggle)
    wait_for(window, lambda e: "plugin-allow" in e, "a fresh JavaScript trust prompt")
    click(window, "plugin-allow")
    eventually(lambda: installed()["lens"]["active"], "persisting trusted plugin activation")
    wait_for(window, lambda e: e[toggle]["label"].startswith("Disable") and "plugin-trust" not in e,
             "showing the enabled classic plugin")
    wait_for(window, lambda e: "plugin-migration-lens" in e, "classic plugin migration advice")
    hints = [e.get("text") for e in window.inspect()["tree"]["elements"]
             if "/plugin-migration-lens/" in e["path"]]
    assert ".command" in hints and ".pane" in hints
    # Another client disables the plugin. No manual refresh on the Rune side.
    call(ws, "plugins.set", id="lens", active=False)
    wait_for(window, lambda e: e[toggle]["label"].startswith("Enable") and
             "plugin-migration-lens" not in e, "plugins.changed event")
    click(window, "plugin-clear")
    tree = wait_for(window, lambda e: "plugin-broken" in e and "plugin-theme-nord" in e,
                    "clearing the plugin filter")
    broken.unlink()
    click(window, "plugin-refresh")
    wait_for(window, lambda e: "plugin-broken" not in e and not e["plugin-refresh"]["inert"],
             "removing a stale plugin entry")
    background = tree["saturn"]["fill"]
    click(window, "plugin-theme-nord")
    eventually(lambda: call(ws, "plugins.get")["theme"] == "nord", "persisting Nord")
    themed = wait_for(window, lambda e: not e["theme-default"]["inert"] and e["saturn"]["fill"] != background,
                      "applying the theme to the native window")["saturn"]["fill"]
    call(ws, "app.set", patch={"appearance": "light"})
    wait_for(window, lambda e: e["saturn"]["fill"] != themed, "applying the light palette")
    call(ws, "app.set", patch={"appearance": "dark"})
    wait_for(window, lambda e: e["saturn"]["fill"] == themed, "restoring the dark palette")
    click(window, "theme-default")
    eventually(lambda: call(ws, "plugins.get")["theme"] is None, "clearing the theme")
    tree = wait_for(window, lambda e: not e["plugin-theme-nord"]["inert"] and e["saturn"]["fill"] == background,
                    "restoring layout colors")
    # A missing theme must still offer a working way back to Saturn colors.
    theme = layout.parent / "plugins/custom"
    theme.mkdir()
    (theme / "plugin.toml").write_text('kind = "theme"\nname = "Custom"\n')
    (theme / "style.css").write_text(":root { --content: #131521; --text: #eeeeee; }")
    assert "themePreviews" not in call(ws, "plugins.get")
    picker = call(ws, "plugins.get", themePreviews=True)
    assert picker["themePreviews"] == {"custom": (theme / "style.css").read_text()}
    assert not picker["code"] and picker["theme"] is None
    click(window, "plugin-refresh")
    wait_for(window, lambda e: "plugin-theme-custom" in e and e["saturn"]["fill"] == background,
             "installed theme available before activation")
    call(ws, "plugins.set", id="custom", active=True)
    wait_for(window, lambda e: "plugin-theme-custom" in e and e["saturn"]["fill"] != background,
             "a custom theme received through plugins.changed")
    (theme / "plugin.toml").unlink()
    click(window, "plugin-refresh")
    wait_for(window, lambda e: "plugin-theme-custom" not in e and not e["theme-default"]["inert"],
             "the selected theme was removed")
    click(window, "theme-default")
    eventually(lambda: call(ws, "plugins.get")["theme"] is None, "clearing a missing theme")

    # A script added after inspection must not bypass the consent step.
    try:
        call(ws, "plugins.set", id="lens", active=True, kind="plugin", allowJs=False)
    except RuntimeError as err:
        assert "Plugin changed" in str(err)
    else:
        raise AssertionError("Enabled JS without consent")
    assert not installed()["lens"]["active"]
    print("Verified plugin discovery, refresh, filtering, consent, external updates and native themes.")
    exercise_layout_preview(window, layout, tree["rail-slot"]["rect"])


def exercise_layout_preview(window, layout, rail):
    original = layout.read_bytes()
    for entry, via_keyboard in [("plugin-layout", False), ("rail-settings", True)]:
        click(window, entry)
        wait_for(window, lambda e: "settings-source" in e and "script-dirty" not in e,
                 "the saved layout in the editor")
        click(window, "script-right")
        click(window, "script-preview")
        wait_for(window, lambda e: "script-restore" in e and "terminal-grid" in e and
                 near(e["rail-slot"]["rect"][:3], (window.width - 340, 0, 340)), "a right-side preview")
        assert layout.read_bytes() == original
        if via_keyboard:
            click(window, "terminal-grid")
            window.key("ctrl+shift+r")
        else:
            click(window, "script-restore")
        wait_for(window, lambda e: "script-preview-bar" not in e and "terminal-grid" in e and
                 "editor-code" in e and near(e["rail-slot"]["rect"], rail), "restoring the layout file")
        assert layout.read_bytes() == original
    print("Verified Restore file and Ctrl+Shift+R over a live terminal without saving the preview.")


def run(home, binary, daemon):
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n[rune]\nenabled=true\n")
    lens = config / "plugins/lens"
    lens.mkdir(parents=True)
    (lens / "plugin.toml").write_text('name = "Code Lens"\nversion = "1.1.0"\n')
    (lens / "main.js").write_text(
        'export default function activate(saturn) { saturn.command({id:"lens"}); '
        'saturn.pane({}); throw Error("this is not native code"); }\n'
    )
    init = config / "init.rn"
    command = """pub fn setup() {
        saturn::command("user.check", "Check my session", check);
    }
    pub fn check(ctx) { saturn::message("First revision") }
    """
    replace(init, command)
    layout = config / "ui.rn"
    ui = (ROOT / "ui.rn").read_text()
    replace(layout, ui.replace('    ui::row([', '''    ui::bind("ctrl+shift+j", "user.check");
    ui::row([''', 1))
    repo = home / "demo"
    repo.mkdir()
    note = repo / "note.txt"
    note.write_text("before\n")
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            assert call(ws, "hello")["rune"] == 1
            project = call(ws, "projects.add", paths=[str(repo)], name="Rune test")
            shell = call(ws, "sessions.create", projectId=project["id"], kind="shell", title="Local test")
            key = "home-thread-" + shell["id"]
            args = ["--live", "--ui", layout, "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(binary, home, args, 1680, 980, env) as window:
                wait_for(window, lambda e: key in e, "session from saturnd")
                click(window, key)
                wait_for(window, lambda e: "terminal-grid" in e, "attached PTY")
                click(window, "terminal-grid")
                window.x("type", "--delay", "48", "printf rune > proof")
                window.key("Return")
                eventually(lambda: (repo / "proof").is_file(), "PTY keyboard input")
                assert (repo / "proof").read_text() == "rune"
                print("Verified native terminal input against an isolated saturnd.")
                wait_for(window, lambda e: "editor-file-note.txt" in e, "directory listing")
                click(window, "editor-file-note.txt")
                wait_for(window, lambda e: "editor-code" in e, "opening a real file")
                window.key("i")
                window.x("type", "--delay", "38", "edited ")
                original = layout.read_text()
                replace(layout, (ROOT / "examples/right.rn").read_text())
                wait_for(window, lambda e: e["rail-slot"]["rect"][0] > 1200
                         and "terminal-grid" in e and "editor-code" in e, "reparenting a dirty buffer")
                assert note.read_text() == "before\n"
                window.x("type", "--delay", "38", "again ")
                window.key("Escape", "ctrl+s")
                eventually(lambda: note.read_text() == "edited again before\n", "saving across a layout change")
                click(window, "terminal-grid")
                window.x("type", "--delay", "38", "printf reloaded")
                replace(layout, original)
                wait_for(window, lambda e: e["rail-slot"]["rect"][0] < 1 and "terminal-grid" in e,
                         "layout reload with a partial terminal command")
                window.x("type", "--delay", "38", " > proof")
                window.key("Return")
                eventually(lambda: (repo / "proof").read_text() == "reloaded", "terminal focus after reload")
                window.key("ctrl+shift+p")
                wait_for(window, lambda e: "palette-search" in e, "palette over a terminal")
                window.key("Escape")
                click(window, "editor-code")
                print("Verified unsaved text, file saves and focus across layout changes.")
                for message in ["First revision", "Second revision"]:
                    if message.startswith("Second"):
                        replace(init, command.replace("First revision", message))
                        eventually(lambda: call(ws, "rune.status")["revision"] >= 2, "Rune reload")
                        window.wait(0.4)
                    window.key("ctrl+shift+j")
                    wait_for(window, lambda e: message in e.get("notice", {}).get("label", ""),
                             "a revision-pinned Rune command")
                    click(window, "notice")
                print("Verified an init.rn change without restarting either process.")
                click(window, "rail-settings")
                click(window, "settings-thread")
                click(window, "settings-chat_width-wide")
                eventually(lambda: call(ws, "app.get").get("chat_width") == "wide",
                           "saving shared preferences")
                exercise_plugins(window, ws, layout)
                click(window, "rail-settings")
                click(window, "settings-plugins")
                click(window, "package-tab-desktop")
                click(window, "extension-toggle-session-status")
                wait_for(window, lambda e: "extension-bar-session-status" in e, "native status bar")
                assert not call(ws, "plugins.get")["theme"]
            # The desktop owns this choice independently of the daemon profile.
            (home / "rune.sock").unlink(missing_ok=True)
            with Window(binary, home, args, 1280, 840, env) as reopened:
                wait_for(reopened, lambda e: key in e and "extension-bar-session-status" in e,
                         "restoring the local extension profile after restart")
                click(reopened, "rail-settings")
                click(reopened, "settings-plugins")
                click(reopened, "package-tab-desktop")
                click(reopened, "extension-toggle-session-status")
                wait_for(reopened, lambda e: "extension-bar-session-status" not in e,
                         "unmounting the native plugin")
            print("Verified the desktop extension profile across native window restarts.")
            call(ws, "pty.input", id=shell["id"], data="printf alive > after_close\r")
            eventually(lambda: (repo / "after_close").is_file(), "PTY survival after window close")
            assert (repo / "after_close").read_text() == "alive"
            print("Verified the shell keeps running with the UI closed.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-native-") as root:
        run(Path(root), options.binary, options.daemon)


if __name__ == "__main__":
    main()
