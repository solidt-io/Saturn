#!/usr/bin/env python3
"""Exercise real native Rune browser, static HTML and approved desktop handoff.

All processes, browser state, clipboard and test pages stay inside temporary
homes on an authenticated Xvfb display. Requires sandboxed Chromium, xdotool,
ImageMagick, Python websockets, and the debug desktop and daemon binaries.
"""
import argparse
import contextlib
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import tempfile
import threading
from urllib.parse import urlsplit

from websockets.sync.client import connect
from websockets.sync.server import serve

from daemon import call, eventually, local_daemon
from live import Fixture, assistant
from native import Window
from workspace import ROOT, OUT, click, wait_for, elements, replace

SITE = b'''<!doctype html>
<meta charset="utf-8"><title>Fixture</title>
<style>
*{box-sizing:border-box}
body{margin:0;color:#242342;background:#f3f5ff;font:18px system-ui}
main{width:100%;padding:24px;min-height:1800px}
button,input,a{display:block;width:100%;height:64px;margin-bottom:12px;padding:15px;
font:18px system-ui;border:0;border-radius:12px;color:#242342;background:white}
button{color:white;background:#4531c0;font-weight:600}
h1{font-size:24px}
</style>
<main>
<button id="primary" onclick="document.title='Pressed';this.textContent='Selected'">Inspect this element</button>
<input id="query" placeholder="Type a message" oninput="document.title='Input '+this.value">
<a href="/next">Another page</a>
<a href="/export" download>Save report</a>
<a href="/popup" target="_blank">Open popup</a>
<input type="file">
<h1>Local design fixture</h1>
<p>Isolated Chromium content inside a native Rune panel.</p>
</main>
<script>
document.title = window.saturnHost ? 'unsafe' : location.pathname === '/' ?
  (localStorage.visited ? 'Welcome back' : 'Ready') : location.pathname.substring(1);
localStorage.visited='yes';
console.log('Browser fixture loaded');
</script>'''


@contextlib.contextmanager
def local_site():
    visited = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            path = urlsplit(self.path).path
            visited.append(path)
            body = SITE
            self.send_response(200)
            if path == "/export":
                self.send_header("Content-Disposition", 'attachment; filename="rune-report.txt"')
                self.send_header("Content-Type", "text/plain")
                body = b"Isolated download"
            else:
                self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", visited
        finally:
            server.shutdown()
            worker.join(timeout=3)


def env(**kwargs):
    if path := os.environ.get("SATURN_BROWSER_BIN"):
        kwargs["SATURN_BROWSER_BIN"] = str(Path(path).resolve(strict=True))
    return kwargs


def condition(win, name, key, field=None, value=None):
    return wait_for(win, lambda e: key in e and (field is None or value in e[key].get(field, "")), name)


def title(win, value):
    return condition(win, f"page title {value}", "browser-screen", "label", value)


def navigate(win, url):
    win.key("ctrl+l")
    win.x("type", "--clearmodifiers", "--delay", "10", url)
    condition(win, "typed address", "browser-address", "text", url)
    win.key("Return")


def point(win, x, y):
    left, top, _, _ = elements(win)["browser-screen"]["rect"]
    win.click(left+x, top+y)


def debug(win):
    win.snap(OUT / "browser-failure.png")
    print("Browser controls", [(k, v.get("label"), v.get("text", "")[:70], list(map(int,v["rect"])))
                              for k,v in elements(win).items() if k.startswith(("browser","diagnostic","chat-input"))])
    print("Window log", (win.root / "window.log").read_text()[-1400:])


