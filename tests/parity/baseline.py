#!/usr/bin/env python3
"""Read the two immutable migration baselines without executing either client."""
from __future__ import annotations

import argparse
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BASELINE = Path(__file__).with_name("baseline.json")
MAIN = "a07fc7fc23ba6443ad72375b64939f5ddfc3a849"
EARLIER = "c254a5352436d992929c6f2488347413e0f0430b"


class Source:
    def __init__(self, revision=None):
        self.revision = revision
        if revision is not None:
            self.files = set(self.git("ls-tree", "-r", "--name-only", revision).splitlines())

    @staticmethod
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=ROOT, text=True)

    def read(self, relative):
        if self.revision is None:
            file = ROOT / relative
            return file.read_text() if file.is_file() else ""
        if relative not in self.files:
            return ""
        return self.git("show", f"{self.revision}:{relative}")

    def under(self, directory, suffix):
        if self.revision is None:
            return sorted(str(p.relative_to(ROOT)) for p in (ROOT / directory).rglob(f"*{suffix}")
                          if p.is_file() and not {"node_modules", "dist", "target"}.intersection(p.parts))
        return sorted(p for p in self.files if p.startswith(directory + "/") and p.endswith(suffix))


def section(text, marker, end="\n}"):
    if marker not in text:
        return ""
    return text.split(marker, 1)[1].split(end, 1)[0]


def fields(text, name):
    return sorted(re.findall(
        r'^  "?([\w.-]+)"?\s*:', section(text, f"export interface {name} {{"), re.MULTILINE
    ))


def keymap(source):
    text = source.read("packages/desktop/src/keys.ts")
    actions = section(text, "export const ACTIONS:", "\n];")
    if quick := re.search(r'const QUICK\s*=\s*"([^"]+)"', text):
        actions = actions.replace("id: QUICK", f'id: "{quick[1]}"')
    bindings = {}
    for item in re.split(r'\bid:\s*"', actions)[1:]:
        action = item.split('"')[0]
        if action == "thread.jump.":
            count = int(re.search(r'length:\s*(\d+)', actions)[1])
            assert 'keys:"Ctrl+"+(i+1)' in item
            bindings.update({f"thread.jump.{i}": f"Ctrl+{i}" for i in range(1, count + 1)})
        elif action == "pane.":
            assert 'keys:"Ctrl+Alt+"+(move?"Shift+":"")+"Arrow"+dir' in item
            for direction in ("Left", "Right", "Up", "Down"):
                bindings[f"pane.focus{direction}"] = f"Ctrl+Alt+Arrow{direction}"
                bindings[f"pane.move{direction}"] = f"Ctrl+Alt+Shift+Arrow{direction}"
        else:
            match = re.search(r'\bkeys:\s*"([^"]*)"', item)
            if not match or action in bindings:
                raise ValueError(f"Unrecognized or duplicate shortcut {action!r}")
            bindings[action] = match[1]
    fixed = section(text, "export const FIXED:", "\n];")
    windows = source.read("packages/desktop/src/windowKeys.ts")
    plain = section(windows, "const PLAIN:")
    plain_keys = {
        key.strip('"'): action + (" " + amount if amount else "")
        for key, action, amount in re.findall(
            r'^  (".+?"|\w+): \{ do: "([^"]+)"(?:, step: (-?\d+))? \}', plain, re.M
        )
    }
    maps = re.findall(r'^const (?:LETTERS|ARROWS) = \{([^}]+)\}', windows, re.M)
    for key, direction in re.findall(r'(\w+): "(Left|Right|Up|Down)"', " ".join(maps)):
        plain_keys[key] = "focus " + direction
        plain_keys["Shift+" + key] = "move " + direction
    if "Digit|Numpad" in windows:
        plain_keys["1…9"] = "pane by index"
    prefix = section(source.read("packages/desktop/src/windowMode.ts"), "if (prefix) {", "const c = windowCommand")
    return {
        "actions": bindings,
        "fixed": dict(re.findall(r'label:\s*"([^"]+)",\s*keys:\s*"([^"]+)"', fixed)),
        "views": sorted(re.findall(r'id:\s*"([^"]+)"', section(text, "export const VIEWS:", "\n];"))),
        "customActions": sorted(re.findall(r'id:\s*"([^"]+)"', section(text, "export const CUSTOM_ACTIONS:", "\n];"))),
        "windowKeys": plain_keys,
        "sessionPrefix": sorted(set(re.findall(r'key === "(.)"', prefix)) | ({"1…9", "Shift+n"} if "[1-9]" in prefix else set())),
    }


