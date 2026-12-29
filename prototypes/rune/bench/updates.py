#!/usr/bin/env python3
"""Exercise the native Rune Updates pane against an isolated loopback fixture.

Checks channel preservation, stale confirmation rejection, upgrade and restart
reconnect, rollback recovery, failure logs, channel selection and agent updates.
"""
import argparse
import copy
import tempfile
import threading
import time
from pathlib import Path

from websockets.sync.server import serve

from daemon import eventually
from live import Fixture
from native import Window
from workspace import ROOT, click, elements, wait_for


def build(commit, channel="stable", age=60):
    return dict(commit=commit, time=int(time.time()) - age, dirty=False, channel=channel)


class UpdateFixture(Fixture):
    def __init__(self):
        super().__init__()
        self.channel = "stable"
        self.current = "1111111aaaa"
        self.latest = "2222222bbbb"
        self.previous = "0000000aaaa"
        self.job = None
        self.log = []
        self.changes = [
            dict(commit="2222222bbbb", subject="Fix native reconnect recovery", time=int(time.time()) - 30),
        ]
        self.agents = [
            dict(
                name="claude",
                path="/usr/local/bin/claude",
                current="1.0.0",
                latest="1.1.0",
                available=True,
                method="self",
                command="/usr/local/bin/claude update",
                updating=False,
                error=None,
            ),
            dict(
                name="codex",
                path="/nix/store/demo/bin/codex",
                current="0.9.0",
                latest="1.0.0",
                available=True,
                method="nix",
                command=None,
                updating=False,
                error=None,
            ),
        ]

    def status(self):
        available = self.latest != self.current
        return dict(
            channel=self.channel,
            repo="https://example.invalid/saturn.git",
            current=build(self.current, self.channel, 3600),
            latest=build(self.latest, self.channel, 60),
            available=available,
            changes=self.changes if available else [],
            previous=build(self.previous, self.channel, 7200) if self.previous else None,
            checked=int(time.time()),
            checking=False,
            error=None,
            job=copy.deepcopy(self.job),
            log=list(self.log),
            agents=copy.deepcopy(self.agents),
        )

    def push_status(self):
        self.emit("update.changed", **self.status())

    def reply(self, machine, method, args):
        if method == "update.status":
            if args.get("channel"):
                self.channel = args["channel"]
            return self.status()
        if method == "update.run":
            self.job = dict(
                state="running",
                channel=args.get("channel") or self.channel,
                commit=self.latest,
                rollback=False,
                started=int(time.time()),
                finished=None,
                restarted=False,
                error=None,
            )
            self.log = ["Fetching update...", "Installing native package..."]
            return self.status()
        if method == "update.rollback":
            self.job = dict(
                state="running",
                channel=None,
                commit=self.previous,
                rollback=True,
                started=int(time.time()),
                finished=None,
                restarted=False,
                error=None,
            )
            self.log = ["Going back to the previous install"]
            return self.status()
        if method == "update.agent":
            for agent in self.agents:
                if agent["name"] == args.get("name"):
                    agent["current"] = agent["latest"]
                    agent["available"] = False
                    agent["updating"] = False
            return self.status()
        return super().reply(machine, method, args)


