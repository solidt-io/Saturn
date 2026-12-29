#!/usr/bin/env python3
"""Exercise native plan limits, competing machines, usage charts and costs.

An isolated X server and two loopback socket fixtures only. No account,
real usage history, provider program or user config is accessed.
"""
from argparse import ArgumentParser
import json
from pathlib import Path
import tempfile
import threading
import time

from websockets.sync.server import serve

from daemon import eventually
from live import Fixture
from native import Window
from plans import Controls
from workspace import OUT, ROOT, elements, wait_for

HOUR = 3600000
DAY = 24 * HOUR
AGENT = "mistral-vibe"


class Meter(Fixture):
    def __init__(self):
        super().__init__()
        self.now = int(time.time() * 1000)
        self.release = threading.Event()
        self.pending = threading.Event()
        self.app = {}
        self.empty = False

    def report(self, remote=False):
        now = self.now
        system = dict(platform="linux", name="Mars" if remote else "Local", cpu=36.5,
                      memTotal=16 << 30, memUsed=6 << 30, load=[1.25, .6, .22],
                      agents=2, sessions=5, uptime=3600., power=75.,
                      gpus=[dict(name="Example GPU", util=14., memUsed=1 << 30, memTotal=4 << 30, power=29.)])
        def plan(provider, label, windows, **fields):
            return dict(provider=provider, label=label, windows=[
                dict(label=name, used=value, resetsAt=now + delta if delta is not None else None)
                for name, value, delta in windows], source="Fixture", fetchedAt=now + int(remote), **fields)
        plans = [
            plan(AGENT, "Mistral Vibe", [("month", 71 if remote else 31, 16 * DAY),
                                         ("week", 104 if remote else 89, DAY)], providerSnapshot=True, overageEnabled=not remote),
            plan("codex", "Codex", [("5h", 64 if remote else 62, 4 * HOUR)], accountKey="test-shared"),
        ]
        if not remote:
            plans += [plan("other-provider", "Budget source", [("week", 27, DAY)], providerSnapshot=True),
                      plan("old", "Old account", [("week", 98, -HOUR)]),
                      plan("partial", "Partial provider", [("week", 24, None), ("month", 52, -DAY)],
                           error="Monthly data delayed"),
                      plan("login", "Login required", [], error="Credentials expired"),
                      plan("empty", "No windows", [])]
        return dict(machine=system, plans=[] if self.empty else plans)

    def reply(self, machine, method, args):
        remote = machine != "local"
        if method == "sessions.list":
            row = super().reply(machine, method, args)[0]
            row.update(agent=AGENT, model="demo", driver="provider", lastActivity=10 if remote else 2000)
            return [row]
        if method == "agents.list":
            return [dict(name=AGENT, run="fixture", installed=True, chat="provider", models=["demo"],
                         provider=dict(label="Mistral Vibe", version="1", capabilities=["usage"]))]
        if method == "chat.context":
            return dict(used=20000, limit=100000)
        if method == "usage.get":
            result = self.report(remote)
            if args.get("cachedOnly"):
                if not remote and len(self.calls(method)) == 1:
                    # A stream update arrives before an older cached-only RPC.
                    self.emit("usage.changed", **self.report())
                    result["plans"][0]["windows"][0]["used"] = 99
                    result["plans"][0]["overageEnabled"] = False
                return result
            if not self.pending.is_set() and not remote:
                self.pending.set()
                if not self.release.wait(15):
                    raise AssertionError("Usage page failed to surface loading")
            return result
        if method == "usage.spend":
            assert args["bySession"] is True
            hour = self.now // HOUR * HOUR
            def entry(agent, model, hours_ago=0, cost=None, records=1, missing=1):
                return dict(sessionId="active", agent=agent, model=model, hour=hour-hours_ago*HOUR,
                            turns=records, input=1000000, output=100000, cacheRead=200000, cacheWrite=50000,
                            cost=cost, unpriced=missing)
            rows = ([entry(AGENT, "remote", cost=3., missing=0)] if remote else [
                entry(AGENT, "demo", cost=2.75, records=2),
                entry(AGENT, "unknown"),
                entry("codex", "gpt-6.3-astra"),
                entry("codex", "gpt-6.3-astra", hours_ago=23),
                entry("codex", "gpt-6.3-astra", hours_ago=24*14),
                entry("codex", "gpt-6.3-astra", hours_ago=24*60),
            ])
            return [row for row in rows if row["hour"] >= args["since"]]
        if method == "usage.history":
            assert args["points"] == 240
            return [dict(at=args["since"] + i*((self.now-args["since"])//30), cpu=20+i*2, power=50+i,
                         gpu=12+2*i, memUsed=(4 << 30) + i*5000000, memTotal=16 << 30)
                    for i in range(31)]
        if method == "app.set":
            for key, value in args["patch"].items():
                if value is None:
                    self.app.pop(key, None)
                else:
                    self.app[key] = value
            return self.app
        if method == "app.get":
            return self.app
        return super().reply(machine, method, args)


def exercise(args, fixture, ui):
    win = ui.win

    def labelled(key, part):
        return wait_for(win, lambda e: part in e.get(key, {}).get("label", ""), f"{key} {part}")[key]

    def current(prefix):
        return [v.get("label", "") for k, v in elements(win).items() if k.startswith(prefix)]

    def snap(name):
        if not args.no_snapshots:
            win.snap(args.out / f"usage-{name}.png")

    def top():
        win.x("mousemove", win.width-70, 180, "click", "--repeat", "18", "--delay", "12", "4")
        win.wait(.3)

    def choose(key, title):
        ui.press(key)
        rows = wait_for(win, lambda e: any(k.startswith(key+"-") and v.get("label") == title
                                            for k, v in e.items()), title)
        ui.press(next(k for k, v in rows.items() if k.startswith(key+"-") and v.get("label") == title))

    ui.press("rail-thread-active")
    row = labelled("chat-budget", "Monthly 31%")["label"]
    assert "Weekly 89%" in row and "may be billed" in row
    labelled("chat-context", "20% context")
    assert all(call == {"cachedOnly": True} for call in fixture.calls("usage.get"))
    ui.text("chat-input", "Keep this draft")
    snap("budget")
    ui.press("rail-thread-@1:active")
    row = labelled("chat-budget", "Monthly 71%")["label"]
    assert "Weekly 104% used" in row and "Pay-as-you-go off" in row
    fixture.emit("usage.changed", **fixture.report())
    win.wait(.2)
    assert "Monthly 71%" in ui.show("chat-budget")["label"]
    ui.press("rail-thread-active")
    labelled("chat-budget", "Monthly 31%")
    assert ui.show("chat-input")["text"] == "Keep this draft"
    unknown = fixture.report()
    del unknown["plans"][0]["overageEnabled"]
    fixture.emit("usage.changed", **unknown)
    labelled("chat-budget", "Pay-as-you-go unknown")
    fixture.empty = True
    fixture.emit("usage.changed", **fixture.report())
    labelled("chat-budget", "No plan limits")
    fixture.empty = False
    fixture.emit("usage.changed", **fixture.report())
    labelled("chat-budget", "Monthly 31%")
    print("Provider budgets survived competing reports and disappeared on a cleared subscription.")

    ui.press("chat-budget")
    assert fixture.pending.wait(5)
    labelled("usage-report-status-0", "Loading")
    fixture.release.set()
    labelled("usage-totals", "$2.75 · 3 records")
    assert "2 unpriced" in ui.show("usage-totals")["label"]
    assert len(current("usage-window-")) == 2
    top()
    choose("usage-provider", "All providers")
    choose("usage-environment", "All environments")
    labelled("usage-totals", "$30.91 · 6 records")
    windows = current("usage-window-")
    assert len([row for row in windows if "Codex" in row]) == 1
    assert any("Codex" in row and "64% used" in row for row in windows)
    assert any("104% used · 0% left" in row for row in windows)
    assert any("Old account" in row and "Window expired" in row for row in windows)
    assert any("Partial provider" in row and "24% used" in row for row in windows)
    assert any("Credentials expired" in row for row in current("usage-plan-error-"))
    assert any("partial" in row for row in current("usage-plan-"))
    assert any("No windows" in row and "empty" in row for row in current("usage-plan-"))
    assert len(current("usage-overage-")) == 3
    assert "Pay-as-you-go unknown" in current("usage-overage-")
    snap("activity")
    print("Verified account deduplication, separate budgets, partial, missing and expired windows.")

    ui.press("usage-cost")
    labelled("usage-activity", "Estimated cost")
    ui.press("usage-breakdown")
    labelled("usage-provider-cost-0", "Input 2000000")
    labelled("usage-provider-cost-0-source", "Estimated $25.16")
    labelled("usage-provider-cost-1-source", "Provider reported $5.75")
    assert any("unknown · Unavailable" in text for text in current("usage-model-cost-"))
    snap("cost")
    ui.press("usage-breakdown")
    choose("usage-session", "Mars · A different machine")
    labelled("usage-totals", "$3.00 · 1 record")
    choose("usage-session", "All sessions")
    choose("usage-model", "mistral-vibe · unknown")
    labelled("usage-totals", "Unavailable")
    ui.press("usage-prices")
    for n, value in enumerate(["2", "4", "1", "3"]):
        ui.text(f"usage-price-0-{n}", value)
    ui.press("usage-apply-0")
    labelled("usage-totals", "$2.75 · 1 record")
    assert fixture.app["usage_prices"] == [dict(agent=AGENT, model="unknown", rates=[2.,4.,1.,3.])]
    ui.press("usage-reset-0")
    labelled("usage-totals", "Unavailable")
    assert "usage_prices" not in fixture.app
    ui.press("usage-prices")
    choose("usage-model", "All models")
    print("Checked per-model input, output, cache prices, provider subtotals and local price reset.")
    for key, n in [("today", None), ("24h", 6), ("7", 6), ("30", 7), ("90", 8)]:
        before = len(fixture.calls("usage.spend"))
        ui.press("usage-period-" + key)
        eventually(lambda: len(fixture.calls("usage.spend")) > before, key)
        if n is not None:
            labelled("usage-totals", f"· {n} records")
        if key == "24h":
            assert fixture.calls("usage.spend")[-1]["since"] == fixture.now//HOUR*HOUR - 23*HOUR
    win.key("t")
    labelled("usage-activity", "Processed tokens")
    win.key("c")
    labelled("usage-activity", "Estimated cost")
    win.key("ctrl+shift+2")
    labelled("usage-totals", "· 6 records")
    win.key("l")
    win.wait(.4)
    snap("limits")
    top()
    ui.press("usage-compute")
    for key in ["usage-cpu", "usage-memory", "usage-gpu", "usage-power"]:
        ui.show(key)
    ui.press("usage-machine-1")
    for span in ["1h", "24h", "7d"]:
        before = len(fixture.calls("usage.history", "remote"))
        ui.press("usage-span-" + span)
        eventually(lambda: len(fixture.calls("usage.history", "remote")) > before, span)
    snap("compute")
    ui.press("usage-refresh")
    eventually(lambda: any(call.get("refresh") for call in fixture.calls("usage.get", "remote")), "forced refresh")
    ui.press("usage-close")
    labelled("chat-budget", "Monthly 31%")
    assert ui.show("chat-input")["text"] == "Keep this draft"
    assert not fixture.calls("chat.send")
    print("All five periods, chart shortcuts, three history spans and two machine views passed.")


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_true")
    args = parser.parse_args()
    if not args.no_snapshots:
        args.out.mkdir(parents=True, exist_ok=True)
    fixture = Meter()
    with tempfile.TemporaryDirectory(prefix="saturn-usage-") as home, serve(
        fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake, close_timeout=1
    ) as server:
        root = Path(home)
        url = f"ws://127.0.0.1:{server.socket.getsockname()[1]}"
        fixture.remotes = [dict(name="Mars", url=f"{url}/remote", token="fixture-only")]
        (root / "config").mkdir()
        (root / "config/config.toml").write_text(f'[machines.Mars]\nurl="{url}/remote"\ntoken="fixture-only"\n')
        env = dict(SATURN_URL=url, SATURN_TOKEN="fixture-only", TZ="UTC")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            flags = ["--live", "--bundled", "--inspect-socket", str(root / "rune.sock")]
            with Window(args.binary, root, flags, 1580, 1300, env) as win:
                try:
                    exercise(args, fixture, Controls(win))
                    assert not fixture.errors, fixture.errors
                except Exception:
                    fixture.release.set()
                    if not args.no_snapshots:
                        win.snap(args.out / "usage-failed.png")
                    tree = elements(win)
                    print("Errors", fixture.errors[:3], "requests", fixture.requests[-5:])
                    print("Usage", [(k, v.get("label")) for k, v in tree.items() if k.startswith(("usage-", "chat-budget"))][:60])
                    print("Text", [e.get("text", "")[:120] for e in win.inspect()["tree"]["elements"] if e.get("text")][:30])
                    raise
        finally:
            fixture.release.set()
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    main()
