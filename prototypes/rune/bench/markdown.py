"""Real Rune UI clipboard and selection, sandboxed math, file and shell jumps.

The only fake component is a stream-json CLI which echoes a prompt. Everything
runs in a disposable HOME and an authenticated Xvfb desktop. No model account.
"""

import argparse
import os
import shlex
import subprocess
import tempfile
from pathlib import Path

from daemon import call, eventually, local_daemon
from native import Window
from plans import Controls
from websockets.sync.client import connect
from workspace import OUT, ROOT, elements, wait_for


def setup(home):
    repo = home / "workspace"
    repo.mkdir()
    (repo / "sample.txt").write_text("First line\nhello-from Saturn\nThird line\n")
    env = {"PATH": os.environ["PATH"], "HOME": str(home), "GIT_CONFIG_NOSYSTEM": "1"}
    for args in [
        ["init", "-b", "main"],
        ["add", "."],
        [
            "-c",
            "user.name=Test",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "fixture",
        ],
    ]:
        subprocess.run(["git", *args], cwd=repo, env=env, check=True, stdout=subprocess.DEVNULL)
    fake = home / "fake"
    adapter = ROOT.parents[1] / "crates/saturn-daemon/tests/native/fixture.py"
    fake.write_text(
        '#!/bin/sh\nexport CLAUDE_CONFIG_DIR="$HOME/.claude"\n'
        f'exec python3 -B {shlex.quote(str(adapter))} "$@"\n'
    )
    fake.chmod(0o700)
    (home / "config").mkdir()
    (home / "config/config.toml").write_text(f"""
[daemon]
shell = '/bin/sh'
name = 'offline fixture'
[agents.fake]
run = '{fake} --model {{model}} {{prompt}}'
chat = 'claude'
models = ['small']
[worktrees]
cleanup = false
""")
    return repo


