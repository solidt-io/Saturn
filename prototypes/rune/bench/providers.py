"""Live Rune UI tests with two isolated loopback daemons and colliding IDs.

No external forge, Docker, credentials, agents or user configuration needed.
Run from prototypes/rune after building saturn-rune-demo.
"""
import argparse
from pathlib import Path
import tempfile
import threading
import time

from live import Fixture, assistant, session
from native import Window
from workspace import ROOT, OUT
from websockets.sync.server import serve

NOW = 1777491200000
REPO = "team/saturn"
REF = dict(forge="fixture", repo=REPO, number=30)
HEAD = "b4d3d5bd1976a4b73907cd72e12ba5ff023c2bf0"
DIFF = """diff --git a/fixture.rs b/fixture.rs
index 1a96211..c34ad50 100644
--- a/fixture.rs
+++ b/fixture.rs
@@ -1,3 +1,4 @@
 fn fixture() {
-    use_old_layout();
+    use_rune_layout();
+    preserve_draft();
 }
diff --git a/README.md b/README.md
--- a/README.md
+++ b/README.md
@@ -1 +1 @@
-Prototype
+Saturn
"""


def task(status, id="child"):
    return dict(id=id, title="Check parser edge cases", agent="codex", status=status, waitingFor=[])


def project():
    return dict(id="imported",name="tools",createdAt=NOW,repos=[dict(name="tools",path="/fixture/tools")])


