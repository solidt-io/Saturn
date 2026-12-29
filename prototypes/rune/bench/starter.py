#!/usr/bin/env python3
"""Create, inspect and edit Rune packages in a native desktop and a private daemon."""
import argparse
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, OUT, click, wait_for, elements, replace


def exercise(home, binary, daemon, out):
    out.mkdir(parents=True, exist_ok=True)
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    repo = home / "demo"
    repo.mkdir()
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Saturn")
            sid = call(ws, "sessions.create", projectId=project["id"], kind="shell", title="Rune author")["id"]
            args = ["--live", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(binary, home, args, 1496, 1050, env) as win:
                def shown(key):
                    return wait_for(win, lambda e: key in e and not e[key].get("inert"), key)

                def press(key):
                    for _ in range(6):
                        tree = shown(key)
                        x, y, w, h = tree[key]["rect"]
                        y += h / 2
                        if 64 < y < win.height - 30 or x < 475:
                            click(win, key)
                            return
                        direction = "4" if y < 64 else "5"
                        win.x("mousemove", 1314, 750, "click", "--repeat",
                              max(2, round(abs(y - win.height * .5) / 58)), direction)
                        win.wait(.35)
                    raise AssertionError(f"Unable to reveal {key}")

                def write(key, text):
                    press(key)
                    win.key("ctrl+a")
                    win.x("type", "--delay", "19", text)
                    win.wait(.2)

                def start(kind, name):
                    press("local-new")
                    press("starter-" + kind)
                    write("starter-id", name)
                    win.snap(out / "starter.png")
                    press("starter-create")
                    shown("local-code")
                    return config / "extensions" / name

                def by_label(label):
                    tree = wait_for(win, lambda e: any(v.get("label") == label and not v.get("inert")
                                    for v in e.values()), label)
                    return next(k for k, v in tree.items() if v.get("label") == label and not v.get("inert"))

                try:
                    press("home-thread-" + sid)
                    press("rail-settings")
                    press("settings-plugins")
                    press("package-tab-local")
                    panel = start("panel", "mine")
                    source = panel / "ui.rn"
                    original = source.read_text()
                    win.snap(out / "starter-code.png")
                    assert not any(e.get("label") == "mine" for e in elements(win).values())
                    write("local-code", "draft")
                    press("local-edit-back")
                    assert shown("local-edit-back")["local-edit-back"]["label"] == "Discard draft"
                    assert source.read_text() == original
                    press("local-edit-back")
                    press("local-mine-info")
                    press("local-edit-mine-ui.rn")
                    write("local-code", "older")
                    replace(source, original.replace("My workspace", "Latest"))
                    win.key("ctrl+s")
                    assert "Latest" in source.read_text()
                    press("local-edit-back")
                    press("local-edit-back")
                    shown("local-mine-develop")
                    press("local-edit-mine-ui.rn")
                    press("local-code")
                    win.key("ctrl+Home")
                    win.x("type", "--delay", "29", "// new")
                    win.key("ctrl+s")
                    eventually(lambda: source.read_text().startswith("// new"), "saving the panel")
                    press("local-edit-back")
                    press("local-mine-develop")
                    press("local-confirm")
                    shown("local-mine-disable")
                    press(by_label("mine"))
                    shown("package-panel-mine")
                    replace(source, original.replace('"mine", "mine"', '"mine", "My notebook"'))
                    wait_for(win, lambda e: e.get("package-panel-mine", {}).get("label") == "My notebook",
                             "hot editing without restarting the shell")
                    win.snap(out / "starter-panel.png")
                    press("rail-settings")
                    press("settings-plugins")
                    press("package-tab-installed")
                    shown("installed-window-mine")
                    press("package-tab-local")
                    provider = start("provider", "my.echo")
                    assert (provider / "provider.rn").is_file()
                    press("local-edit-back")
                    press("local-my.echo-features")
                    shown("feature-my.echo")
                    shown("feature-toggle")
                    press("settings-providers")
                    press("provider-check-my.echo")
                    shown("provider-report-my.echo")
                    assert not next(p for p in call(ws, "packages.list")["packages"] if p["id"] == "my.echo")["installed"]
                    press("settings-plugins")
                    press("package-tab-desktop")
                    for kind, suffix in (("theme", "style.css"), ("js", "main.js")):
                        name = "my-" + kind
                        write("classic-id", name)
                        press("classic-create-" + kind)
                        eventually(lambda: (config / "plugins" / name / suffix).is_file(), "new " + kind)
                        press("plugin-clear")
                    press("classic-reload")
                    press("classic-cancel")
                    press("classic-reload")
                    press("classic-confirm")
                    press("package-tab-installed")
                    shown("installed-classic-my-theme")
                    shown("installed-classic-my-js")
                    assert "installed-daemon-my.echo" not in elements(win)
                    assert any(s["id"] == sid and s["status"] != "exited" for s in call(ws, "sessions.list"))
                    print("Verified local starters, unsaved edits, concurrent write protection, hot editing, "
                          "offline provider checks and classic compatibility.")
                except Exception:
                    win.snap(out / "starter-error.png")
                    print("Visible controls", list(elements(win))[-60:])
                    raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-starter-window-") as root:
        exercise(Path(root), options.binary, options.daemon, options.out)