def interactive(win, url, visited):
    win.key("ctrl+shift+o")
    condition(win, "browser panel", "browser-address")
    navigate(win, url+"/?private=keep")
    page = title(win, "Ready")
    assert page["browser-slot"]["rect"][2] == 560
    win.wait(0.5)
    win.snap(OUT / "browser.png")
    point(win, 74, 49)
    title(win, "Pressed")
    point(win, 64, 124)
    win.x("type", "--delay", "35", "native")
    title(win, "Input native")
    click(win, "browser-pick")
    point(win, 68, 46)
    page = condition(win, "picked element in draft", "chat-input", "text", "button#primary")
    assert "private=keep" not in page["chat-input"]["text"]
    assert "onclick" not in page["chat-input"]["text"]
    print("Verified native browser navigation, page input and cropped draft handoff.")
    click(win,"browser-notice-close")
    click(win,"browser-annotate")
    point(win,76,45)
    point(win,64,126)
    click(win,"browser-review")
    condition(win,"local review","browser-note-1")
    click(win,"browser-note-0")
    win.x("type","--delay","16","Make this lighter")
    click(win,"browser-details")
    click(win,"browser-tool-eyeoff")
    x,y,w,h=elements(win)["browser-draw"]["rect"]
    win.x("mousemove",int(x+36),int(y+106),"mousedown","1","mousemove",int(x+264),int(y+150),"mouseup","1")
    win.wait()
    click(win,"browser-undo")
    click(win,"browser-redo")
    win.snap(OUT/"browser-review.png")
    click(win,"browser-attach")
    tree=condition(win,"annotated page in draft","chat-input","text","Make this lighter")
    assert tree["chat-input"]["text"].count("button#primary")==1
    assert "input#query" not in tree["chat-input"]["text"]
    click(win,"browser-notice-close")
    click(win,"browser-shot")
    condition(win,"screenshot review","browser-draw")
    click(win,"browser-discard")
    print("Verified multiple elements, redaction, undo, optional metadata and screenshot discard.")
    click(win,"browser-more")
    click(win,"browser-inspect")
    point(win,66,50)
    condition(win,"developer tools","browser-inspect-Console")
    click(win,"browser-inspect-Console")
    click(win,"browser-reload")
    title(win,"Welcome back")
    click(win,"browser-inspect-Requests")
    point(win,68,195)
    title(win,"next")
    win.snap(OUT/"browser-network.png")
    click(win,"browser-back")
    title(win,"Welcome back")
    click(win,"browser-forward")
    title(win,"next")
    click(win,"browser-inspect-close")
    click(win,"browser-site")
    click(win,"browser-geolocation")
    win.wait()
    win.snap(OUT/"browser-permissions.png")
    click(win,"browser-permissions-done")
    click(win,"browser-more")
    click(win,"browser-zoom-in")
    condition(win,"applied zoom","browser-zoom-reset","label","110%")
    win.key("Escape")
    click(win,"browser-zoom-reset")
    print("Verified developer tools, back/forward, scoped permissions and zoom.")
    point(win,74,275)
    condition(win,"download review","browser-download-Save")
    folder=win.root/"Downloads"
    assert not (folder/"rune-report.txt").exists()
    click(win,"browser-download-Save")
    eventually(lambda:(folder/"rune-report.txt").is_file(),"saving a download")
    assert (folder/"rune-report.txt").read_bytes()==b"Isolated download"
    click(win,"browser-notice-close")
    point(win,70,354)
    condition(win,"popup approval","browser-popup-block")
    click(win,"browser-popup-block")
    point(win,69,425)
    condition(win,"file request confirmation","browser-file-cancel")
    click(win,"browser-file-cancel")
    win.key("ctrl+shift+o")
    wait_for(win, lambda e:"browser-slot" not in e,"closing browser")
    win.key("ctrl+shift+o")
    navigate(win,url+"/")
    title(win,"Welcome back")
    click(win,"browser-more")
    click(win,"browser-settings")
    condition(win,"browser settings","browser-clear")
    click(win,"browser-clear")
    click(win,"browser-clear-confirm")
    condition(win,"cleared profile","browser-clear")
    win.key("ctrl+shift+o")
    navigate(win,url+"/")
    title(win,"Ready")
    assert (folder/"rune-report.txt").is_file()
    print("Verified downloads, popup/file consent, profile persistence and site data clearing.")
    layout=win.root/"ui.rn"
    original=layout.read_text()
    source=(ROOT.parents[1]/"examples/rune/extensions/browser-tools/ui.rn").read_text()
    providers=source.split("pub fn layout() {",1)[1].rsplit("ui::spacer()",1)[0]
    pid=win.process.pid
    before=visited.count("/")
    replace(layout,original.replace("pub fn layout() {","pub fn layout() {"+providers,1))
    tree=wait_for(win,lambda e:any(v.get("label")=="Capture" for v in e.values()),"live toolbar replacement")
    assert tree["browser-screen"]["label"]=="Ready"
    win.snap(OUT/"browser-tools.png")
    capture=next(key for key,v in tree.items() if v.get("label")=="Capture")
    click(win,capture)
    condition(win,"scripted screenshot command","browser-discard")
    click(win,"browser-discard")
    replace(layout,'pub fn layout() { ui::slot("chat") }')
    tree=wait_for(win,lambda e:"browser-screen" in e and "rail-slot" not in e and "editor-slot" not in e,"chat-only script beside browser")
    assert tree["browser-screen"]["label"]=="Ready"
    replace(layout,original)
    wait_for(win,lambda e:"browser-shot" in e and "rail-slot" in e,"restoring native toolbar")
    assert win.process.pid==pid and before==visited.count("/")
    click(win,"browser-close")
    print("Verified live Rune toolbar and status replacement without reopening the browser.")