class Providers(Fixture):
    def __init__(self):
        super().__init__()
        self.stopped=False
        self.targets=[]
        self.entries=[]
        self.jobs=[]
        self.history=True
        self.saved=False
        self.excluded=False
        self.reviewers=[dict(login="builder",team=True)]
        self.cloned=False

    def reply(self,machine,method,p):
        if method=="sessions.list":
            return [*super().reply(machine,method,p),dict(session("child","Check parser edge cases"),parentId="active")]
        if method=="chat.get" and p["id"]=="active":
            return dict(sessionId="active",ready=True,busy=False,approvals=[],items=[
                dict(kind="user",id="query",text="Validate the migration against our parser fixtures."),
                dict(kind="tool",id="delegate",name="saturn.delegate",summary="Parser checks",detail="",
                     status="done",output="Started task child with codex."),
                assistant("I’ll check the layout while the parser tests run.")])
        if method=="chat.get" and p["id"]=="child":
            return dict(sessionId="child",ready=True,busy=False,approvals=[],items=[assistant("Checking the empty input case.")])
        if method=="tasks.list":
            assert p["parent"]=="active"
            return [task("stopped" if self.stopped else "running")]
        if method=="tasks.stop":
            assert p=={"id":"child"}
            self.stopped=True
            return task("stopped")
        if method=="agents.list":
            return [dict(name="codex",run="none",models=["medium","large"],chat="codex"),
                    dict(name="claude",run="none",models=["fast"],chat="claude")]
        if method=="usage.get":
            return dict(machine=dict(cpu=42))
        if method=="usage.history":
            assert machine=="remote"
            return [dict(at=NOW-30000*i,cpu=(i*17)%90,memTotal=16*1024**3,memUsed=(5+i%4)*1024**3)
                    for i in reversed(range(96))]
        if method=="workers.capacity":
            assert machine=="remote"
            return dict(active=1,cpu=34.,freeMiB=8192)
        if method=="hub.environments":
            return [dict(name="Mars",online=True),dict(name="Europa",online=False)]
        if method.startswith("hub.history"):
            assert machine=="local"
            if method=="hub.historySetting":
                self.history=p.get("enabled",self.history)
                if not self.history:
                    self.saved=False
                return self.history
            if method=="hub.historySaved":
                self.saved=p.get("enabled",self.saved)
                return self.saved
            if method=="hub.history.list":
                assert p["includeExcluded"] and self.history
                if self.excluded:
                    return [dict(id="active",title="",at=0,excluded=True)]
                return [dict(id="active",title="Workspace migration",at=NOW)]
            if method=="hub.history.read":
                assert not self.excluded and p["session"]=="active"
                return dict(at=NOW,items=[
                    dict(kind="user",text="What changed in the desktop workspace?"),
                    dict(kind="assistant",text=f"Archived copy from {p['name']}. Drafts now survive a layout reload."),
                    dict(kind="tool",text="Excluded tool body")])
            if method=="hub.history.exclude":
                assert p["name"]=="Europa" and p["session"]=="active"
                self.excluded=p["excluded"]
                return True
        if method.startswith("workers."):
            assert p["parent"]=="active" and machine=="local"
            if method=="workers.list":
                return self.targets
            if method=="workers.configure":
                self.targets=p["targets"]
                return True
            if method=="workers.queue":
                return self.entries
            if method=="workers.jobs":
                return self.jobs
            if method=="workers.enqueue":
                self.entries=[dict(state="paused",prompt=p["prompt"],created=NOW,job="parser-1",
                    machine=p["machine"],base=HEAD if p["sameCommit"] else None,previous=self.targets)]
                return dict(job="parser-1")
            if method=="workers.resume":
                self.entries[0]["state"]="pending"
                return True
            if method in ("workers.cancel","workers.dismiss"):
                self.entries=[]
                return True
            if method=="workers.reconcile":
                self.entries[0].update(state="launched",session="active")
                self.jobs=[dict(job="parser-2",machine="Mars",session="active")]
                return True
            if method=="workers.result":
                return dict(machine="Mars",job=p["job"],task=dict(task("done","active"),
                    checkout=dict(commit=HEAD,dirty=False),result="The parser fixtures all passed."))
        if method=="config.repo":
            return dict(path="/fixture",hasConfig=True,setup=[],commands=[],tests=[],services=dict(ports={}),errors=[])
        if method=="tests.list":
            return []
        if method=="services.get":
            return dict(sessionId=p["sessionId"],cwd="/fixture",compose="compose.yaml",project="saturn",slot=1,env={},
                services=[dict(name="postgres",state="running",status="Healthy",image="postgres:16",
                               ports=["5432"],errors=0)])
        if method=="services.logs":
            return dict(lines=["Database system is ready to accept connections."])
        if method=="services.shell":
            assert p==dict(sessionId="active",service="postgres")
            return dict(session("shell","postgres shell",view="terminal"),kind="shell")
        if method=="board.history":
            assert p=={"ref":"local/1"}
            return [dict(at=NOW,changes=["Module · Workspace","Status · Doing"])]
        if method=="forge.get":
            base=dict(forge="fixture",url="https://example.test/team",cloneUrl="https://example.test/team.git",pushedAt=NOW,attention=0)
            return dict(accounts=[],repos=[dict(base,name=REPO,projectId="local"),dict(base,name="team/tools",projectId="imported" if self.cloned else None)],
                items=[dict(REF,kind="review",updatedAt=NOW,title="Keep editor drafts when reloading the layout",author="author",
                draft=False,fork=False,url="https://example.test/team/30",branch="rune/drafts",base="main",ci="success",
                additions=3,deletions=2,labels=[])],loading=False)
        if method=="forge.detail":
            assert p==REF
            return dict(head=HEAD,body="Preserve the editing session after a script reload.",reviewers=self.reviewers,
                comments=[dict(path="fixture.rs",line=3,author="alex",body="This should cover empty drafts too.",at="2026-04-29")])
        if method=="forge.reviewerCandidates":
            assert p==REF
            return dict(candidates=[dict(login="alex",team=False,name="Alex"),dict(login="author",team=False),
                dict(login="platform",team=True,name="Platform")],warnings=[])
        if method=="forge.setReviewers":
            assert {k:p[k] for k in REF}==REF and len(p["reviewers"])==1
            if p["requested"]:
                self.reviewers.extend(p["reviewers"])
            else:
                self.reviewers=[r for r in self.reviewers if r not in p["reviewers"]]
            return None
        if method=="forge.workspace":
            assert p==REF
            return dict(head=HEAD,diff=DIFF,dirty=False,session=dict(session(
                "checkout","Review #30",view="terminal"),kind="shell"))
        if method=="forge.patch":
            return DIFF
        if method in ("forge.clone","projects.clone"):
            assert machine=="local"
            self.cloned=True
            return project()
        if method=="editor.read":
            return dict(text="fn fixture() {\n    use_rune_layout();\n    preserve_draft();\n}\n",revision="fixture-v2")
        if method=="forge.approve":
            raise AssertionError("Review actions may not approve implicitly")
        return super().reply(machine,method,p)