def exercise(home, args):
    repo = setup(home)
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = {"SATURN_URL": url, "SATURN_TOKEN": token}
        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Markdown")

            def send(prompt, sid=None):
                if sid is None:
                    sid = call(
                        ws,
                        "compose.start",
                        agent="fake",
                        projectId=project["id"],
                        worktree=False,
                        model="small",
                        access="auto",
                        view="chat",
                        prompt=prompt,
                    )["id"]
                else:
                    call(ws, "chat.send", id=sid, text=prompt)

                def replied():
                    chat = call(ws, "chat.get", id=sid)
                    if (
                        not chat["busy"]
                        and chat["items"]
                        and chat["items"][-1]["kind"] == "assistant"
                    ):
                        reply = chat["items"][-1]
                        if prompt in reply["text"]:
                            return reply["id"]

                return sid, eventually(replied, "offline actor reply")

            sibling, _ = send("Sibling thread")
            code = "const kiwi = 1; console.log(kiwi);"
            diagram = "flowchart LR\n  A[Start] --> B[Finish]"
            first = (
                "Chart\n\n```mermaid\n" + diagram + "\n```\n\n"
                "| Name | Count |\n| --- | ---: |\n| Apples, red | 3 |\n\n"
                "Inline $L_1$ and **strong** with `source`.\n\n"
                "$$\n\\frac{a}{b} + \\sqrt{x}\n$$\n\n"
                "```javascript src/app.js\n" + code + "\n```"
            )
            sid, mid = send(first)
            flags = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
            with Window(args.binary, home, flags, 1552, 1192, env) as win:
                ui = Controls(win)

                def shot(name):
                    if not args.no_snapshots:
                        win.snap(args.out / f"markdown-{name}.png")

                def labeled(label, prefix=""):
                    found = wait_for(
                        win,
                        lambda e: any(
                            k.startswith(prefix) and v.get("label") == label for k, v in e.items()
                        ),
                        label,
                    )
                    return next(
                        k
                        for k, v in found.items()
                        if k.startswith(prefix) and v.get("label") == label
                    )

                def visible(text):
                    return next(
                        (e for e in win.inspect()["tree"]["elements"] if e.get("text") == text),
                        None,
                    )

                def hover(key):
                    x, y, w, h = ui.show(key)["rect"]
                    win.x("mousemove", round(x + w / 2), round(y + h / 2))
                    win.wait(0.22)

                def clipboard(expected, exact=False):
                    ui.press("chat-input")
                    win.key("ctrl+a", "ctrl+v")
                    value = ui.show("chat-input").get("text", "")
                    assert value == expected if exact else expected in value, (expected, value)
                    win.key("ctrl+a", "BackSpace")

                try:
                    ui.show("rail-thread-" + sid)
                    if f"chat-message-{mid}" not in elements(win):
                        ui.press("rail-thread-" + sid)
                    ui.show(f"chat-message-{mid}")
                    ui.show(f"{mid}-diagram-0-toggle")
                    win.wait(1.0)
                    shot("rich")
                    ui.press(labeled("Source", mid))
                    assert visible(diagram)
                    ui.press(labeled("Diagram", mid))
                    ui.press(labeled("Expand", mid))
                    ui.show("markdown-expanded")
                    ui.press("markdown-diagram-in")
                    assert ui.show("markdown-diagram-reset")["label"] == "125%"
                    shot("expanded")
                    win.key("Escape")
                    assert "markdown-expanded" not in elements(win)
                    ui.press(labeled("Copy diagram source", mid))
                    clipboard(diagram, exact=True)
                    print(
                        "Verified native Mermaid drawing, source, expansion, zoom, dismissal and copy."
                    )

                    for fmt, expected in [
                        ("CSV", 'Name,Count\n"Apples, red",3'),
                        ("Markdown", "| Apples, red | 3 |"),
                        ("HTML", "<table>"),
                        ("Chat", "Apples, red"),
                        ("PNG", ""),
                    ]:
                        target = labeled("Copy table", mid)
                        hover(target)
                        ui.press(target)
                        button = labeled(fmt, "markdown-menu-")
                        if fmt == "Markdown":
                            shot("table")
                        ui.press(button)
                        if fmt != "PNG":
                            clipboard(expected, exact=fmt == "CSV")
                        else:
                            ui.press("chat-input")
                            win.key("ctrl+v")
                            ui.show("chat-attachments")
                            ui.press("chat-remove-0")
                    print(
                        "Verified Markdown, chat, HTML, CSV and actual image clipboard round trips."
                    )

                    ui.press(labeled("Wrap", mid))
                    ui.show(labeled("Unwrap", mid))
                    ui.press(labeled("Copy code", mid))
                    clipboard(code, exact=True)
                    assert visible("src/app.js")
                    print("Verified highlighted code controls and lossless plain-text copy.")

                    def count(value):
                        wait_for(
                            win, lambda e: e.get("chat-find-count", {}).get("text") == value, value
                        )

                    def start(query):
                        ui.press("chat-input")
                        win.key("ctrl+f")
                        ui.text("chat-find", query)

                    def assistant(body):
                        chat = call(ws, "chat.get", id=sid)
                        return (
                            not chat["busy"]
                            and chat["items"][-1]["kind"] == "assistant"
                            and body in chat["items"][-1]["text"]
                            and chat["items"]
                        )

                    def point(element, clicks=1, dx=9, button=1):
                        x, y, w, h = element["rect"]
                        pos = round(x + min(w / 2, dx)), round(y + h / 2)
                        assert 0 < pos[0] < win.width and 0 < pos[1] < win.height, element
                        win.x(
                            "mousemove", *pos, "click", "--repeat", clicks, "--delay", "74", button
                        )
                        win.wait(0.25)

                    def cell(text):
                        return next(
                            e
                            for e in win.inspect()["tree"]["elements"]
                            if f"chat-message-{mid}/" in e["path"] and text in e.get("text", "")
                        )

                    x, y, _, h = cell(code)["rect"]
                    cw = cell(code)["textSize"][0] / len(code)
                    win.x(
                        "mousemove",
                        round(x + cw * 6),
                        round(y + h / 2),
                        "mousedown",
                        1,
                        "sleep",
                        0.15,
                        "mousemove",
                        round(x + cw * 10),
                        round(y + h / 2),
                        "sleep",
                        0.2,
                        "mouseup",
                        1,
                    )
                    ui.show("chat-selection")
                    win.key("ctrl+c")
                    clipboard("kiwi", exact=True)
                    point(cell("strong"), clicks=2, dx=103)
                    ui.show("chat-selection")
                    win.key("ctrl+c")
                    clipboard("strong", exact=True)
                    point(cell("strong"), clicks=3, dx=109)
                    ui.show("chat-selection")
                    win.key("ctrl+c")
                    clipboard("Inline $L_1$ and **strong** with `source`.", exact=True)
                    print(
                        "Verified exact partial code, word and formatted paragraph selection through Ctrl+C."
                    )
                    start("kiwi")
                    count("1/4")
                    win.key("shift+Return")
                    count("4/4")
                    shot("search")
                    win.key("Escape")
                    assert "chat-find" not in elements(win)
                    print("Verified exact match count, reverse wrap and Escape in rendered code.")

                    point(visible("Apples, red"), clicks=3)
                    ui.show("chat-selection")
                    shot("selection")
                    ui.press("chat-selection-cite")
                    ui.text("chat-citation-comment-0", "Explain this row")
                    ui.press("chat-citation-locate-0")
                    shot("citation")
                    win.key("ctrl+Return")
                    replies = eventually(lambda: assistant("Explain this row"), "submitted quote")
                    assert (
                        replies[-2]["text"]
                        == "Earlier assistant response:\n> Apples, red\n\nExplain this row"
                    ), replies[-2]
                    assert "chat-citations" not in elements(win)
                    print(
                        "Verified nested selection, citation, reveal and exact prompt via a real agent turn."
                    )

                    _, detail = send(
                        "Summary\n<details><summary>Test output</summary>\n"
                        "Folded phrase\n\n~~~js\nskipThisCode()\n~~~\n</details>",
                        sid,
                    )
                    ui.show("chat-message-" + detail)
                    assert not visible("Folded phrase")
                    start("Folded phrase")
                    count("1/2")
                    win.key("Return")
                    count("2/2")
                    assert visible("Folded phrase")
                    shot("unfolded")
                    win.key("Escape")
                    assert not visible("Folded phrase")
                    print("Verified automatic reveal and restoration of a closed details block.")
                    nested_source = (
                        "Nested items\n\n- Parent\n  - [x] Release **candidate**\n"
                        "  - [ ] Other task\n\n> | Feature | State |\n> | --- | --- |\n> | Review | Ready |"
                    )
                    _, nested = send(nested_source, sid)
                    ui.show("chat-message-" + nested)
                    win.wait(0.35)
                    point(visible("Release candidate"), clicks=3)
                    ui.show("chat-selection")
                    win.key("ctrl+c")
                    clipboard("  - [x] Release **candidate**", exact=True)
                    target = labeled("Copy table", nested)
                    hover(target)
                    ui.press(target)
                    ui.press(labeled("CSV", "markdown-menu-"))
                    clipboard("Feature,State\nReview,Ready", exact=True)
                    print(
                        "Verified exact task copy and nested table export without surrounding text."
                    )
                    command = "printf ok > confirmed-run"
                    uri = "saturn://thread/" + sibling
                    _, block = send(
                        "Details\n\n[project](sample.txt:2:3)\n\n[Other conversation]("
                        + uri
                        + ")\n\n"
                        '```sh title="Build demo"\n' + command + "\n```",
                        sid,
                    )
                    ui.show("chat-message-" + block)
                    win.wait(0.4)
                    assert visible("Build demo")
                    point(visible("project"), button=3)
                    ui.press(labeled("Copy relative path", "markdown-menu-"))
                    clipboard("sample.txt", exact=True)
                    point(visible("project"))
                    wait_for(
                        win,
                        lambda e: (
                            any(n.get("text") == "sample.txt · 2:3" for n in e.values())
                            or visible("sample.txt · 2:3")
                        ),
                        "one-based line and column in active editor",
                    )
                    shot("file")
                    print(
                        "Verified context menu and editor jump to sample.txt at line 2, column 3."
                    )

                    point(visible("Other conversation"), button=3)
                    ui.press(labeled("Copy thread", "markdown-menu-"))
                    clipboard(uri, exact=True)
                    point(visible("Other conversation"))
                    wait_for(
                        win,
                        lambda e: (
                            "chat-message-" + block not in e
                            and any(
                                n.get("text") == "echo: Sibling thread"
                                for n in win.inspect()["tree"]["elements"]
                            )
                        ),
                        "conversation link",
                    )
                    ui.press("rail-thread-" + sid)
                    ui.show("chat-message-" + block)
                    print("Verified local thread URI, copy and owner-scoped navigation.")

                    def sessions():
                        return {row["id"]: row for row in call(ws, "sessions.list")}

                    before = sessions()
                    run = labeled("Run in terminal", block)
                    flag = repo / "confirmed-run"
                    assert not flag.exists()
                    ui.press(run)
                    ui.show("markdown-run-dialog")
                    assert visible(command) and visible(str(repo))
                    shot("confirm")
                    ui.press("markdown-run-cancel")
                    assert not flag.exists() and set(sessions()) == set(before)
                    ui.press(run)
                    ui.press("markdown-run-confirm")
                    eventually(
                        lambda: flag.is_file() and flag.read_text() == "ok", "confirmed command"
                    )
                    after = sessions()
                    created = set(after).difference(before)
                    assert len(created) == 1 and after[created.pop()]["cwd"] == str(repo), after
                    print(
                        "Verified cancellation with no shell and one confirmed command in one new terminal."
                    )

                    ui.press("rail-thread-" + sid)
                    ui.show("chat-message-" + block)
                    before = sessions()
                    ui.press(run)
                    ui.show("markdown-run-dialog")
                    call(ws, "chat.send", id=sid, text="keep working")
                    eventually(lambda: call(ws, "chat.get", id=sid)["busy"], "fake actor busy")
                    win.wait(0.45)
                    ui.press("markdown-run-confirm")
                    win.wait(0.35)
                    assert set(sessions()) == set(before)
                    print(
                        "Verified an obsolete command confirmation cannot dispatch after a new turn starts."
                    )
                except Exception:
                    shot("failed")
                    tree = elements(win)
                    print(
                        "Visible controls",
                        [
                            (k, v.get("label"), v["rect"])
                            for k, v in tree.items()
                            if k.startswith(
                                (
                                    "markdown",
                                    str(mid),
                                    "chat-message",
                                    "diagnostic",
                                    "chat-input",
                                    "editor-",
                                )
                            )
                        ][-35:],
                    )
                    print(
                        "Visible text",
                        [
                            n.get("text", "")[:85]
                            for n in win.inspect()["tree"]["elements"]
                            if n.get("text")
                        ][-45:],
                    )
                    print((home / "daemon.log").read_text(errors="replace")[-800:])
                    raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_true")
    options = parser.parse_args()
    options.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-markdown-") as root:
        exercise(Path(root), options)