def exercise(binary):
    with tempfile.TemporaryDirectory(prefix="saturn-browser-") as tmp, local_site() as (url,visited):
        home=Path(tmp)
        ui=home/"ui.rn"
        replace(ui,(ROOT/"ui.rn").read_text())
        args=["--sample","--ui",ui,"--inspect-socket",home/"rune.sock"]
        with Window(binary,home,args,1820,1060,env()) as win:
            try:
                interactive(win,url,visited)
            except Exception:
                debug(win)
                raise


def static_preview(binary):
    with tempfile.TemporaryDirectory(prefix="saturn-static-") as tmp, local_site() as (site, visited):
        class Transcript(Fixture):
            def reply(self,machine,method,args):
                if method=="chat.get":
                    text = f'''[Inspect local page]({site}/)

```html
<section style="background:#324acd;padding:32px;color:#ffffff">
<h1>Secure local preview</h1>
<input value="Inert">
<img src="{site}/blocked">
<script>fetch('{site}/script')</script>
<a href="{site}/link">No external access</a>
</section>
```'''
                    return dict(sessionId=args["id"],items=[assistant(text)],ready=True,busy=False,approvals=[])
                return super().reply(machine,method,args)

        fixture=Transcript()
        home=Path(tmp)
        with serve(fixture.handle,"127.0.0.1",0,process_request=fixture.handshake,close_timeout=1) as socket:
            worker=threading.Thread(target=socket.serve_forever,daemon=True)
            worker.start()
            try:
                url=f"ws://127.0.0.1:{socket.socket.getsockname()[1]}"
                flags=["--live","--bundled","--inspect-socket",home/"rune.sock"]
                with Window(binary,home,flags,1540,900,env(SATURN_URL=url,SATURN_TOKEN="fixture-only")) as win:
                    try:
                        condition(win,"fixture session","rail-thread-active")
                        click(win,"rail-thread-active")
                        tree=wait_for(win, lambda e:any(x.get("label")=="Preview HTML" for x in e.values()),"fenced HTML action")
                        action=next(key for key,x in tree.items() if x.get("label")=="Preview HTML")
                        click(win,action)
                        condition(win,"native inert HTML preview","browser-html")
                        click(win,"browser-html-in")
                        win.snap(OUT/"browser-html.png")
                        win.key("Escape")
                        wait_for(win,lambda e:"browser-html" not in e,"closing preview")
                        assert not visited and not (home/"data/browser-rune").exists()
                        assert not fixture.calls("chat.send")
                        print("Verified a static HTML fence without browser startup, network access or script execution.")
                        link=next(node for node in win.inspect()["tree"]["elements"] if node.get("text")=="Inspect local page")
                        x,y,w,h=link["rect"]
                        win.click(x+28,y+h/2)
                        title(win,"Ready")
                        click(win,"browser-annotate")
                        point(win,72,48)
                        click(win,"rail-thread-pty")
                        wait_for(win,lambda e:"browser-review" not in e,"selection cleared after a target change")
                        assert not fixture.calls("chat.send")
                        print("Verified local link routing and stale selection cancellation.")
                    except Exception:
                        debug(win)
                        raise
            finally:
                socket.shutdown()
                worker.join(timeout=3)


