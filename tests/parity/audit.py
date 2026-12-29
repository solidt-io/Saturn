#!/usr/bin/env python3
"""Check the legacy inventory, compare native entry points and enforce release readiness."""
from __future__ import annotations

import argparse
import csv
import json
import re
import sys
import tomllib
from collections import Counter
from pathlib import Path

from baseline import BASELINE, EARLIER, MAIN, ROOT, Source, compare, snapshot

MATRIX = Path(__file__).with_name("workflows.tsv")
PLATFORMS = ("service", "desktop", "mobile", "spaces", "delivery")
STATES = ("legacy", "partial", "device", "tested", "verified")
SCOPES = ("cli", "settings", "desktop", "mobile")

SURFACES = {
    "actions": "action", "config": "config", "events": "event", "mcp": "mcp",
    "customActions": "custom", "views": "view", "pluginApi": "plugin",
    "pluginSlots": "slot", "pluginLayout": "layout", "themes": "theme",
    "protocolHelpers": "helper", "platformHosts": "host", "delivery": "delivery",
    "testEntrypoints": "test",
}


def surface(kind, item):
    """Map every reference entry to a checked workflow. Keep RPC families
    and CLI forms with one owner each, even when they have several calls."""
    if kind == "methods":
        return "rpc." + item.split(".")[0]
    if kind == "cliUsage":
        return "cli." + item.split()[0]
    if kind in ("fixed", "windowKeys", "sessionPrefix"):
        return "keys." + kind
    if kind not in SCOPES and kind not in SURFACES:
        raise ValueError(f"No owner policy for {kind}")
    return f"{SURFACES.get(kind, kind)}.{item}"


def ownership(legacy, rows):
    assigned = {s: row["id"] for row in rows for s in row["surface"].split()}
    return {kind: {item: assigned.get(surface(kind, item)) for item in values}
            for kind, values in legacy.items()}


def workflows():
    with MATRIX.open() as stream:
        return list(csv.DictReader(stream, delimiter="\t"))


def check_matrix(rows, legacy):
    errors = []
    assigned = {}
    seen = set()
    for row in rows:
        key = row["id"]
        if not key or key in seen or None in row or not all(row.values()):
            errors.append(f"{key}: duplicate, incomplete or malformed workflow")
            continue
        seen.add(key)
        if row["platform"] not in PLATFORMS or row["status"] not in STATES:
            errors.append(f"{key}: unknown platform or evidence state")
        if row["default"] not in ("on", "opt-in"):
            errors.append(f"{key}: missing availability policy")
        if not (ROOT / row["evidence"]).is_file():
            errors.append(f"{key}: missing evidence {row['evidence']}")
        for field in row["surface"].split():
            if field == "-":
                continue
            if field in assigned:
                errors.append(f"{key}: {field} already belongs to {assigned[field]}")
            assigned[field] = key
    required = {surface(kind, item) for kind, values in legacy.items() for item in values}
    for missing in sorted(required.difference(assigned)):
        errors.append(f"Unassigned baseline surface {missing}")
    for extra in sorted(set(assigned).difference(required)):
        errors.append(f"Unknown baseline surface {extra}")
    return errors


def quoted(files):
    result = set()
    for path in files:
        if path.name.startswith("test") or path.name.endswith((".test.ts", ".test.tsx")):
            continue
        body = path.read_text().split("#[cfg(test)]\nmod tests {", 1)[0]
        result.update(re.findall(r'"([\w.-]+)"', body))
    return result


def native_keys():
    text = (ROOT / "crates/saturn-rune/src/commands.rs").read_text()
    pairs = re.findall(r'^\s*\("([^"]+)",\s*"[^"]+",\s*"[^"]+",\s*"([^"]*)",', text, re.M)
    if len(dict(pairs)) != len(pairs):
        raise ValueError("Duplicate public native command ID")
    return dict(pairs)


def packages(root=ROOT / "packages/rune"):
    """Read the same host selection as saturn-distribution's build script."""
    distribution = tomllib.loads((root / "distribution.toml").read_text())
    result = {}
    for host in ("daemon", "desktop"):
        ids = distribution[host]
        if len(set(ids)) != len(ids):
            raise ValueError(f"Duplicate package in {host} distribution")
        for name in ids:
            if not re.fullmatch(r"[a-zA-Z0-9._-]+", name) or ".." in name:
                raise ValueError(f"Invalid distribution package ID {name!r}")
            directory = root / name
            manifest = tomllib.loads((directory / "plugin.toml").read_text())
            if manifest["id"] != name:
                raise ValueError(f"Unexpected manifest ID in {name}")
            entry = manifest.get("entry", {})
            for file in entry.values():
                path = directory / file
                if not path.resolve().is_relative_to(root.resolve()) or not path.is_file():
                    raise ValueError(f"Invalid package entry point for {name}: {file}")
            package = result.setdefault(name, {"hosts": [], "entry": entry, "tools": {}})
            package["hosts"].append(host)
            if host == "daemon" and (hook := entry.get("mcp")):
                source = (directory / hook).read_text()
                package["tools"] = dict(re.findall(r'mcp::bind\(\s*"([^"]+)",\s*"([^"]+)"', source))
    return result


