#!/usr/bin/env python3
"""Exercise the Rune desktop, a private daemon and standalone Spaces.

Both member keys, the X session, Markdown files and all stored data are
temporary. No account, external service or local user profile is used.
"""
import argparse
import contextlib
import json
import re
import selectors
import shutil
import subprocess
import tempfile
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from daemon import call, eventually, local_daemon
from native import Window
from websockets.sync.client import connect
from workspace import OUT, ROOT, elements, wait_for


@contextlib.contextmanager
def standalone(binary, directory):
    command = [binary.resolve(strict=True), "--data", directory]

    def cli(*args):
        return subprocess.check_output([*command, *args], text=True, timeout=5).strip()

    cli("init", "Orbit")
    alice = cli("invite", "Alice")
    bob = cli("invite", "Bob")
    server = subprocess.Popen([*command, "serve", "127.0.0.1:0"], stderr=subprocess.PIPE)
    try:
        # The API-only build emits one informational line before the URL.
        with selectors.DefaultSelector() as poll:
            poll.register(server.stderr, selectors.EVENT_READ)
            data = b""
            while not (match := re.search(rb"http://127\.0\.0\.1:\d+\n", data)):
                if not poll.select(timeout=10) or not (chunk := server.stderr.read1(8192)):
                    raise RuntimeError("Standalone Spaces did not become ready")
                data += chunk
        yield match[0].decode().strip(), alice, bob, cli
    finally:
        server.terminate()
        server.wait(timeout=5)


def team_request(origin, key, path, status=200, **payload):
    request = Request(origin + path, json.dumps(payload).encode(),
                      {"Content-Type": "application/json", "Authorization": "Bearer " + key})
    try:
        with urlopen(request, timeout=4) as response:
            assert response.status == status
            return json.load(response)
    except HTTPError as error:
        assert error.code == status, (path, error.code, status)


def change(ws, package, operation):
    preview = call(ws, "packages.preview", id=package, op=operation)
    return call(ws, "packages.apply", id=package, op=operation, approval=preview["approval"])


def denied(ws, method, **params):
    try:
        call(ws, method, **params)
    except RuntimeError as error:
        return str(error)
    raise AssertionError(f"Unexpected access to {method}")


def controls(win):
    def shown(key):
        return eventually(lambda: next((e for e in win.inspect()["tree"]["elements"]
                                       if e.get("key") == key and not e.get("inert")), None), key)

    def press(key):
        item = shown(key)
        x, y, w, h = item["rect"]
        assert 0 < x + w / 2 < win.width and 0 < y + h / 2 < win.height, (key, item["rect"])
        win.click(x + w / 2, y + h / 2)

    def put(key, value):
        press(key)
        win.key("ctrl+a")
        win.x("type", "--delay", "9", "--", value)
        win.wait(0.12)

    return shown, press, put