def exercise(win,f,only):
    def tree():
        if f.errors:raise f.errors[0]
        return win.inspect()["tree"]["elements"]

    def wait(reason,check):
        stop=time.monotonic()+9
        while time.monotonic()<stop:
            value=check(tree())
            if value:return value
            win.wait(.08)
        raise AssertionError(f"Timed out waiting for {reason}")

    def contains(text):
        wait(text,lambda es:any(text in e.get("text","") for e in es))

    def element(key):
        return wait(key,lambda es:next((e for e in es if e.get("key")==key),None))

    def click(key):
        x,y,w,h=element(key)["rect"]
        assert w>0 and h>0,(key,x,y,w,h)
        win.x("mousemove",round(x+w/2),round(y+h/2),"click",1)
        win.wait(.25)

    def shot(name):
        win.x("mousemove",2,3)
        win.wait(.2)
        win.snap(OUT/f"provider-{name}.png")

    def workers():
        click("tool-more")
        click("menu-workers")
        element("worker-0-access")
        click("worker-0-access")
        click("worker-0-agent")
        click("worker-choice-1")
        click("worker-0-cpu")
        click("worker-choice-4")
        click("worker-0-memory")
        click("worker-choice-2")
        click("worker-0-followups")
        click("worker-0-history")
        contains("Resource history")
        shot("workers")
        click("workers-save")
        wait("worker access",lambda _:len(f.targets)==1)
        assert f.targets==[dict(machine="Mars",projectId="local",agent="claude",model="fast",
            limit=4,followups=True,maxCpu=80,minFreeMiB=2048)],f.targets
        assert f.calls("workers.capacity","remote")
        assert not f.calls("workers.capacity")
        click("workers-tab-queue")
        click("workers-brief")
        win.x("type","--delay","8","Review the parser fixtures.")
        click("workers-commit")
        click("workers-destination")
        click("workers-destination-1")
        click("workers-enqueue")
        element("worker-resume-0")
        assert f.calls("workers.enqueue")==[dict(parent="active",machine="Mars",sameCommit=True,prompt="Review the parser fixtures.")]
        shot("queue")
        click("worker-resume-0")
        click("worker-cancel-0")
        wait("empty queue",lambda _:len(f.entries)==0)
        f.entries=[dict(state="check",created=NOW,job="parser-2",machine="Mars")]
        click("workers-refresh")
        click("worker-recover-0")
        click("worker-check-0")
        contains("The parser fixtures all passed.")
        shot("result")
        click("worker-dismiss-0")
        click("workers-close")
        for op in ("configure","enqueue","resume","cancel","reconcile","result","dismiss"):
            assert len(f.calls("workers."+op))==1,op
        print("PASS  worker grants, scoped project IDs, capacity thresholds, queue and recoverable receipts")

    def hub():
        assert not f.calls("hub.history.read")
        click("rail-machines")
        click("machines-history")
        click("history-source-1")
        click("history-item-0")
        contains("Archived copy from Europa")
        assert f.calls("hub.history.read")==[dict(name="Europa",session="active")]
        assert not f.calls("hub.history.read","remote")
        assert not any("Excluded tool body" in e.get("text","") for e in tree())
        shot("hub")
        click("history-delete")
        click("history-cancel")
        assert not f.calls("hub.history.exclude")
        click("history-delete")
        click("history-confirm")
        contains("Excluded")
        click("history-item-0")
        click("history-confirm")
        assert [p["excluded"] for p in f.calls("hub.history.exclude")]==[True,False]
        click("history-saved")
        click("history-confirm")
        assert f.saved
        click("history-toggle")
        click("history-cancel")
        assert f.history
        click("history-toggle")
        click("history-confirm")
        assert not f.history and not f.saved
        click("environments-done")
        print("PASS  offline Hub copies, privacy filtering, exclusion, re-enable and deletion confirmation")

    def inspect():
        click("chat-task-watch-delegate")
        contains("Checking the empty input case.")
        shot("task")
        click("chat-task-watch-delegate")
        click("chat-task-stop-delegate")
        contains("Stopped")
        assert f.calls("tasks.stop")==[dict(id="child")]
        assert not f.calls("tasks.stop","remote")
        win.key("ctrl+alt+i")
        click("inspector-service-postgres")
        contains("Database system is ready")
        shot("inspector")
        click("inspector-service-shell")
        wait("attached service shell",lambda _:f.calls("pty.attach"))
        assert f.calls("services.shell")==[dict(sessionId="active",service="postgres")]
        assert not f.calls("services.shell","remote")
        print("PASS  live task card, explicit delegation stop and correctly routed service shell")

    def review():
        click("rail-link-2")
        click("review-manage")
        click("reviewer-item-0")
        click("reviewer-item-1")
        shot("reviewers")
        click("reviewers-save")
        wait("reviewer deltas",lambda _:len(f.calls("forge.setReviewers"))==2)
        assert f.reviewers==[dict(login="alex",team=False)]
        assert [p["requested"] for p in f.calls("forge.setReviewers")]==[True,False]
        click("review-checkout")
        contains("This should cover empty drafts too.")
        shot("workspace")
        click("review-workspace-editor")
        element("editor-pr")
        assert f.calls("editor.read")[-1]["sessionId"]=="checkout"
        click("editor-pr")
        click("review-workspace-back")
        click("review-browse")
        click("review-repo-clone-0")
        assert f.calls("forge.clone")==[dict(forge="fixture",repo="team/tools")]
        assert not f.calls("forge.approve")
        print("PASS  reviewer additions and removals, annotated checkout, editor roundtrip and clone")

    def history():
        click("rail-link-0")
        click("task-card-local/1")
        click("task-history")
        contains("Area · Workspace")
        shot("board-history")
        click("task-history-back")
        click("task-cancel")
        assert f.calls("board.history")==[dict(ref="local/1")]
        click("tasks-back")
        print("PASS  board history, area labels and return to the edit form")

    element("rail-thread-@1:active")
    click("rail-thread-active")
    element("chat-task-stop-delegate")
    for action in (workers,hub,inspect,history,review):
        if not only or only==action.__name__:action()
    assert not f.errors,f.errors


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",type=Path,default=ROOT/"target/debug/saturn-rune-demo")
    parser.add_argument("--only",choices=["workers","hub","inspect","history","review"])
    opts=parser.parse_args()
    f=Providers()
    OUT.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-provider-") as temp,serve(
        f.handle,"127.0.0.1",0,process_request=f.handshake,close_timeout=1
    ) as server:
        home=Path(temp)
        url=f"ws://127.0.0.1:{server.socket.getsockname()[1]}"
        f.remotes=[dict(name="Mars",url=f"{url}/remote",token="fixture-only")]
        (home/"config").mkdir()
        (home/"config/config.toml").write_text(f'[machines.Mars]\nurl = "{url}/remote"\ntoken = "fixture-only"\n')
        thread=threading.Thread(target=server.serve_forever,daemon=True)
        thread.start()
        try:
            flags=["--live","--bundled","--inspect-socket",home/"rune.sock"]
            env=dict(SATURN_URL=url,SATURN_TOKEN="fixture-only")
            with Window(opts.binary,home,flags,1680,1030,env) as win:
                try:
                    exercise(win,f,opts.only)
                except BaseException:
                    win.snap(OUT/f"provider-{opts.only or 'all'}-failure.png")
                    es=win.inspect()["tree"]["elements"]
                    print([e.get("key") for e in es if e.get("key")][-80:])
                    print([e.get("text") for e in es if e.get("text")][-45:])
                    print(f.requests[-12:])
                    raise
        finally:
            server.shutdown()
            thread.join(timeout=3)


if __name__=="__main__":
    main()
