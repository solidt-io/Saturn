#!/usr/bin/env python3
"""Exercise sparse upgrades, local settings, agent selection and restart in a private Rune window."""
import argparse
import os
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from plans import Controls
from workspace import ROOT, elements, wait_for


def setup(home):
    (home / "config").mkdir()
    (home / "project").mkdir()
    helpers = home / "helpers"
    helpers.mkdir()
    # Do not play sound on the host. Require an actual PCM stream and catch
    # either supported local player inside the isolated test environment.
    for name in ("paplay", "ffplay"):
        file = helpers / name
        check_stdin = 'test "$#" = 0 || exit 1\n' if name == "paplay" else ""
        file.write_text('#!/bin/sh\n' + check_stdin + 'cat > "$SATURN_HOME/test.wav"\n')
        file.chmod(0o700)
    agent = helpers / "agent"
    agent.write_text('#!/bin/sh\nprintf "%s\\n" "$*" >>"$HOME/starts"\nwhile read -r line; do :; done\n')
    agent.chmod(0o700)
    cfg = home / "config/config.toml"
    cfg.write_text(f"""
[daemon]
name = "preferences-fixture"
shell = "/bin/sh"
[agents.fixture]
run = "{agent} --model {{model}} {{prompt}}"
chat = "claude"
models = ["tiny", "wide"]
[app]
appearance = "light"
sidebar_order = "status"
initial_unknown = "preserve this"
chat_width = "future-width"
new_session = "fixed"
default_agent = "fixture"
default_model = "wide"
default_view = "terminal"
""")
    return helpers


def exercise(home, binary, daemon):
    helpers = setup(home)
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(PATH=str(helpers) + os.pathsep + os.environ["PATH"], SATURN_HOME=str(home),
                   SATURN_URL=url, SATURN_TOKEN=token)

        def window():
            root = home / "work"
            root.mkdir(exist_ok=True)
            socket = root / "rune.sock"
            socket.unlink(missing_ok=True)
            return Window(binary, root, ["--live", "--profile", "standard", "--window-id", "prefs",
                                        "--inspect-socket", socket], 1780, 1640, env)

        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", name="preferences", paths=[str(home / "project")])["id"]
            original = call(ws, "app.get")

            def prefs(**expected):
                def checked():
                    values = call(ws, "app.get")
                    assert values["initial_unknown"] == "preserve this"
                    return values if all(values.get(k) == v for k, v in expected.items()) else None
                return eventually(checked, "Settings did not persist " + str(expected))

            with window() as win:
                ui = Controls(win)
                ui.press("rail-settings")
                ui.show("settings-machine-0")
                wait_for(win, lambda e: "preferences-fixture" in e["settings-machine-0"]["label"], "machine facts")
                assert call(ws, "app.get") == original, "merely loading an old config must not rewrite it"
                ui.press("settings-appearance-system")
                prefs(appearance="system")
                ui.press("settings-appearance-dark")
                ui.press("settings-sidebar_order-project")
                values = prefs(appearance=None, sidebar_order=None)
                assert "appearance" not in values and "sidebar_order" not in values
                ui.press("settings-theme-paper")
                eventually(lambda: call(ws, "plugins.get").get("theme") == "paper", "theme picker")
                ui.press("settings-theme-default")
                eventually(lambda: not call(ws, "plugins.get").get("theme"), "default theme")
                ui.press("settings-play-sound_input")
                audio = home / "test.wav"
                eventually(lambda: audio.exists() and audio.stat().st_size == 16044, "notification sound")
                data = audio.read_bytes()
                assert data[:4] == b"RIFF" and data[8:12] == b"WAVE" and any(data[44:])
                ui.press("settings-sound_input")
                ui.press("settings-sound_done")
                prefs(sound_input=True, sound_done=True)
                ui.press("settings-sound_input")
                ui.press("settings-sound_done")
                prefs(sound_input=None, sound_done=None)
                print("PASS  old settings preserved, sparse defaults, theme selection and isolated notification audio")

                ui.press("settings-thread")
                ui.press("settings-agent_cards-hidden")
                ui.press("settings-chat_width-wide")
                ui.press("settings-confirm_archive")
                prefs(agent_cards="hidden", chat_width="wide", confirm_archive=False)
                ui.press("settings-select-default_model")
                ui.text("settings-default-search", "tiny")
                ui.press("settings-default_model-1")
                prefs(default_model="tiny")
                ui.press("settings-default_view-chat")
                prefs(default_view=None)
                ui.press("settings-default_view-terminal")
                prefs(default_view="terminal")
                ui.press("settings-phone")
                ui.show("setting-link-pair")
                ui.press("settings-close")
                ui.press("rail-compose-" + project)
                wait_for(win, lambda e: e.get("dialog-model", {}).get("text") == "tiny", "fixed model")
                ui.text("dialog-input", "use selection")
                ui.show("dialog-command-preview")
                assert not (home / "starts").exists()
                ui.press("dialog-accept")
                eventually(lambda: (home / "starts").exists(), "explicit agent start")
                session = eventually(lambda: next(iter(call(ws, "sessions.list")), None), "selected agent")
                assert session["model"] == "tiny" and session["view"] == "terminal"
                print("PASS  fixed model and view applied, session launched exactly once in the chosen project")
                ui.press("rail-settings")
                ui.press("settings-thread")
                ui.press("settings-new_session-last")
                ui.press("settings-chat_width-comfortable")
                prefs(new_session=None, chat_width=None)
                call(ws, "app.set", patch={"default_model": "wide", "default_view": "chat"})

            with window() as win:
                ui = Controls(win)
                ui.press("rail-compose-" + project)
                wait_for(win, lambda e: e.get("dialog-model", {}).get("text") == "tiny", "last model")
                ui.text("dialog-input", "still a draft")
                ui.show("dialog-command-preview")
                ui.press("dialog-cancel")
                assert len((home / "starts").read_text().splitlines()) == 1
                ui.press("rail-settings")
                ui.press("settings-thread")
                ui.press("settings-confirm_archive")
                ui.press("settings-agent_cards-shown")
                values = prefs(confirm_archive=None, agent_cards=None)
                assert values["default_model"] == "wide"
                assert not any(key in values for key in ("chat_width", "agent_cards", "confirm_archive"))
                print("PASS  named window restored the last agent across restart without a second command")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-actions-") as directory:
        exercise(Path(directory), args.binary, args.daemon)