def exercise(win, ws, home, session, project, task, origin, alice, bob, output, member):
    shown, press, put = controls(win)

    def team(**params):
        return team_request(origin, bob, "/hub/docs", **params)

    def private(**request):
        return call(ws, "board.docs", project="project:" + project, request=request)

    press("home-thread-" + session)
    press("rail-settings")
    press("settings-environments")
    put("spaces-organization", "Host")
    press("spaces-host")
    put("spaces-member", "Local member")
    press("spaces-invite")
    shown("spaces-copy")
    assert call(ws, "hub.settings")["members"] == ["Local member"]
    press("spaces-done")
    press("spaces-revoke-0")
    press("spaces-cancel")
    assert call(ws, "hub.settings")["members"] == ["Local member"]
    press("spaces-revoke-0")
    press("spaces-revoke-0")
    shown("spaces-member")
    assert call(ws, "hub.settings")["members"] == []
    press("spaces-stop")
    press("spaces-stop")
    shown("spaces-address")
    assert not call(ws, "hub.settings")["enabled"]
    print("Verified local hosting, member invitation, revocation confirmation and shutdown.")
    put("spaces-address", origin)
    put("spaces-key", alice)
    press("spaces-join")
    shown("spaces-open")
    assert call(ws, "hub.settings")["joined"] == origin
    assert "workspace changed" in denied(ws, "hub.issues", action="list", expectedHub=None)
    assert "workspace changed" in denied(ws, "hub.docs", action="list", expectedHub=origin + "-old")
    press("spaces-open")
    press("shared-create")
    put("issue-title", "Ship release")
    put("issue-body", "Review the shared handbook")
    press("issue-doing")
    press("issue-owner")
    press("issue-save")
    press("shared-issue-1")
    put("issue-message", "Review this page together")
    press("issue-post")
    eventually(lambda: team_request(origin, bob, "/hub/issues", action="thread", issue=1)["comments"],
               "team comment")
    press("issue-docs")
    press("doc-new")
    put("doc-title", "Handbook")
    put("doc-body", "## Proposed release")
    win.key("ctrl+s")
    shown("doc-linked-task")
    first = team(action="read", id=1)["page"]
    assert first["title"] == "Handbook" and first["task"] == "1"
    assert first["body"] == "## Proposed release"
    assert private(action="read", id=1)["page"]["title"] == "Private"
    print("Verified native membership, shared issue, discussion and private/team separation.")

    press("doc-edit")
    put("doc-body", "## Alice draft")
    if member:
        peer_shown, peer_press, peer_put = controls(member)
        peer_put("spaces-server", origin)
        peer_put("spaces-member-key", bob)
        peer_press("spaces-connect")
        peer_press("shared-issue-1")
        assert peer_shown("issue-title")["text"] == "Ship release"
        peer_press("issue-docs")
        peer_press("doc-open-1")
        peer_press("doc-edit")
        assert peer_shown("doc-body")["text"] == first["body"]
        peer_put("doc-body", "## Bob revision")
        peer_press("doc-save")
        peer_shown("doc-linked-task")
        assert team(action="read", id=1)["history"][0]["author"] == "Bob"
    else:
        team(action="save", page=dict(first, body="## Bob revision"))
    press("doc-save")
    shown("doc-copy")
    assert shown("doc-body")["text"] == "## Alice draft"
    if output:
        win.snap(output / "spaces-conflict.png")
        if member:
            member.snap(output / "spaces-peer.png")
    press("doc-copy")
    shown("doc-open-2")
    assert team(action="read", id=2)["page"]["body"] == "## Alice draft"
    assert team(action="read", id=1)["page"]["body"] == "## Bob revision"
    press("doc-open-1")
    press("doc-history")
    press("doc-version-1")
    press("doc-restore")
    assert shown("doc-body")["text"] == first["body"]
    assert team(action="read", id=1)["page"]["version"] == 2
    press("doc-save")
    shown("doc-linked-task")
    book = team(action="read", id=1)
    assert [row["version"] for row in book["history"]] == [3, 2, 1]
    assert book["page"]["body"] == first["body"]
    press("doc-linked-task")
    assert shown("issue-title")["text"] == "Ship release"
    press("issue-close")
    if member:
        peer_press("doc-refresh")
        peer_press("doc-open-1")
        peer_press("doc-edit")
        assert peer_shown("doc-body")["text"] == first["body"]
        peer_press("shared-board")
        peer_press("shared-create")
        peer_put("issue-title", "Peer update")
        peer_press("issue-done")
        peer_press("issue-save")
        peer_shown("shared-issue-2")
        print("Verified a competing edit and restored page across two isolated Rune clients.")
    else:
        issue = team_request(origin, bob, "/hub/issues", action="list")["issues"][0]
        team_request(origin, bob, "/hub/issues", action="save",
                     issue=dict(issue, id=0, version=0, title="Peer update", stage="done"))
    shown("shared-issue-2")
    print("Verified a competing edit, copy, history, restore as draft, issue reopening and polling.")

    change(ws, "focus-board", "install")
    change(ws, "tasks", "disable")
    press("tasks-command-focus-board-board.view.focus")
    shown("tasks-extension-view")
    assert "shared-issue-2" not in elements(win)
    if output:
        win.snap(output / "spaces-team.png")
    press("shared-issue-1")
    press("issue-docs")
    press("doc-open-1")
    press("tasks-command-focus-board-document.action.next")
    press("doc-apply-proposal")
    assert "Choose an owner" in shown("doc-body")["text"]
    assert team(action="read", id=1)["page"]["version"] == 3
    press("doc-save")
    shown("doc-linked-task")
    assert "Choose an owner" in team(action="read", id=1)["page"]["body"]
    press("doc-child")
    put("doc-title", "Subpage")
    put("doc-body", "A unique phrase")
    press("doc-link-page")
    press("doc-target-1")
    press("doc-save")
    shown("doc-open-3")
    child = team(action="read", id=3)["page"]
    assert child["parent"] == 1 and "#page-1" in child["body"]
    put("doc-search", "unique phrase")
    win.key("Return")
    wait_for(win, lambda e: "doc-open-3" in e and "doc-open-1" not in e, "body search")
    press("doc-search-clear")
    press("doc-unfilter")
    press("doc-fold-1")
    assert "doc-open-3" not in elements(win)
    press("doc-fold-1")
    shown("doc-open-3")
    if output:
        win.snap(output / "spaces-docs.png")
    print("Verified a replacement planner, proposed document action, nesting, page links and body search.")

    press("shared-private")
    press("task-card-" + task)
    press("task-docs")
    press("doc-open-1")
    assert "doc-linked-task" in elements(win)
    press("doc-export")
    exported = home / "Exported.md"
    put("doc-path", str(exported))
    press("doc-transfer")
    eventually(exported.exists, "Markdown export")
    assert exported.read_text() == "Local text"
    press("doc-import")
    put("doc-path", str(exported))
    press("doc-transfer")
    assert shown("doc-title")["text"] == "Exported"
    press("doc-save")
    shown("doc-open-2")
    assert private(action="read", id=2)["page"]["body"] == "Local text"
    press("doc-linked-task")
    assert shown("task-title")["text"] == "Private ticket"
    press("task-cancel")

    change(ws, "focus-board", "disable")
    wait_for(win, lambda e: "page-tasks" not in e and "rail-link-0" not in e, "disabled planner")
    assert "No enabled provider" in denied(ws, "board.list")
    assert "No enabled provider" in denied(ws, "hub.docs", action="list")
    assert team(action="read", id=3)["page"] == child
    if member:
        peer_press("shared-issue-1")
        peer_press("issue-docs")
        peer_press("doc-open-1")
        peer_press("doc-history")
        peer_shown("doc-version-4")
        assert peer_shown("doc-version-1")
        print("Verified member history while both planner packages are disabled in Saturn.")
    change(ws, "tasks", "enable")
    press("rail-link-0")
    shown("task-card-" + task)
    assert "tasks-command-focus-board-board.view.focus" not in elements(win)
    assert private(action="read", id=1)["page"]["title"] == "Private"
    press("tasks-shared")
    press("shared-issue-1")
    press("issue-docs")
    press("doc-open-1")
    press("doc-linked-task")
    assert shown("issue-title")["text"] == "Ship release"
    assert len(team(action="read", id=1)["history"]) == 4
    print("Verified Markdown transfer, private links, opt-out and restoration with the original records.")


