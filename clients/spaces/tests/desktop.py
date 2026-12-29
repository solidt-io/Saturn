#!/usr/bin/env python3
"""Exercise the native member app on a private X display, with a temporary
Spaces server and separate members. Does not launch Saturn or a daemon."""

import argparse
import json
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
NATIVE = ROOT / "prototypes/rune"
sys.path.insert(0, str(NATIVE / "bench"))

from daemon import eventually
from native import Window
from spaces import standalone, team_request


def exercise(win, home, origin, alice, bob, cli, out):
    def no_draft():
        # Include only paths in diagnostics, never the text or a complete tree.
        def matches(value, path="root"):
            if isinstance(value, dict):
                for key, child in value.items():
                    yield from matches(child, f"{path}.{key}")
            elif isinstance(value, list):
                for i, child in enumerate(value):
                    yield from matches(child, f"{path}[{i}]")
            elif isinstance(value, str) and "Keep this pending" in value:
                yield path

        stale = list(matches(win.inspect()))
        assert not stale, stale

    def snap(name):
        if out:
            out.mkdir(parents=True, exist_ok=True)
            win.snap(out / f"spaces-member-{name}.png")

    def elements():
        return {
            e.get("key"): e
            for e in win.inspect()["tree"]["elements"]
            if e.get("key") and not e.get("inert")
        }

    def shown(name):
        return eventually(lambda: elements().get(name), name)

    def press(name):
        x, y, w, h = shown(name)["rect"]
        assert 0 < x + w / 2 < win.width and 0 < y + h / 2 < win.height, (name, x, y, w, h)
        win.click(x + w / 2, y + h / 2)

    def put(name, value):
        press(name)
        win.key("ctrl+a")
        win.x("type", "--delay", "7", "--", value)
        win.wait(0.16)

    def member(resource, **payload):
        return team_request(origin, bob, "/hub/" + resource, **payload)

    snap("login")
    # Simulate the remaining height when a phone keyboard is visible.
    for width, height in ((360, 740), (320, 360), (win.width, win.height)):
        win.x("windowsize", win.wid, str(width), str(height))
        eventually(lambda: shown("spaces")["rect"][2:] == [width, height], "resize login")
        for field in ("spaces-server", "spaces-member-key", "spaces-connect"):
            x, y, w, h = shown(field)["rect"]
            assert 0 <= x < x + w <= width and 0 <= y < y + h <= height, (field, width, height)
    put("spaces-server", origin + "/rpc")
    put("spaces-member-key", alice)
    press("spaces-connect")
    assert "HTTPS origin" in str(win.inspect())
    assert alice not in str(win.inspect())
    put("spaces-server", origin)
    press("spaces-connect")
    shown("shared-create")
    assert "shared-private" not in elements() and "issue-prepare" not in elements()
    win.key("c")
    put("issue-title", "Publish docs")
    put("issue-labels", "docs,version1")
    press("issue-owner")
    press("issue-priority")
    press("issue-save")
    shown("shared-issue-1")
    issue = member("issues", action="list")["issues"][0]
    assert issue["assignee"] == "Alice" and issue["priority"] == "urgent"
    win.key("g", "g")
    assert shown("shared-issue-1")["focused"]
    win.key("slash")
    assert shown("shared-search")["focused"]
    win.x("type", "--delay", "18", "publish")
    win.key("Return")
    assert shown("shared-issue-1")["focused"]
    win.key("Return")
    shown("issue-title")
    press("issue-child")
    put("issue-title", "Proofread")
    press("issue-ready")
    press("issue-save")
    press("shared-clear")
    shown("shared-issue-2")
    win.key("shift+g")
    assert shown("shared-issue-2")["focused"]
    win.key("h")
    assert shown("shared-issue-1")["focused"]
    win.key("l")
    assert shown("shared-issue-2")["focused"]
    child = next(i for i in member("issues", action="list")["issues"] if i["id"] == 2)
    assert child["parent"] == 1 and child["stage"] == "ready"
    press("shared-label")
    assert "shared-issue-2" not in elements()
    assert shown("shared-progress-1")["text"] == "0/1 sub-issues done"
    press("shared-clear")
    press("shared-person")
    assert "shared-issue-1" not in elements()
    shown("shared-issue-2")
    press("shared-clear")
    press("shared-layout")
    shown("shared-list")
    put("shared-search", "Nothing found here")
    assert shown("shared-empty")["text"] == "No matching issues"
    press("shared-clear")
    member("issues", action="save", issue=dict(child, stage="done"))
    press("shared-refresh")
    eventually(
        lambda: shown("shared-progress-1")["text"] == "1/1 sub-issues done", "child progress"
    )
    press("spaces-theme")
    snap("board")
    press("shared-issue-1")
    put("issue-message", "Waiting for review")
    member("issues", action="comment", issue=1, body="Reply from Bob")
    press("issue-discussion")
    eventually(lambda: "Reply from Bob" in str(win.inspect()), "comment refresh")
    assert shown("issue-message")["text"] == "Waiting for review"
    press("issue-message")
    win.key("ctrl+End")
    win.key("Return")
    win.x("type", "--delay", "7", "--", "Follow up")
    win.key("ctrl+Return")

    def comments():
        return [row["body"] for row in member("issues", action="thread", issue=1)["comments"]]

    eventually(
        lambda: comments() == ["Reply from Bob", "Waiting for review\nFollow up"],
        "multi-line comment",
    )
    print(
        "PASS  isolated login, issue and subissue, assignee, priority, filters, list and discussion"
    )

    press("issue-docs")
    press("doc-new")
    put("doc-title", "Handbook")
    put("doc-body", "First revision")
    win.key("ctrl+a")
    win.key("ctrl+b")
    assert shown("doc-body")["text"] == "**First revision**"
    win.key("ctrl+s")
    shown("doc-linked-task")
    first = member("docs", action="read", id=1)["page"]
    assert first["task"] == "1"
    press("doc-edit")
    put("doc-body", "Local draft")
    member("docs", action="save", page=dict(first, body="Bob revision"))
    press("doc-save")
    shown("doc-copy")
    assert shown("doc-body")["text"] == "Local draft"
    snap("conflict")
    press("doc-copy")
    shown("doc-open-2")
    assert member("docs", action="read", id=2)["page"]["body"] == "Local draft"
    press("doc-open-1")
    press("doc-history")
    press("doc-version-1")
    press("doc-restore")
    press("doc-save")
    shown("doc-linked-task")
    book = member("docs", action="read", id=1)
    assert [r["version"] for r in book["history"]] == [3, 2, 1]
    assert book["page"]["body"] == first["body"]
    press("doc-linked-task")
    assert shown("issue-title")["text"] == "Publish docs"
    press("issue-close")
    win.key("d")
    shown("doc-open-1")
    win.key("slash")
    assert shown("doc-search")["focused"]
    win.x("type", "--delay", "18", "Handbook")
    win.key("Return")
    eventually(lambda: shown("doc-open-1").get("focused"), "focus first document match")
    win.key("Return")
    shown("doc-edit")
    win.key("i")
    eventually(lambda: shown("doc-body").get("focused"), "edit opened document")
    win.key("F6", "t")
    shown("shared-list")
    win.key("d")
    shown("doc-open-1")
    if "doc-search-clear" in elements():
        press("doc-search-clear")
    press("doc-open-1")
    press("doc-export")
    exported = home / "Exported.md"
    put("doc-path", str(exported))
    press("doc-transfer")
    assert exported.read_text() == first["body"]
    press("doc-import")
    put("doc-path", str(exported))
    press("doc-transfer")
    assert shown("doc-title")["text"] == "Exported"
    press("doc-save")
    shown("doc-open-3")
    put("doc-search", "Local draft")
    eventually(lambda: "doc-open-1" not in elements(), "live body search")
    shown("doc-open-2")
    press("doc-search-clear")
    shown("doc-open-1")
    print(
        "PASS  linked page, formatting, competing revisions, copy, restore, Markdown transfer and search"
    )

    press("doc-edit")
    put("doc-body", "Keep this pending")
    press("spaces-signout")
    press("spaces-cancel")
    assert shown("doc-body")["text"] == "Keep this pending"
    press("spaces-signout")
    press("spaces-confirm")
    shown("spaces-connect")
    no_draft()
    settings = home / ".config/saturn-spaces/preferences.json"
    assert json.loads(settings.read_text()) == {"server": origin, "light": True, "list": True}
    assert alice not in settings.read_text()
    put("spaces-member-key", bob)
    press("spaces-connect")
    shown("shared-list")
    press("shared-docs")
    press("doc-open-3")
    no_draft()
    cli("revoke", "Bob")
    press("doc-refresh")
    eventually(lambda: "Access denied" in str(win.inspect()), "revocation")
    assert bob not in str(win.inspect())
    print("PASS  sign-out guard, membership isolation, safe preferences and key revocation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary", type=Path, default=NATIVE / "target/debug/saturn-spaces-desktop"
    )
    parser.add_argument("--spaces", type=Path, default=ROOT / "target/debug/saturn-spaces")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="spaces-desktop-") as root:
        home = Path(root)
        server = standalone(args.spaces, home / "store")
        flags = ["--inspect-socket", home / "rune.sock"]
        with server as members, Window(args.binary, home, flags, 1360, 900) as win:
            try:
                exercise(win, home, *members, args.out)
            except Exception:
                if args.out:
                    win.snap(args.out / "spaces-member-failure.png")
                raise
        for key in members[1:3]:
            assert key not in (home / "window.log").read_text(errors="replace")


if __name__ == "__main__":
    main()
