#!/usr/bin/env python3
"""Exercise two temporary daemons, real Git packs and an isolated Rune window."""
import argparse
import json
import os
import subprocess
import tempfile
from pathlib import Path

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, click, wait_for, elements

AGENT = r"""#!/bin/sh
while IFS= read -r line; do
    echo "$line" >> "$HOME/agent-requests"
    case "$line" in
      *'"type":"user"'*)
        echo '{"type":"assistant","uuid":"a-1","message":{"id":"m-1","role":"assistant","content":[{"type":"text","text":"confirmed"}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"confirmed"}' ;;
    esac
done
"""


def setup(folder, machine):
    home = folder / machine
    config = home / "config"
    config.mkdir(parents=True)
    agent = home / "fake"
    agent.write_text(AGENT)
    agent.chmod(0o700)
    (config / "config.toml").write_text(
        f"[daemon]\nshell='/bin/sh'\nname='{machine}'\n"
        f"[agents.fake]\nrun='{agent} --model {{model}} {{prompt}}'\nchat='claude'\n"
        "[worktrees]\ncleanup=false\n")
    return home


def git(cwd, *args):
    return subprocess.check_output(
        ["git", "-c", "user.name=Rune", "-c", "user.email=fixture@example.invalid", *args],
        cwd=cwd, text=True, env={"PATH": os.environ["PATH"], "HOME": str(cwd), "GIT_CONFIG_NOSYSTEM": "1"}
    ).strip()


def repositories(folder, first, second):
    base = folder / "base"
    base.mkdir()
    git(base, "init", "-q", "-b", "main")
    (base / "readme").write_text("unchanged\n")
    (base / ".gitignore").write_text("ignored\n")
    git(base, "add", ".")
    git(base, "commit", "-qm", "base")
    for root in (first, second):
        git(root, "clone", "-q", f"file://localhost{base}", "demo")
    repo = first / "demo"
    (repo / "readme").write_text("edited\n")
    (repo / "added").write_text("new\n")
    (repo / "ignored").write_text("local\n")