def audit(rows, baseline):
    previous = baseline["main"]
    current = snapshot(Source())
    errors = check_matrix(rows, previous)
    if baseline["visualReference"] != MAIN or baseline["earlierReference"] != EARLIER:
        errors.append("Unexpected baseline commit")
    # MCP declarations moved into the distributed Rune packages. CLI usage
    # strings can grow optional flags without changing their command IDs.
    for category, values in compare(current, previous).items():
        if category not in ("mcp", "cliUsage"):
            errors.append(f"Shipping {category} lost or changed {values}")
    bindings = packages()
    tools = {name for package in bindings.values() for name in package["tools"]}
    for name in sorted(set(previous["mcp"]) - tools):
        errors.append(f"Missing distributed MCP tool {name}")
    keys = native_keys()
    for name, value in previous["actions"].items():
        if keys.get(name) != value:
            errors.append(f"Native shortcut {name} has {keys.get(name)!r}, expected {value!r}")
    methods = set(previous["methods"])
    daemon = quoted((ROOT / "crates/saturn-daemon/src").rglob("*.rs"))
    for name in sorted(methods - daemon):
        errors.append(f"Baseline RPC {name} absent from daemon sources")
    changes = compare(previous, current)
    for category in ("cliUsage", "mcp"):
        changes.pop(category, None)
    if changes.get("methods") or changes.get("events") or any(changes.get(key) for key in ("desktop", "mobile", "settings")):
        errors.append("Add new shipping entry points to the feature inventory before retiring any client")
    sdk = quoted((ROOT / "crates/saturn-client/src").rglob("*.rs"))
    gaps = {}
    for platform, legacy_source, native_source in (
        ("desktop", "packages/desktop/src", "prototypes/rune/src"),
        ("mobile", "packages/mobile", "clients/mobile/src"),
    ):
        old = ROOT / legacy_source
        if platform == "mobile":
            legacy_files = [f for directory in ("src", "app") for f in (old / directory).rglob("*.ts*")]
        else:
            legacy_files = old.rglob("*.ts*")
        referenced = quoted(legacy_files)
        native = sdk | quoted((ROOT / native_source).rglob("*.rs"))
        if platform == "desktop":
            native |= quoted(
                ROOT / "packages/rune" / name / file
                for name, manifest in bindings.items()
                for file in manifest["entry"].values()
            )
        gaps[platform] = {
            category: sorted((set(previous[category]) & referenced) - native)
            for category in ("methods", "events")
        }
    return {
        "reference": MAIN,
        "workflows": len(rows),
        "owners": ownership(previous, rows),
        "status": {p: dict(Counter(r["status"] for r in rows if r["platform"] == p)) for p in PLATFORMS},
        "baseline": {k: len(v) for k, v in previous.items()},
        "packages": bindings,
        "additionalSurfaces": changes,
        "nativeActionAdditions": sorted(set(keys) - previous["actions"].keys()),
        "nativeLiteralGapsForReview": gaps,
        "errors": errors,
    }


def retirement(rows, platform):
    relevant = [row for row in rows if platform in ("all", row["platform"])]
    if not relevant:
        return [f"No inventory for {platform}"]
    return [f"{r['id']} ({r['status']}) — {r['remaining']}" for r in relevant if r["status"] != "verified"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="print the complete comparison")
    parser.add_argument("--require-complete", choices=(*PLATFORMS, "all"), help="reject retirement with open workflows")
    args = parser.parse_args()
    rows = workflows()
    result = audit(rows, json.loads(BASELINE.read_text()))
    if args.require_complete:
        result["errors"].extend(retirement(rows, args.require_complete))
    if args.json:
        print(json.dumps(result, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(f"Checked {len(rows)} workflows against {MAIN[:7]} and {EARLIER[:7]}")
        for platform, statuses in result["status"].items():
            print(f"{platform}: " + ", ".join(f"{n} {name}" for name, n in sorted(statuses.items())))
        for text in result["errors"]:
            print(text, file=sys.stderr)
    return int(bool(result["errors"]))


if __name__ == "__main__":
    sys.exit(main())
