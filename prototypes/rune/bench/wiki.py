#!/usr/bin/env python3
"""Exercise the Rune wiki against a private saturnd, local Git and a fixture command."""
from argparse import ArgumentParser
from datetime import datetime, timedelta
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from plans import Controls, setup
from workspace import ROOT, elements, wait_for


def configure(ui, ws, home):
    win = ui.win
    wiki = home / "wiki"
    original = call(ws, "wiki.status")
    assert original["path"] is None
    ui.press("rail-settings")
    ui.press("settings-wiki")
    ui.show("wiki-folder")
    assert not wiki.exists()
    ui.text("wiki-folder", str(wiki))
    ui.text("wiki-remote", str(home / "private.git"))
    ui.text("wiki-sync-at", "24:00")
    assert "wiki-setup" not in elements(win)
    future = (datetime.now() + timedelta(minutes=10)).strftime("%H:%M")
    ui.text("wiki-sync-at", future)
    if "wiki-picker" not in elements(win):
        ui.press("wiki-enabled")
    ui.press("wiki-picker")
    ui.text("wiki-search", "codex")
    ui.press("wiki-codex-0")
    ui.text("wiki-model", "manual-model")
    ui.text("wiki-command", str(home / "maintain") + " {model} {prompt}")
    ui.text("wiki-at", future)
    ui.press("wiki-pr-auto")
    ui.press("wiki-setup")
    ui.show("wiki-review")
    assert not wiki.exists() and call(ws, "wiki.status") == original
    ui.press("wiki-back")
    ui.press("wiki-setup")
    ui.press("wiki-apply")
    ui.show("wiki-disconnect")
    status = call(ws, "wiki.status")
    assert status["path"] == str(wiki)
    assert status["remote"] == str(home / "private.git")
    assert status["exists"] and status["isGit"]
    m = status["maintainer"]
    assert m["model"] == "manual-model" and m["at"] == future and m["prAuto"]
    assert not (home / "maintained").exists()
    assert not m["lastRun"] and status["sync"]["at"] == future
    print("PASS  reviewed creation, provider search, custom model, schedule and optional PR Auto")

    ui.press("wiki-disconnect")
    ui.press("wiki-setup")
    call(ws, "wiki.setup", path=str(wiki), syncAt=None)
    ui.show("wiki-discard")
    assert "wiki-apply" not in elements(win)
    assert call(ws, "wiki.status")["remote"] == str(home / "private.git")
    ui.press("wiki-discard")
    ui.show("wiki-disconnect")
    ui.press("wiki-disconnect")
    ui.text("wiki-at", "")
    ui.press("wiki-pr-auto")
    ui.press("wiki-setup")
    ui.press("wiki-apply")
    ui.show("wiki-form")
    status = call(ws, "wiki.status")
    assert status["remote"] is None and status["sync"]["at"] is None
    assert status["maintainer"]["at"] is None and not status["maintainer"]["prAuto"]
    assert status["maintainer"]["model"] == "manual-model"
    print("PASS  stale approval rejected, only reviewed origin disconnected, manual mode restored")
    ui.press("settings-open-wiki")
    return wiki


def pages(ui, ws, home, wiki):
    win = ui.win
    ui.show("wiki-file-index.md")
    ui.press("wiki-new")
    ui.text("wiki-new-name", "notes/release")
    ui.press("wiki-create")
    ui.text("wiki-text", "Release checklist")
    ui.press("wiki-save")
    ui.show("wiki-preview-scroll")
    note = wiki / "notes/release.md"
    assert note.read_text() == "Release checklist"
    ui.press("wiki-write")
    ui.text("wiki-text", "Local draft")
    ui.press("rail-link-4")
    ui.press("wiki-file-AGENTS.md")
    ui.press("wiki-write")
    ui.text("wiki-text", "Keep notes concise")
    ui.press("wiki-save")
    eventually(lambda: (wiki / "AGENTS.md").exists(), "Agent guide was not created")
    ui.press("wiki-new")
    ui.text("wiki-new-name", "release-check")
    ui.press("wiki-create")
    ui.text("wiki-text", "Review release notes")
    ui.press("wiki-save")
    skill = wiki / "skills/release-check/SKILL.md"
    eventually(lambda: skill.exists(), "Skill was not created")
    assert skill.read_text() == "Review release notes"
    ui.press("rail-link-3")
    assert ui.show("wiki-text")["text"] == "Local draft"
    ui.press("wiki-reload")
    ui.press("wiki-cancel-confirm")
    assert ui.show("wiki-text")["text"] == "Local draft"
    ui.press("wiki-reload")
    ui.press("wiki-accept")
    ui.show("wiki-preview-scroll")
    ui.press("wiki-write")
    assert ui.show("wiki-text")["text"] == "Release checklist"
    ui.press("wiki-sync")
    result = eventually(lambda: call(ws, "wiki.status")["sync"]["lastResult"], "Expected local commit")
    assert "committed" in result
    print("PASS  wiki pages, agent instructions, skills, unsaved draft recovery and local commit")

    ui.press("wiki-maintain")
    marker = home / "maintained"
    eventually(lambda: marker.exists() and len(marker.read_text()) > 22, "Wiki command did not run")
    assert marker.read_text().startswith("manual-model\n")
    session = call(ws, "wiki.status")["maintainer"]["lastSession"]
    eventually(lambda: any(t["id"] == session and t["status"] != "running" for t in call(ws, "sessions.list")),
               "Manual run did not finish")
    ui.press("rail-link-3")
    ui.show("wiki-last-run")
    ui.press("wiki-settings")
    ui.press("wiki-enabled")
    ui.press("wiki-setup")
    ui.press("wiki-apply")
    ui.show("wiki-form")
    m = call(ws, "wiki.status")["maintainer"]
    assert not any(m[key] for key in ["run", "model", "at", "prAuto"])
    assert (home / "runs").read_text() == "x"
    print("PASS  manual CLI invoked once with its model, last run linked, disabling cleared the schedule")


def exercise(home, args):
    setup(home)
    script = home / "maintain"
    script.write_text(f'#!/bin/sh\nprintf x >>"{home}/runs"\nprintf "%s\\n" "$@" >"{home}/maintained"\n')
    script.chmod(0o700)
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_HOME=str(home), SATURN_URL=url, SATURN_TOKEN=token)
        flags = ["--live", "--profile", "standard", "--inspect-socket", home / "rune.sock"]
        with connect(f"{url}/?token={token}") as ws, Window(args.binary, home, flags, 1612, 1392, env) as win:
            ui = Controls(win)
            try:
                wiki = configure(ui, ws, home)
                pages(ui, ws, home, wiki)
            except Exception:
                print("Controls", [k for k in elements(win) if k.startswith(("wiki-", "settings-open-", "rail-link"))])
                print("Text", [e.get("text", "")[:130] for e in win.inspect()["tree"]["elements"]
                               if e.get("text")][-20:])
                print((home / "daemon.log").read_text(errors="replace")[-510:])
                raise


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    with tempfile.TemporaryDirectory(prefix="saturn-wiki-") as directory:
        exercise(Path(directory), parser.parse_args())