def exercise(win, first, second, source, target, original, url, token):
    def press(key):
        wait_for(win, lambda e: key in e and not e[key].get("inert"), key)
        click(win, key)

    def shown(key):
        return wait_for(win, lambda e: key in e, key)

    def type_in(key, value):
        press(key)
        win.x("type", "--delay", "12", value)
        win.wait(0.13)

    def settings():
        press("rail-settings")
        press("settings-environments")
        press("setting-link-machines")

    def private():
        body = json.dumps(win.inspect())
        for credential in (token, (first / "state/token").read_text().strip()):
            assert credential not in body, "A daemon token leaked to accessibility or inspection text"

    sid = original["id"]
    pid = original["projectId"]
    shown("rail-thread-" + sid)
    press("rail-compose-" + pid)
    press("choose-branch")
    branches = shown("choose-branch-0")
    press(next(k for k, item in branches.items() if k.startswith("choose-branch-") and
               item.get("label") == "main"))
    assert shown("dialog-branch")["dialog-branch"].get("text") == "main"
    press("dialog-cancel")
    assert len(call(source, "sessions.list")) == 1
    print("Verified live project branch selection and cancellation.")
    settings()
    press("machines-add")
    type_in("machines-new-name", "destination")
    type_in("machines-new-url", url)
    type_in("machines-new-token", token)
    private()
    press("machine-confirm")
    shown("machine-reverse-1")
    eventually(lambda: len(call(source, "machines.list")) == 1, "machine registration")
    private()
    print("Verified secure credential entry and live connection.")
    press("machines-pair")
    press("pair-host-1")
    press("pair-show")
    shown("pair-qr")
    private()
    press("pair-show")
    assert "pair-qr" not in elements(win)
    press("environments-done")
    print("Verified explicit pairing reveal, no token text and dismissal.")
    call(source, "app.set", patch={"chat_width": "wide"})
    press("setting-link-sync")
    press("sync-to-1")
    press("sync-keys")
    press("sync-plugins")
    press("sync-save")
    assert call(target, "app.get").get("chat_width") is None
    press("sync-now")
    eventually(lambda: call(target, "app.get").get("chat_width") == "wide", "manual sync")
    press("sync-auto")
    press("sync-save")
    press("environments-done")
    call(source, "app.set", patch={"chat_width": "narrow"})
    eventually(lambda: call(target, "app.get").get("chat_width") == "narrow", "automatic sync")
    assert "sync_auto" not in call(target, "app.get")
    print("Verified explicit and automatic sync without copying local sync rules.")
    press("settings-close")
    card = shown("rail-thread-" + sid)["rail-thread-" + sid]
    x, y, w, h = card["rect"]
    win.x("mousemove", round(x + w / 2), round(y + h / 2), "click", "3")
    menu = shown("rail-menu")
    press(next(k for k, item in menu.items() if k.startswith("rail-option-") and
               item.get("label", "").startswith("Send to machine")))
    press("send-project-0")
    press("send-git")
    press("send-start")
    shown("send-discard")
    assert not call(target, "sessions.list"), "review started a chat"
    assert git(second / "demo", "status", "--porcelain") == ""
    press("send-discard")
    assert "send-discard" not in elements(win)
    press("send-start")
    shown("send-discard")
    press("send-start")
    result = eventually(lambda: call(target, "sessions.list"), "sending to the second daemon")
    assert len(result) == 1
    chat = result[0]
    assert chat["access"] == "ask" and chat["agent"] == "fake" and chat["view"] == "chat"
    worktree = Path(chat["cwd"])
    assert worktree != second / "demo"
    assert (worktree / "readme").read_text() == "edited\n"
    assert (worktree / "added").read_text() == "new\n"
    assert not (worktree / "ignored").exists()
    assert (second / "demo/readme").read_text() == "unchanged\n"
    assert git(first / "demo", "status", "--porcelain").splitlines() == ["M readme", "?? added"]
    eventually(lambda: (second / "agent-requests").exists(), "destination chat launch")
    prompt = (second / "agent-requests").read_text()
    assert "Continue this conversation" in prompt and "A project update" in prompt
    assert len(call(source, "sessions.list")) == 1
    print("Verified reviewed Git snapshot, cancellation, dirty checkout transfer and separate Ask-first chat.")
    root = second / "data/worktrees" / chat["projectId"]
    merged = root / "clean"
    git(second / "demo", "worktree", "add", "-q", "-b", "cleanup", str(merged), "main")
    press("rail-settings")
    press("settings-worktrees")
    press("worktree-host-1")
    press("worktree-days-0")
    eventually(lambda: call(target, "worktrees.list")["idleDays"] == 0, "remote preference")
    press("worktree-review")
    press("worktree-cancel")
    assert merged.exists()
    press("worktree-review")
    # A later candidate is outside the approved review.
    late = root / "later"
    git(second / "demo", "worktree", "add", "-q", "-b", "later", str(late), "main")
    press("worktree-confirm")
    eventually(lambda: not merged.exists(), "reviewed cleanup")
    assert not git(second / "demo", "branch", "--list", "cleanup")
    assert late.exists() and worktree.exists() and (worktree / "added").exists()
    print("Verified remote worktree preferences, cancel, reviewed branch removal and late candidate exclusion.")
    press("settings-close")
    settings()
    press("machine-delete-1")
    press("machine-cancel")
    assert len(call(source, "machines.list")) == 1
    press("machine-delete-1")
    press("machine-confirm")
    eventually(lambda: not call(source, "machines.list"), "removal")
    assert not call(source, "app.get").get("sync_to")
    assert not (first / "config/machines/destination.token").exists()
    assert len(call(target, "sessions.list")) == 1
    assert "machine-delete-1" not in elements(win)
    print("Verified machine removal, credential cleanup and preservation of destination sessions.")
    press("environments-done")
    press("settings-close")

    def remove_project():
        card = shown("rail-project-" + pid)["rail-project-" + pid]
        x, y, w, h = card["rect"]
        win.x("mousemove", round(x + w / 2), round(y + h / 2), "click", "3")
        menu = shown("rail-menu")
        press(next(k for k, item in menu.items() if k.startswith("rail-option-") and
                   item.get("label", "").startswith("Remove project from")))

    remove_project()
    press("remove-cancel")
    assert len(call(source, "sessions.list")) == 1
    remove_project()
    press("remove-confirm")
    eventually(lambda: not any(p["id"] == pid for p in call(source, "projects.list")), "project removal")
    assert not call(source, "sessions.list")
    assert any(s["id"] == sid for s in call(source, "sessions.list", archived=True))
    assert (first / "demo/readme").read_text() == "edited\n"
    assert len(call(target, "sessions.list")) == 1
    print("Verified project removal archives sessions, leaves source files and preserves the other machine.")


def run(binary, daemon):
    with tempfile.TemporaryDirectory(prefix="saturn-machines-") as directory:
        folder = Path(directory)
        first = setup(folder, "origin")
        second = setup(folder, "target")
        repositories(folder, first, second)
        with local_daemon(daemon, first) as url, local_daemon(daemon, second) as url2:
            token = (first / "state/token").read_text().strip()
            token2 = (second / "state/token").read_text().strip()
            with connect(f"{url}/?token={token}") as source, connect(f"{url2}/?token={token2}") as target:
                project = call(source, "projects.add", paths=[str(first / "demo")], name="Original")
                call(target, "projects.add", paths=[str(second / "demo")], name="Target")
                original = call(source, "compose.start", projectId=project["id"], worktree=False,
                                agent="fake", model="", prompt="A project update", access="ask", view="chat")
                eventually(lambda: len(call(source, "chat.get", id=original["id"])["items"]) >= 2,
                           "fake agent response")
                args = ["--live", "--bundled", "--inspect-socket", first / "rune.sock"]
                env = dict(SATURN_URL=url, SATURN_TOKEN=token)
                with Window(binary, first, args, 1630, 1150, env) as win:
                    try:
                        exercise(win, first, second, source, target, original, url2, token2)
                    except Exception:
                        keys = [k for k in elements(win) if k.startswith(
                            ("machine", "pair-", "sync-", "send-", "rail-option", "settings-", "setting-link-",
                             "dialog-", "choose-", "rail-project", "worktree-", "remove-"))]
                        print("Visible controls", keys)
                        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    run(args.binary, args.daemon)