def handoff(binary,daemon):
    with tempfile.TemporaryDirectory(prefix="saturn-browser-agent-") as tmp,local_site() as (site,visited):
        home=Path(tmp)
        config=home/"config"
        config.mkdir()
        (config/"config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
        repo=home/"repo"
        repo.mkdir()
        with local_daemon(daemon,home) as url:
            token=(home/"state/token").read_text().strip()
            address=f"{url}/?token={token}"
            with connect(address,close_timeout=3) as ws,connect(address,close_timeout=3) as peer:
                project=call(ws,"projects.add",paths=[str(repo)],name="Browser")
                sid=call(ws,"sessions.create",projectId=project["id"],kind="shell",title="Page review")["id"]
                args=["--live","--bundled","--inspect-socket",home/"rune.sock"]
                with Window(binary,home,args,1620,1010,env(SATURN_URL=url,SATURN_TOKEN=token)) as win:
                    try:
                        condition(win,"local session","home-thread-"+sid)
                        click(win,"home-thread-"+sid)
                        condition(win,"attached shell","terminal-grid")
                        connection=call(peer,"mcp.open",sessionId=sid)["connectionId"]
                        def issue(request):
                            peer.send(json.dumps(dict(id=request,method="mcp.request",params=dict(
                                connectionId=connection,requestId=request,method="tools/call",
                                params=dict(name="browser_open",arguments=dict(url=site+"/"))))))
                            return eventually(lambda:call(ws,"mcp.inspect",sessionId=sid)["approvals"],
                                              "pending browser approval")[0]
                        def response(request):
                            while True:
                                data=json.loads(peer.recv(timeout=10))
                                if data.get("id")==request:
                                    return data["result"]
                        denied=issue(11)
                        call(ws,"mcp.decide",sessionId=sid,id=denied["id"],allow=False)
                        assert response(11)["result"]["isError"]
                        assert not visited
                        accepted=issue(12)
                        assert accepted["arguments"]=={"url":site+"/"}
                        call(ws,"mcp.decide",sessionId=sid,id=accepted["id"],allow=True)
                        reply=response(12)
                        assert "accepted" in reply["result"]["content"][0]["text"],reply
                        title(win,"Ready")
                        assert visited.count("/")==1
                        click(win,"browser-pick")
                        point(win,56,48)
                        condition(win,"terminal snapshot review","browser-attach")
                        click(win,"browser-attach")
                        wait_for(win,lambda e:"browser-review" not in e,"inserting saved path into terminal")
                        win.snap(OUT/"browser-handoff.png")
                        args=dict(id="browser",op="disable")
                        changed=call(ws,"packages.preview",**args)
                        call(ws,"packages.apply",**args,approval=changed["approval"])
                        wait_for(win,lambda e:"browser-slot" not in e,"revoked browser closed")
                        win.key("ctrl+shift+o")
                        assert "browser-slot" not in elements(win)
                        tools=call(peer,"mcp.request",connectionId=connection,requestId=13,method="tools/list",params={})
                        assert all(x["name"]!="browser_open" for x in tools["result"]["tools"])
                        print("Verified owner approval, local browser handoff, terminal path paste and package revocation.")
                    except Exception:
                        debug(win)
                        raise


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",type=Path,default=ROOT/"target/debug/saturn-rune-demo")
    parser.add_argument("--daemon",type=Path,default=ROOT.parents[1]/"target/debug/saturnd")
    parser.add_argument("--only",choices=["desktop","html","agent"])
    args=parser.parse_args()
    OUT.mkdir(parents=True,exist_ok=True)
    if args.only in (None,"desktop"):
        exercise(args.binary)
    if args.only in (None,"html"):
        static_preview(args.binary)
    if args.only in (None,"agent"):
        handoff(args.binary,args.daemon)