def run(home, args):
    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    shutil.copytree(ROOT.parents[1] / "examples/rune/extensions/focus-board",
                    config / "extensions/focus-board")
    repo = home / "checkout"
    repo.mkdir()
    with standalone(args.spaces, home / "org") as (origin, alice, bob, cli), local_daemon(args.daemon, home) as url:
        team_request(origin, bob, "/hub/docs", 422, action="list", project="private")
        team_request(origin, bob, "/rpc", 404, method="sessions.list")
        token = (home / "state/token").read_text().strip()
        env = {"SATURN_URL": url, "SATURN_TOKEN": token}
        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Saturn")["id"]
            sid = call(ws, "sessions.create", projectId=project, kind="shell", title="Workspace")["id"]
            task = call(ws, "board.create", project=project, title="Private ticket")["ref"]
            page = {"id": 0, "version": 0, "title": "Private", "body": "Local text", "parent": None, "task": task}
            call(ws, "board.docs", project="project:" + project, request={"action": "save", "page": page})
            flags = ["--live", "--inspect-socket", home / "rune.sock"]
            with contextlib.ExitStack() as stack:
                win = stack.enter_context(Window(args.binary, home, flags, 1696, 1120, env))
                member = None
                if args.member:
                    peer = home / "member"
                    peer.mkdir(mode=0o700)
                    inspect = ["--inspect-socket", peer / "rune.sock"]
                    member = stack.enter_context(Window(args.member, peer, inspect, 1360, 900))
                try:
                    exercise(win, ws, home, sid, project, task, origin, alice, bob, args.out, member)
                except Exception:
                    if args.out:
                        win.snap(args.out / "spaces-error.png")
                        if member:
                            member.snap(args.out / "spaces-peer-error.png")
                    print("Workspace controls", [k for k in elements(win) if k.startswith(
                        ("doc-", "task-", "tasks-", "issue-", "spaces-", "shared-"))][-80:])
                    raise
            cli("revoke", "Bob")
            team_request(origin, bob, "/hub/docs", 401, action="list")
            assert call(ws, "hub.docs", action="read", id=1)["page"]["title"] == "Handbook"
            print("Verified revoked access and the standalone server’s permission boundary.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--spaces", type=Path, default=ROOT.parents[1] / "target/debug/saturn-spaces")
    parser.add_argument("--member", type=Path, help="run the second member in the standalone Rune desktop")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_const", const=None, dest="out")
    with tempfile.TemporaryDirectory(prefix="saturn-spaces-window-") as root:
        run(Path(root), parser.parse_args())


if __name__ == "__main__":
    main()
