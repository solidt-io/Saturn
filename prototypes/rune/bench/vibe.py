#!/usr/bin/env python3
"""Exercise the published Vibe server and shipped adapter against a loopback model.
No customer login, remote model requests, persistent home or real tools required.
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from websockets.sync.client import connect

from daemon import call, local_daemon
from native import Window
from workspace import ROOT, OUT, click, wait_for, elements

AGENT = "mistral-vibe"
MODEL = "deepseek-test-only"


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def send_json(self, value):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(value).encode())

    def do_GET(self):
        if self.path.startswith(("/api/vibe/whoami", "/api/vibe/account-context")):
            return self.send_json(dict(plan_type=self.server.plan, plan_name="Pro", is_vibe_api_key=True,
                                       has_paid_vibe_entitlement=True))
        if self.path.startswith("/v1/billing/subscription"):
            return self.send_json(dict(plan_name="Pro", vibe_payg_enabled=self.server.payg))
        if self.path.startswith("/v1/billing/budget"):
            return self.send_json(dict(vibe_budget=dict(included=True, usage_percentage=12.25,
                reset_at="2035-09-11T00:00:00Z", windows=[dict(name="week", usage_percentage=18.75)])))
        if self.path.startswith("/v1/model-catalog"):
            return self.send_json(dict(models=[
                dict(id=MODEL, label="DeepSeek • local fixture", recommended=True,
                     max_context_length=64000, parameters=dict(reasoning=["low", "high"]),
                     capabilities=dict(completion_chat=True, function_calling=True, vision=True)),
                dict(id="test-upgrade", label="Locked", requires={"kind": "higher_plan"},
                     capabilities=dict(completion_chat=True, function_calling=True))]))
        # Optional connector discovery and extended model metadata are absent.
        self.send_error(404)

    def do_POST(self):
        # Some Vibe releases close promptly on a finish reason, before [DONE].
        with contextlib.suppress(BrokenPipeError, ConnectionResetError):
            self.completion()

    def completion(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        assert self.path == "/v1/chat/completions" and body["model"] == MODEL, self.path
        self.server.requests.append(body)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        content = str(body["messages"][-1]["content"])
        for name in ("Wait for steering", "Wait for interrupt"):
            if name in content and name not in self.server.seen:
                self.server.seen.add(name)
                self.server.hold[name][0].set()
                self.server.hold[name][1].wait(timeout=12)
        marker = next((name for name in ("Try writing", "Confirm writing", "Ask a question", "Test the tools")
                       if name in content), None)
        if marker and marker not in self.server.seen:
            self.server.seen.add(marker)
            if marker == "Ask a question":
                name = "ask_user_question"
                args = dict(questions=[dict(question="Which file?", header="File",
                                            options=[dict(label="One"), dict(label="Two")])])
            elif marker == "Test the tools":
                name = "search_tool_functions"
                args = dict(mode="best_match", query="saturn delegation tasks")
            else:
                name = "write_file"
                args = dict(path="proof.txt", content="Approved in Saturn")
            tool = dict(index=0, type="function", id=f"test{len(self.server.seen):05d}",
                        function=dict(name=name, arguments=json.dumps(args)))
            deltas = [dict(role="assistant", tool_calls=[tool])]
            reason = "tool_calls"
        else:
            deltas = [dict(role="assistant", content="Saturn "), dict(content="offline "), dict(content="response.")]
            reason = "stop"
        for i, delta in enumerate([*deltas, {}]):
            end = i == len(deltas)
            frame = dict(id="local-test", model=MODEL, object="chat.completion.chunk", created=1734567890,
                         choices=[dict(index=0, delta=delta, finish_reason=reason if end else None)])
            if end:
                frame["usage"] = dict(prompt_tokens=21, completion_tokens=11, total_tokens=32)
            self.wfile.write(("data: " + json.dumps(frame) + "\n\n").encode())
            self.wfile.flush()
            time.sleep(.05)
        self.wfile.write(b"data: [DONE]\n\n")


def prepare(home, program, port):
    binary = home / "bin"
    binary.mkdir()
    wrapper = binary / "vibe-app-server"
    # Proxies are closed. The only reachable completion endpoint is our test model.
    wrapper.write_text(f"""#!/bin/sh
