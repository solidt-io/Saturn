#!/usr/bin/env python3
"""Exercise real Rune UI packages, live edits and preview recovery in a private sample."""
import argparse
from pathlib import Path
import tempfile

from native import Window
from workspace import ROOT, OUT, click, elements, replace, wait_for


def bar_text(win, key):
    return [el["text"] for el in win.inspect()["tree"]["elements"]
            if f"/extension-bar-{key}/" in el["path"] and el.get("text")]


def exercise(binary, out):
    out.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="saturn-plugins-") as tmp:
        root = Path(tmp)
        config = root / "config"
        config.mkdir()
        script = config / "ui.rn"
        default = (ROOT / "ui.rn").read_text()
        replace(script, default)
        args = ["--sample", "--ui", script, "--inspect-socket", root / "rune.sock"]
        with Window(binary, root, args, 1500, 1000) as win:
            wait_for(win, lambda e: "rail-settings" in e, "native sidebar")
            click(win, "rail-settings")
            click(win, "settings-plugins")
            tree = wait_for(win, lambda e: "extension-toggle-session-status" in e, "built-in plugin")
            background = tree["saturn"]["fill"]
            assert "plugin-empty" in tree and "settings-source" not in tree
            win.snap(out / "plugins.png")

            click(win, "extension-source-session-status")
            source = wait_for(win, lambda e: "extension-code" in e, "source of a bundled package")
            assert "extension-save" not in source
            assert "extension-preview-output" in source and "script-button-1" not in source
            assert not bar_text(win, "session-status")
            win.snap(out / "plugin-source.png")
            click(win, "settings-layout")
            click(win, "settings-plugins")
            assert "plugin-filter" in elements(win)
            click(win, "extension-source-session-status")
            click(win, "extension-fork")
            assert "extension-id" in elements(win)
            click(win, "extension-back")
            click(win, "extension-toggle-session-status")
            wait_for(win, lambda e: "extension-bar-session-status" in e, "status bar")
            assert "sample" in bar_text(win, "session-status")
            click(win, "plugin-theme-nord")
            wait_for(win, lambda e: e["saturn"]["fill"] != background, "native theme preview")
            assert not (config / "config.toml").exists()
            click(win, "settings-close")
            win.snap(out / "plugin-status.png")
            click(win, "script-button-1")
            wait_for(win, lambda e: "plugin-filter" in e, "return from the status bar")
            click(win, "theme-default")
            click(win, "extension-toggle-session-status")
            wait_for(win, lambda e: "extension-bar-session-status" not in e
                     and e["saturn"]["fill"] == background, "disabling a bar and a theme")
            print("Verified the bundled package, live fields, its navigation button and theme reset.")

            click(win, "plugin-layout")
            win.snap(out / "layout.png")
            click(win, "script-right")
            win.key("ctrl+z")
            wait_for(win, lambda e: "script-dirty" not in e, "undoing a preset selection")
            click(win, "script-right")
            click(win, "script-disk")
            wait_for(win, lambda e: "script-dirty" not in e, "reloading the layout editor")
            win.key("ctrl+z")
            wait_for(win, lambda e: "script-dirty" in e, "recovering a reloaded layout draft")
            click(win, "script-preview")
            win.snap(out / "layout-preview.png")
            click(win, "script-restore")
            wait_for(win, lambda e: e["rail-slot"]["rect"][0] == 0 and "script-restore" not in e,
                     "restore from the action bar")
            assert script.read_text() == default
            print("Verified undo, layout preview and recovery without changing ui.rn.")

            folder = config / "extensions/local-tools"
            folder.mkdir(parents=True)
            manifest = folder / "plugin.toml"
            manifest.write_text('name = "Local tools"\nversion = "1.0"\napi = 1\nslot = "toolbar"\n')
            source = folder / "ui.rn"
            code = 'pub fn layout() { ui::row([ui::text("First edit"), ui::value("project")]) }'
            replace(source, code)
            click(win, "rail-settings")
            click(win, "settings-plugins")
            key = "extension-toggle-local-tools"
            click(win, key)
            assert "extension-permission" in elements(win) and not bar_text(win, "local-tools")
            click(win, "extension-cancel")
            assert not bar_text(win, "local-tools")
            click(win, key)
            click(win, "extension-allow")
            wait_for(win, lambda e: "First edit" in bar_text(win, "local-tools"), "local bar")
            assert not (root / "state/rune/desktop-extensions.toml").exists()
            replace(source, "pub fn layout() {")
            wait_for(win, lambda e: any("ui.rn" in el.get("text", "") and "/extension-local-tools/" in el["path"]
                                        for el in win.inspect()["tree"]["elements"]), "extension diagnostics")
            assert "First edit" in bar_text(win, "local-tools")
            replace(source, code.replace("First edit", "Second edit"))
            wait_for(win, lambda e: "Second edit" in bar_text(win, "local-tools"), "edited bar")
            win.snap(out / "plugins-local.png")
            replace(manifest, manifest.read_text().replace("1.0", "2.0"))
            wait_for(win, lambda e: "extension-bar-local-tools" not in e, "version needs new approval")
            click(win, "plugin-refresh")
            assert "extension-forget-local-tools" in elements(win)
            click(win, "extension-forget-local-tools")
            assert "extension-forget-local-tools" not in elements(win)
            print("Verified local consent, failure recovery, hot reload and version-specific activation.")

            click(win, "extension-new")
            win.x("type", "--delay", "30", "my-tools")
            created = config / "extensions/my-tools"
            assert not created.exists()
            win.wait(0.15)
            win.snap(out / "plugin-new.png")
            click(win, "extension-save")
            wait_for(win, lambda e: "extension-toggle-my-tools" in e, "creating a disabled package")
            assert not bar_text(win, "my-tools")
            assert (created / "plugin.toml").is_file()
            local_script = created / "ui.rn"
            assert 'ui::button("Search"' in local_script.read_text()
            click(win, "notice")
            click(win, "extension-source-my-tools")
            assert "extension-preview-output" not in elements(win)
            click(win, "extension-preview")
            wait_for(win, lambda e: "extension-preview-output" in e, "one-shot preview")
            assert not bar_text(win, "my-tools") and "script-button-1" not in elements(win)
            click(win, "extension-code")
            win.key("ctrl+Home")
            win.x("type", "--delay", "25", "oops ")
            wait_for(win, lambda e: "extension-stale" in e, "marking a stale preview")
            click(win, "extension-preview")
            wait_for(win, lambda e: "extension-preview-error" in e, "invalid draft diagnostics")
            assert not local_script.read_text().startswith("oops")
            click(win, "extension-code")
            win.key("ctrl+Home", "Delete", "Delete", "Delete", "Delete", "Delete")
            click(win, "extension-preview")
            wait_for(win, lambda e: "extension-preview-output" in e and
                     "extension-preview-error" not in e, "valid preview after correction")
            assert not bar_text(win, "my-tools")
            win.snap(out / "plugin-editor.png")
            click(win, "extension-code")
            win.key("ctrl+Home")
            win.x("type", "--delay", "25", "// custom")
            win.key("Return", "ctrl+s")
            assert local_script.read_text().startswith("// custom\n")
            click(win, "notice")
            replace(local_script, code)
            win.x("type", "--delay", "25", "// do not overwrite")
            click(win, "extension-save")
            assert local_script.read_text() == code
            click(win, "settings-layout")
            click(win, "settings-plugins")
            assert "extension-code" in elements(win)
            click(win, "extension-reload")
            click(win, "extension-keep")
            click(win, "extension-reload")
            local_script.unlink()
            click(win, "extension-discard")
            assert "extension-code" in elements(win) and not local_script.exists()
            replace(local_script, code)
            click(win, "extension-reload")
            click(win, "extension-discard")
            assert local_script.read_text() == code
            click(win, "extension-code")
            win.key("ctrl+Home")
            win.x("type", "--delay", "25", "// updated")
            win.key("Return", "ctrl+s")
            assert local_script.read_text() == "// updated\n" + code
            click(win, "notice")
            win.x("type", "--delay", "25", "// discard me")
            click(win, "extension-back")
            wait_for(win, lambda e: "extension-discard" in e, "unsaved edits after conflicting save")
            click(win, "extension-discard")
            assert "extension-code" not in elements(win)
            print("Verified package creation, editing, concurrent edits, explicit reload and unsaved draft recovery.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--out", type=Path, default=OUT)
    options = parser.parse_args()
    exercise(options.binary, options.out)