def run(binary):
    fixture = UpdateFixture()
    with serve(fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake,
               close_timeout=1, max_size=8 << 20) as server:
        port = server.socket.getsockname()[1]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory(prefix="saturn-updates-") as directory:
                home = Path(directory)
                env = dict(SATURN_URL=f"ws://127.0.0.1:{port}", SATURN_TOKEN="fixture-only")
                args = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
                with Window(binary, home, args, 1440, 1000, env) as win:
                    def press(key):
                        wait_for(win, lambda e: key in e and not e[key].get("inert"), key)
                        click(win, key)

                    def texts():
                        return [e.get("text", "") for e in win.inspect()["tree"]["elements"] if e.get("text")]

                    press("rail-updates")
                    wait_for(win, lambda e: "updates-install-0" in e and "updates-rollback-0" in e,
                             "updates status loaded")
                    assert fixture.channel == "stable"
                    assert not fixture.calls("update.run")
                    assert any("Fix native reconnect recovery" not in t for t in texts())

                    # Expand changelog details.
                    press("updates-details-0")
                    wait_for(win, lambda e: "updates-log" in e, "changelog expanded")
                    assert any("Fix native reconnect recovery" in t for t in texts())

                    # Check now keeps existing channel untouched.
                    before_status = len(fixture.calls("update.status"))
                    press("updates-check")
                    eventually(lambda: len(fixture.calls("update.status")) > before_status, "check now")
                    assert fixture.calls("update.status")[-1] == {"check": True}
                    assert fixture.channel == "stable"

                    # Cancel confirmation sends nothing.
                    press("updates-install-0")
                    wait_for(win, lambda e: "updates-confirm" in e, "confirm dialog")
                    press("updates-cancel")
                    wait_for(win, lambda e: "updates-install-0" in e, "returned to updates")
                    assert not fixture.calls("update.run")

                    # Stale confirmation is rejected if latest commit changes before confirming.
                    press("updates-install-0")
                    wait_for(win, lambda e: "updates-confirm" in e, "confirm dialog for stale check")
                    fixture.latest = "3333333cccc"
                    fixture.changes = [
                        dict(commit="3333333cccc", subject="Newer build", time=int(time.time())),
                    ]
                    fixture.push_status()
                    win.wait(0.15)
                    press("updates-confirm")
                    eventually(lambda: any("available update changed" in t for t in texts()),
                               "stale update rejected")
                    assert not fixture.calls("update.run")
                    print("Verified read-only status, changelog, cancel and stale confirmation rejection.")

                    # Confirm fresh upgrade, then simulate saturnd restart and reconnect.
                    press("updates-install-0")
                    press("updates-confirm")
                    eventually(lambda: len(fixture.calls("update.run")) == 1, "update.run called")
                    assert fixture.calls("update.run")[0] == {"channel": "stable"}
                    assert fixture.channel == "stable"
                    eventually(lambda: any("Updating" in t for t in texts()), "running update shown")

                    fixture.previous = fixture.current
                    fixture.current = "3333333cccc"
                    fixture.job = dict(
                        state="installed",
                        channel="stable",
                        commit="3333333cccc",
                        rollback=False,
                        started=int(time.time()) - 5,
                        finished=int(time.time()),
                        restarted=True,
                        error=None,
                    )
                    count_before_restart = len(fixture.calls("update.status"))
                    fixture.socket.close(1012, "Daemon restarting")
                    eventually(lambda: len(fixture.calls("update.status")) > count_before_restart,
                               "updates reloaded after reconnect")
                    wait_for(win, lambda e: "updates-rollback-0" in e and "updates-install-0" not in e,
                             "new build active and rollback offered")
                    assert any("up to date" in t for t in texts())
                    assert fixture.channel == "stable"
                    print("Verified confirmed upgrade, reconnect refresh and preserved channel.")

                    # Rollback cancel, then confirmed rollback and recovery.
                    press("updates-rollback-0")
                    press("updates-cancel")
                    assert not fixture.calls("update.rollback")
                    press("updates-rollback-0")
                    press("updates-confirm")
                    eventually(lambda: len(fixture.calls("update.rollback")) == 1, "update.rollback called")
                    fixture.current, fixture.previous = fixture.previous, fixture.current
                    fixture.job = dict(
                        state="installed",
                        channel=None,
                        commit=fixture.current,
                        rollback=True,
                        started=int(time.time()) - 2,
                        finished=int(time.time()),
                        restarted=True,
                        error=None,
                    )
                    count_before_rb = len(fixture.calls("update.status"))
                    fixture.socket.close(1012, "Daemon restarting after rollback")
                    eventually(lambda: len(fixture.calls("update.status")) > count_before_rb,
                               "updates reloaded after rollback reconnect")
                    wait_for(win, lambda e: "updates-install-0" in e and "updates-rollback-0" in e,
                             "previous build restored")
                    assert fixture.channel == "stable"
                    print("Verified rollback cancellation, confirmed rollback and recovery.")

                    # Failed update job exposes error and expandable log without altering channel.
                    fixture.job = dict(
                        state="failed",
                        channel="stable",
                        commit="3333333cccc",
                        rollback=False,
                        started=int(time.time()) - 2,
                        finished=int(time.time()),
                        restarted=False,
                        error="checksum mismatch",
                    )
                    fixture.log = ["step 1 ok", "checksum mismatch in manifest"]
                    fixture.push_status()
                    eventually(lambda: any("checksum mismatch" in t for t in texts()),
                               "failure banner shown")
                    assert fixture.channel == "stable"

                    # Agent CLI update requires confirmation and updates only the chosen agent.
                    press("updates-agent-0-claude")
                    press("updates-cancel")
                    assert not fixture.calls("update.agent")
                    press("updates-agent-0-claude")
                    press("updates-confirm")
                    eventually(lambda: fixture.calls("update.agent") == [{"name": "claude"}],
                               "agent update confirmed")
                    wait_for(win, lambda e: "updates-agent-0-claude" not in e, "agent up to date")

                    # Explicit channel switch updates status without running an install.
                    press("updates-channel-0")
                    press("updates-select-nightly")
                    eventually(lambda: fixture.channel == "nightly", "nightly channel selected")
                    press("updates-channel-0")
                    press("updates-select-other")
                    press("updates-custom")
                    win.x("type", "--delay", "12", "#42")
                    win.key("Return")
                    eventually(lambda: fixture.channel == "pr:42", "PR channel selected")
                    assert len(fixture.calls("update.run")) == 1
                    assert not fixture.errors, fixture.errors
                    print("Verified failure logs, agent updates and explicit channel switching.")
        finally:
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    args = parser.parse_args()
    run(args.binary)