set -eu
export HTTP_PROXY=http://127.0.0.1:1 HTTPS_PROXY=http://127.0.0.1:1 ALL_PROXY=http://127.0.0.1:1
export NO_PROXY=localhost,127.0.0.1
export XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache" XDG_DATA_HOME="$HOME/.local/share"
export VIBE_HOME="$HOME/.vibe" VIBE_AUTH_MECHANISM=oidc VIBE_TOKEN_STORE=memory
export VIBE_TELEMETRY_ENABLED=false MOCK_API_KEY=offline-dummy PYTHON_KEYRING_BACKEND=keyring.backends.null.Keyring
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
echo start >> "$HOME/start.log"
exec {shlex.quote(str(program))} "$@" 2>>"$HOME/server.log"
""")
    wrapper.chmod(0o700)
    # Use the release's own ACP server for the legacy handoff check.
    acp = program.with_name("vibe-acp")
    if acp.is_file():
        other = binary / "vibe-acp"
        other.write_text(wrapper.read_text().replace(shlex.quote(str(program)), shlex.quote(str(acp))))
        other.chmod(0o700)
    (home / ".vibe").mkdir()
    (home / ".vibe/config.toml").write_text(f"""
console_base_url = "http://127.0.0.1:{port}"
enable_builtin_models = false
enable_update_checks = false
enable_telemetry = false
[[providers]]
name = "mistral"
backend = "mistral"
browser_auth_allow_origin_rewrite = true
api_base = "http://127.0.0.1:{port}/v1"
api_key_env_var = "MOCK_API_KEY"
[[models]]
name = "unselected-local-route"
alias = "local-config"
provider = "mistral"
""")
    (home / "demo").mkdir()
    (home / "config").mkdir()
    (home / "config/config.toml").write_text('[daemon]\nshell="/bin/sh"\n')
    os.environ["PATH"] = str(binary) + os.pathsep + os.environ["PATH"]


def change(ws, action):
    args = dict(op=action, id=AGENT)
    review = call(ws, "packages.preview", **args)
    assert review["manifest"]["provider"]["program"] == "vibe-app-server"
    if action == "enable":
        assert Path(review["executable"]).name == "vibe-app-server"
    return call(ws, "packages.apply", **args, approval=review["approval"])


def settled(ws, sid, expected):
    until = time.monotonic() + 35
    while time.monotonic() < until:
        chat = call(ws, "chat.get", id=sid)
        errors = [i["text"] for i in chat["items"] if i.get("tone") == "error"]
        if errors:
            raise AssertionError(errors)
        messages = [i for i in chat["items"] if i["kind"] == "assistant"]
        if len(messages) == expected and not chat["busy"]:
            assert all(i["text"] == "Saturn offline response." for i in messages), messages
            return chat
        time.sleep(.1)
    raise AssertionError(chat)


@contextlib.contextmanager
def connection(home, daemon):
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            yield ws


def run(home, daemon, model):
    with connection(home, daemon) as ws:
        install = next(p for p in call(ws, "packages.list")["packages"] if p["id"] == AGENT)
        assert not install["enabled"] and install["installed"]
        agents = call(ws, "agents.list")
        assert any(p["name"] == "vibe" and p["chat"] == "acp" for p in agents)
        assert all(p["name"] != AGENT for p in agents)
        assert not (home / "start.log").exists()
        cli = daemon.resolve().with_name("saturn")
        if cli.is_file():
            env = dict(PATH=os.environ["PATH"], HOME=str(home), SATURN_HOME=str(home),
                       SATURN_TOKEN=(home / "state/token").read_text().strip(),
                       SATURN_URL=f"ws://127.0.0.1:{ws.remote_address[1]}")
            def saturn(*args):
                return subprocess.check_output([cli, *args], env=env, cwd=home, text=True, timeout=16)
            saturn("package", "new", "test.echo", "provider")
            cases = ROOT.parents[1] / "examples/rune/provider-tests/line-chat.json"
            lint = json.loads(saturn("provider", "check", "test.echo", "--cases", cases))
            assert lint["cases"] == 4 and not lint["launched"]
            lint = json.loads(saturn("provider", "check", AGENT))
            assert lint["program"] == "vibe-app-server" and not lint["launched"]
            review = json.loads(saturn("package", "enable", AGENT))
            saturn("package", "enable", AGENT, "--approve", review["approval"])
            print("The public CLI created and tested a second adapter, then reviewed and enabled Vibe.")
        else:
            change(ws, "enable")
        assert not (home / "start.log").exists()
        agent = next(p for p in call(ws, "agents.list", refresh=True) if p["name"] == AGENT)
        assert agent["models"] == [MODEL] and "high" in agent["efforts"][MODEL], agent
        print("Vibe offered the signed-in test catalog, excluding a locked model and a local override.")
        project = call(ws, "projects.add", paths=[str(home / "demo")], name="Saturn")
        session = call(ws, "compose.start", agent=AGENT, projectId=project["id"], worktree=False,
                       model="", effort="high", access="ask", view="chat", prompt="First local message")
        sid = session["id"]
        first = settled(ws, sid, 1)
        assert len([i for i in first["items"] if i["kind"] == "user"]) == 1
        current = next(s for s in call(ws, "sessions.list") if s["id"] == sid)
        assert current["model"] == MODEL and current["ref"], current
        remote = current["ref"]
        print("One real Vibe turn streamed through the package and pinned its default model alias.")
        usage = call(ws, "usage.get", refresh=False)
        plan = next((p for p in usage["plans"] if p["provider"] == AGENT), None)
        assert plan, [p["provider"] for p in usage["plans"]]
        windows = {w["label"]: w["used"] for w in plan["windows"]}
        assert windows == {"month": 12.25, "week": 18.75}, windows
        assert plan["overageEnabled"] is False, plan
        print("Vibe usage windows and pay-as-you-go status reached Saturn separately from model tokens.")
        change(ws, "disable")
        assert call(ws, "chat.get", id=sid)["items"] == first["items"]
        try:
            call(ws, "chat.send", id=sid, text="Must not be delivered")
        except RuntimeError as err:
            assert "provider" in str(err).lower(), err
        else:
            raise AssertionError("A disabled provider accepted another turn")
    starts = (home / "start.log").read_text()
    model.payg = True
    with connection(home, daemon) as ws:
        assert call(ws, "chat.get", id=sid)["items"] == first["items"]
        assert (home / "start.log").read_text() == starts
        change(ws, "enable")
        call(ws, "chat.send", id=sid, text="Second local message")
        second = settled(ws, sid, 2)
        assert [i["text"] for i in second["items"] if i["kind"] == "user"] == ["First local message", "Second local message"]
        current = next(s for s in call(ws, "sessions.list") if s["id"] == sid)
        assert current["model"] == MODEL and current["ref"] == remote
        assert len(model.requests) == 2, len(model.requests)
        limits = call(ws, "usage.get", cachedOnly=True)["plans"]
        assert next(p for p in limits if p["provider"] == AGENT)["overageEnabled"] is True, limits
        assert any("Pay-as-you-go is enabled" in i.get("text", "") for i in second["items"])
        assert "First local message" in json.dumps(model.requests[-1]["messages"])
        assert "offline response." in json.dumps(model.requests[-1]["messages"])
        assert all("Must not be delivered" not in json.dumps(r) for r in model.requests)
        print("Offline history, disable, daemon restart and native Vibe session resume passed.")
        actions(ws, sid, home, model)
        if (home / "bin/vibe-acp").is_file():
            handoff(ws, sid, model)
        # Change the service entitlement while the previous connection can
        # still have a cached account. A fresh process must resume the same
        # session and verify its account before receiving another prompt.
        model.plan = "api"
        model.payg = False
        try:
            count = len(model.requests)
            starts = (home / "start.log").read_text()
            call(ws, "chat.send", id=sid, text="Must recheck an open account")
            report = state_until(ws, sid, lambda c: not c["busy"]
                                 and any("subscription" in i.get("text", "") and i.get("tone") == "error"
                                         for i in c["items"][-4:]), "changed subscription", allow_error=True)
            assert "Must recheck an open account" in str(report["items"][-4:])
            assert len((home / "start.log").read_text().splitlines()) > len(starts.splitlines())
            assert len(model.requests) == count
            limits = call(ws, "usage.get", cachedOnly=True)["plans"]
            assert not any(p["provider"] == AGENT for p in limits), limits
            print("A rapid follow-up rechecked the same session, cleared stale limits and stopped after a plan change.")
            blocked = call(ws, "compose.start", agent=AGENT, projectId=project["id"], worktree=False,
                           model=MODEL, access="ask", view="chat", prompt="Never use a metered replacement")
            chat = state_until(ws, blocked["id"], lambda c: not c["busy"]
                               and any(i.get("tone") == "error" for i in c["items"]),
                               "rejected API account", allow_error=True)
            errors = [i["text"] for i in chat["items"] if i.get("tone") == "error"]
            assert len(errors) == 1 and "subscription" in errors[0], errors
            assert not any("Never use a metered replacement" in str(r) for r in model.requests)
            print("A simulated change to an API-only account stopped before model inference.")
        finally:
            model.plan = "chat"


def state_until(ws, sid, condition, label, allow_error=False):
    until = time.monotonic() + 22
    while time.monotonic() < until:
        chat = call(ws, "chat.get", id=sid)
        errors = [i["text"] for i in chat["items"] if i.get("tone") == "error"]
        if errors and not allow_error:
            raise AssertionError(errors)
        if condition(chat):
            return chat
        time.sleep(.09)
    raise AssertionError((label, chat["items"][-3:], chat["approvals"]))


def actions(ws, sid, home, model):
    def request(text):
        call(ws, "chat.send", id=sid, text=text)
        chat = state_until(ws, sid, lambda c: c["approvals"], text)
        assert chat["busy"] and len(chat["approvals"]) == 1
        return chat["approvals"][0]

    def done():
        return state_until(ws, sid, lambda c: not c["busy"] and not c["approvals"], "callback settled")

    proof = home / "demo/proof.txt"
    write = request("Try writing")
    assert not proof.exists() and "proof.txt" in str(write)
    call(ws, "chat.approve", id=sid, approval=write["id"], decision="deny")
    done()
    assert not proof.exists()
    print("Vibe respected a denial in Ask mode.")

    ok = request("Confirm writing")
    assert ok["id"] != write["id"]
    call(ws, "chat.approve", id=sid, approval=write["id"], decision="allow")
    assert call(ws, "chat.get", id=sid)["approvals"] == [ok]
    assert not proof.exists()
    call(ws, "chat.approve", id=sid, approval=ok["id"], decision="allow")
    done()
    assert proof.read_text().strip() == "Approved in Saturn"
    print("Vibe accepted one explicit permission and ignored the stale one.")

    question = request("Ask a question")
    q = question["questions"][0]
    assert q["question"] == "Which file?" and q["options"][1]["label"] == "Two"
    call(ws, "chat.answer", id=sid, approval=question["id"], answers={q["id"]: ["Two"]})
    done()
    assert "Two" in json.dumps(model.requests[-1]["messages"][-1])
    print("Structured Vibe questions made a round trip through chat.answer.")

    call(ws, "chat.send", id=sid, text="Test the tools")
    done()
    assert "mcp_saturn.tasks_list" in str(model.requests[-1]["messages"][-1])
    print("The Vibe tool search found delegations through the Saturn session MCP.")

    def delayed(name):
        start, resume = model.hold[name]
        call(ws, "chat.send", id=sid, text=name)
        assert start.wait(timeout=12), name
        assert call(ws, "chat.get", id=sid)["busy"]
        return resume

    resume = delayed("Wait for steering")
    call(ws, "chat.send", id=sid, text="Change direction")
    time.sleep(.4)
    resume.set()
    chat = done()
    assert sum(i["kind"] == "user" and i["text"] == "Change direction" for i in chat["items"]) == 1
    assert "Change direction" in str(model.requests[-1]["messages"]), chat["items"][-4:]
    print("Steering reached the running Vibe turn exactly once.")

    resume = delayed("Wait for interrupt")
    call(ws, "chat.interrupt", id=sid)
    try:
        chat = done()
        assert any("interrupted" in i.get("text", "").lower() for i in chat["items"][-3:]), chat["items"][-3:]
    finally:
        resume.set()
    print("Vibe interrupted an in-flight turn without waiting for the endpoint.")


def handoff(ws, sid, model):
    def users(chat):
        return [r["text"] for r in chat["items"] if r["kind"] == "user"]

    def switch(agent):
        count = len(model.requests)
        result = call(ws, "chat.switch", id=sid, model=MODEL, agent=agent)
        assert result["agent"] == agent
        assert len(model.requests) == count
        return result

    prompts = users(call(ws, "chat.get", id=sid))
    legacy = switch("vibe")
    assert legacy["driver"] == "acp"
    call(ws, "chat.send", id=sid, text="Compatibility test")
    def finished(c):
        return not c["busy"] and c["ready"] and c["items"] and c["items"][-1].get("kind") == "assistant"
    acp = state_until(ws, sid, finished, "Vibe ACP response")
    assert users(acp) == prompts + ["Compatibility test"], users(acp)
    native = switch(AGENT)
    assert native["driver"] == "provider"
    assert users(call(ws, "chat.get", id=sid)) == users(acp)
    call(ws, "chat.send", id=sid, text="Back to native")
    done = state_until(ws, sid, finished, "Return to Vibe app server")
    assert users(done) == prompts + ["Compatibility test", "Back to native"]
    assert "Compatibility test" in str(model.requests[-1]["messages"][-1])
    print("Vibe ACP and the new package shared a visible timeline without resending on switch.")


def exercise_ui(home, daemon, binary):
    OUT.mkdir(exist_ok=True, parents=True)
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            change(ws, "disable")
            project = next(p for p in call(ws, "projects.list") if p["name"] == "Saturn")
            args = ["--live", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(binary, home, args, 1480, 1050, env) as win:
                def show(k):
                    return wait_for(win, lambda e: k in e and not e[k].get("inert"), k)

                def press(k):
                    show(k)
                    click(win, k)
                    win.wait(.12)

                def shot(k):
                    win.wait(.28)
                    win.snap(OUT / ("vibe-" + k + ".png"))

                try:
                    press("rail-settings")
                    press("settings-providers")
                    show("provider-manage-" + AGENT)
                    starts = (home / "start.log").read_text()
                    press("provider-check-" + AGENT)
                    report = "provider-report-" + AGENT
                    wait_for(win, lambda e: "Found vibe-app-server" in e.get(report, {}).get("text", ""), "offline setup")
                    assert starts == (home / "start.log").read_text()
                    shot("disabled")
                    press("provider-manage-" + AGENT)
                    press("feature-toggle")
                    show("package-confirm")
                    shot("review")
                    press("package-confirm")
                    show("feature-" + AGENT + "-disable")
                    press("settings-providers")
                    show("provider-card-" + AGENT)
                    shot("providers")
                    press("settings-close")
                    press("rail-compose-" + project["id"])
                    press("choose-agent")
                    listing = wait_for(win, lambda e: any(k.startswith("choose-agent-") and "Mistral Vibe" in str(v.get("label")) for k,v in e.items()), "Vibe choice")
                    press(next(k for k,v in listing.items() if k.startswith("choose-agent-") and "Mistral Vibe" in str(v.get("label"))))
                    press("choose-model")
                    show("choose-model-0")
                    shot("thread")
                    press("choose-model-0")
                    press("choose-effort-high")
                    press("choose-access")
                    press("choose-access-1")
                    if "new worktree" in str(elements(win).get("choose-worktree", {}).get("label", "")).lower():
                        press("choose-worktree")
                    press("dialog-input")
                    win.x("type", "--delay", "8", "Native Vibe check")
                    press("dialog-accept")
                    show("chat-input")
                    data = wait_for(win, lambda e: any(k.startswith("chat-Quote reply-") for k in e), "Streamed Vibe reply")
                    assert "Native Vibe check" in json.dumps(win.inspect()["tree"]["elements"])
                    assert "chat-plan" not in data and "chat-hints" not in data
                    data = wait_for(win, lambda e: "Pay-as-you-go off" in e.get("chat-budget", {}).get("label", ""),
                                    "confirmed account limits")
                    budget = data["chat-budget"]["label"]
                    assert "Monthly" in budget and "Weekly" in budget, budget
                    press("chat-input")
                    win.x("type", "--delay", "8", "draft remains")
                    press("chat-model")
                    data = show("chat-model-choice-0")
                    assert "chat-menu-high" in data and "chat-menu-ultra" not in data
                    assert data["chat-input"].get("text") == "draft remains"
                    shot("model")
                    print("Native Rune provider settings, review, thread, picker and untouched draft passed.")
                except Exception:
                    shot("failure")
                    print([k for k in elements(win) if k.startswith(("chat-", "settings-", "choose-", "feature-", "provider-", "dialog-", "package-"))][-62:])
                    raise


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--vibe", type=Path, default=shutil.which("vibe-app-server"))
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--ui", type=Path, help="Also test an inspector-enabled Rune UI binary")
    args = parser.parse_args()
    if not args.vibe:
        parser.error("Provide a released vibe-app-server binary with --vibe")
    with tempfile.TemporaryDirectory(prefix="saturn-vibe-") as directory, \
            ThreadingHTTPServer(("127.0.0.1", 0), Model) as model:
        model.requests = []
        model.payg = False
        model.plan = "chat"
        model.seen = set()
        model.hold = {name: (threading.Event(), threading.Event())
                      for name in ("Wait for steering", "Wait for interrupt")}
        threading.Thread(target=model.serve_forever, daemon=True).start()
        home = Path(directory)
        prepare(home, args.vibe.absolute(), model.server_port)
        try:
            run(home, args.daemon, model)
            if args.ui:
                exercise_ui(home, args.daemon, args.ui)
        except Exception:
            for log in ["daemon.log", "server.log"]:
                if (home / log).exists():
                    print((home / log).read_text()[-1600:])
            raise
        finally:
            model.shutdown()


if __name__ == "__main__":
    main()