def snapshot(source):
    api = source.read("packages/protocol/src/index.ts")
    extensions = source.read("packages/desktop/src/plugins.ts")
    settings = source.read("packages/desktop/src/components/SettingsView.tsx")
    config = source.read("crates/saturn-base/src/config.rs")
    mcp = source.read("crates/saturn-cli/src/mcp.rs").split("#[cfg(test)]", 1)[0]
    cli = source.read("crates/saturn-cli/src/cli.rs")
    config_fields = []
    for name, body in re.findall(r"pub struct (\w+) \{(.*?)\n\}", config, re.S):
        config_fields += [f"{name}.{key}" for key in re.findall(r"^\s*pub (\w+):", body, re.M)]
    return {
        **keymap(source),
        "methods": fields(api, "Methods"),
        "events": fields(api, "Events"),
        "cli": sorted(set(re.findall(r"^  saturn ([a-z0-9-]+)\b", cli, re.M))),
        "cliUsage": sorted(set(re.findall(r"^  saturn (.+?)(?:\s{2,}.*)?$", cli, re.M))),
        "mcp": sorted(set(re.findall(r'(?:\bname:\s*|\btool\(\s*)"([a-z0-9_]+)"', mcp))),
        "settings": sorted(re.findall(r'id:\s*"([^"]+)"', section(settings, "const PANES:", "\n];"))),
        "config": sorted(config_fields),
        "pluginApi": sorted(re.findall(
            r'^  (?:readonly )?(\w+)[<:(]', section(extensions, "export interface SaturnApi {"), re.M
        )),
        "pluginLayout": dict(re.findall(r'^\s*(\w+)\?:\s*([^;]+);', section(extensions, "export interface Layout {"), re.M)),
        "pluginSlots": sorted(re.findall(r'"([^"]+)"', section(extensions, "export type SlotName =", ";"))),
        "themes": source.under("crates/saturn-tools/plugins", "plugin.toml"),
        "mobile": [p.removeprefix("packages/mobile/app/").removesuffix(".tsx")
                   for p in source.under("packages/mobile/app", ".tsx") if not p.endswith("_layout.tsx")],
        "desktop": [p.removeprefix("packages/desktop/src/components/").removesuffix(".tsx")
                    for p in source.under("packages/desktop/src/components", ".tsx")],
        "protocolHelpers": [p.removeprefix("packages/protocol/src/") for p in source.under("packages/protocol/src", ".ts")],
        "platformHosts": sorted(source.under("crates/saturn-desktop/src", ".rs") +
                                 source.under("packages/mobile/modules/saturn-push/android/src", ".kt")),
        "delivery": sorted(source.under(".github/workflows", ".yml") +
                           source.under("packaging/desktop", ".cjs") + source.under("scripts", ".sh")),
        "testEntrypoints": sorted(source.under("tests", ".ts") + source.under("tests", ".mjs") +
                                  source.under("packages/desktop/e2e", ".ts") + source.under("packages/protocol/test", ".ts")),
    }


def compare(actual, prior):
    diff = {}
    for group, before in prior.items():
        current = actual[group]
        if isinstance(current, dict):
            changes = {key: value for key, value in before.items() if current.get(key) != value}
        else:
            changes = sorted(set(before) - set(current))
        if changes:
            diff[group] = changes
    return diff


def generate():
    before, main = snapshot(Source(EARLIER)), snapshot(Source(MAIN))
    return {
        "visualReference": MAIN,
        "earlierReference": EARLIER,
        "main": main,
        "earlierOnlyOrDifferent": compare(main, before),
        "mainOnlyOrDifferent": compare(before, main),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="regenerate from both full Git commits")
    args = parser.parse_args()
    rendered = json.dumps(generate(), indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    if args.write:
        BASELINE.write_text(rendered)
    elif rendered != BASELINE.read_text():
        raise SystemExit("Baseline fixtures differ from their source revisions")
    else:
        print("Both Saturn baseline commits match the frozen fixtures.")
