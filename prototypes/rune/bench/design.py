#!/usr/bin/env python3
"""A real design provider, competing editors and a full native sketch layer."""
from argparse import ArgumentParser
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from plans import Controls, setup
from workspace import OUT, ROOT, elements, wait_for


HTML = """<main><h1>Review queue</h1><p>Three changes waiting for review</p>
<button id="go">Open selected change</button></main>"""
CSS = """main { padding: 75px; background: #f8fafc; width: 1200px; height: 800px; gap: 20px; }
h1 { font-size: 46px; color: #27233d; } p { font-size: 24px; color: #525274; }
button { padding: 18px; width: 360px; background: #6951d8; color: white; font-size: 22px; }"""
LOCAL = "button { background: #6722dc; color: white; }"
REMOTE = "button { background: #313077; color: white; }"


def draw(ui):
    x, y, w, h = ui.show("design-sketch")["rect"]
    assert abs(w / h - 1.5) < .02
    ui.win.x("mousemove", round(x + w * .62), round(y + h * .38), "mousedown", "1",
             "mousemove", round(x + w * .71), round(y + h * .44), "mouseup", "1")
    ui.win.wait(.25)


def exercise(args, ws, ui, project, thread, strokes):
    win = ui.win

    def current():
        return call(ws, "design.read", projectId=project)

    def status(text):
        wait_for(win, lambda e: e.get("design-status", {}).get("label") == text, text)

    def snap(name):
        if not args.no_snapshots:
            win.snap(args.out / f"design-{name}.png")

    ui.press("tool-artifact")
    ui.show("artifact-slot")
    ui.show("design-canvas")
    ui.show("chat-slot")
    ui.press("artifact-close")
    ui.press("tool-design")
    status("Revision 1")
    ui.press("design-Purpose")
    page = ui.show("design-purpose-page")["label"]
    assert page.startswith("500 matches"), page
    assert len([k for k in elements(win) if k.startswith("design-purpose-field")]) <= 25
    ui.press("design-purposes-next")
    assert "2 /" in ui.show("design-purpose-page")["label"]
    ui.text("design-purpose-filter", "field-498")
    ui.text("design-purpose-field-498", "Check the last item")
    snap("purposes")
    ui.press("design-CSS")
    ui.text("design-css", LOCAL)
    draw(ui)
    status("Unsaved draft")
    strokes.append([[864, 480], [975, 540]])
    call(ws, "design.save", projectId=project, version=1, html=HTML.replace("Three", "Two"), strokes=strokes)
    ui.press("design-HTML")
    wait_for(win, lambda e: "Two changes" in e.get("design-html", {}).get("text", ""), "concurrent HTML")
    ui.press("design-CSS")
    assert ui.show("design-css")["text"] == LOCAL
    ui.press("design-save")
    status("Revision 3")
    merged = current()
    assert len(merged["strokes"]) == 500
    assert merged["strokes"][:499] == strokes
    assert merged["css"] == LOCAL and "Two changes" in merged["html"]
    assert merged["purposes"]["field-498"] == "Check the last item"
    print("Verified 500 purposes, filtered editing, near-limit sketches and concurrent additions.")

    local = "h1 { color: #5836ff; }"
    ui.text("design-css", local)
    call(ws, "design.save", projectId=project, version=3, css=REMOTE, html=HTML.replace("Three", "Four"))
    ui.show("design-conflict")
    assert local in ui.show("design-difference-keep-local")["label"]
    assert REMOTE in ui.show("design-difference-use-published")["label"]
    snap("conflict")
    ui.press("design-keep-local")
    status("Unsaved draft")
    assert current()["css"] == REMOTE, "resolving a difference must not publish"
    ui.press("design-save")
    status("Revision 5")
    assert current()["css"] == local and "Four changes" in current()["html"]
    print("Verified explicit conflict selection and publication against the new base.")

    proposal = call(ws, "design.propose", session=thread, version=5, html=HTML.replace("Three", "Five"))
    call(ws, "design.save", projectId=project, version=5, css=CSS)
    status("Revision 6")
    ui.press("design-proposals")
    ui.show("design-proposal")
    ui.press("design-compare")
    ui.show("design-compare-saved")
    ui.show("design-compare-candidate")
    ui.press("design-compare-target")
    ui.show("design-compare-reply")
    assert current()["version"] == 6 and not any(
        "I compared proposal" in item.get("text", "") for item in call(ws, "chat.get", id=thread)["items"]
    )
    ui.press("design-compare")
    ui.press("design-HTML")
    wait_for(win, lambda e: "Five changes" in e.get("design-html", {}).get("text", ""), "proposal preview")
    ui.press("design-accept")
    status("Unsaved draft")
    assert current()["version"] == 6 and call(ws, "design.proposals", projectId=project)[0]["id"] == proposal
    ui.press("design-save")
    status("Revision 7")
    assert not call(ws, "design.proposals", projectId=project)
    assert current()["css"] == CSS and len(current()["strokes"]) == 500
    snap("canvas")
    ui.press("design-history")
    ui.show("design-revision")
    ui.press("design-accept")
    status("Unsaved draft")
    assert current()["version"] == 7
    ui.press("design-reload")
    ui.show("design-confirm")
    ui.press("design-discard")
    status("Revision 7")
    assert "Five changes" in ui.show("design-html")["text"]
    print("Verified a rebased proposal, explicit history restore and confirmed discard.")
    ui.press("design-handoff")
    wait_for(win, lambda e: "revision 7" in e.get("chat-input", {}).get("text", ""), "handoff as draft")
    assert not any("revision 7" in i.get("text", "") for i in call(ws, "chat.get", id=thread)["items"])
    print("Verified design-to-agent handoff stays in the composer.")


def workflow(args, home):
    plain, _ = setup(home)
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_URL=url, SATURN_TOKEN=token)
        with connect(f"{url}/?token={token}", max_size=3 << 20) as ws:
            project = call(ws, "projects.add", paths=[str(plain)], name=plain.name)["id"]
            thread = call(ws, "compose.start", agent="fake", projectId=project, model="small",
                          prompt="Design review", access="auto", view="chat")["id"]
            eventually(lambda: not call(ws, "chat.get", id=thread)["busy"], "local agent")
            strokes = [[[70 + (i % 3) * 320 + x, 450 + (i // 3) % 166] for x in range(60)]
                       for i in range(498)]
            purposes = {"go": "Start a review"}
            purposes.update({f"field-{i}": f"Definition {i}" for i in range(499)})
            call(ws, "design.save", projectId=project, version=0,
                 html=HTML, css=CSS, strokes=strokes, purposes=purposes)
            flags = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
            with Window(args.binary, home, flags, 1760, 1152, env) as win:
                try:
                    exercise(args, ws, Controls(win), project, thread, strokes)
                except Exception:
                    if not args.no_snapshots:
                        win.snap(args.out / "design-failed.png")
                    tree = elements(win)
                    print("Controls", [k for k in tree if k.startswith(("design-", "tool-"))][:55])
                    print("Text", [e.get("text", "")[:120] for e in win.inspect()["tree"]["elements"]
                                   if e.get("text")][:55])
                    raise


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_true")
    args = parser.parse_args()
    if not args.no_snapshots:
        args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-design-") as directory:
        workflow(args, Path(directory))


if __name__ == "__main__":
    main()
