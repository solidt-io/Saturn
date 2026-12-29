#!/usr/bin/env python3
"""Exercise the native editor against one disposable local daemon and database.

Use --clangd to include a real language server over stdio. The test only uses
its private checkout, X display, SQLite database and Saturn home.
"""
import argparse
from pathlib import Path
import shutil
import sqlite3
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, click, elements, replace, wait_for


SCRIPT = """pub fn setup() { editor::text_object("p", prefix); }
pub fn prefix(ctx) { editor::range(0, 6) }
"""
SQL = "SELECT * FROM items;\nSELECT 2;\n"
UNSAVED = "SELECT id, title AS project FROM items;"
C_SOURCE = "int sum(int a,int b){return a+b;}\nint main(void){return sum(1,2);}"
SLOW = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n) SELECT max(i) FROM n;"


def area(win, control="editor-code"):
    return next(e for e in win.inspect()["tree"]["elements"]
                if f"/{control}/" in e["path"] and e.get("key") == "input")


def text(win, container):
    return [e["text"] for e in win.inspect()["tree"]["elements"]
            if f"/{container}/" in e["path"] and "text" in e]


def type_text(win, value):
    win.x("type", "--delay", "18", "--", value)
    win.wait(0.2)


def command(win, name):
    win.key("colon")
    type_text(win, name)
    win.key("Return")


def open_checkout(win, key):
    wait_for(win, lambda e: key in e, "session from saturnd")
    click(win, key)
    wait_for(win, lambda e: "editor-file-query.sql" in e, "file list")
    click(win, "editor-file-query.sql")
    wait_for(win, lambda e: "editor-code" in e, "opening a real SQL file")


def objects(win, script):
    win.key("v", "i", "s")
    eventually(lambda: area(win)["selection"] == [0, 20], "SQL statement")
    win.key("y", "d", "i", "s")
    eventually(lambda: area(win)["text"] == "\nSELECT 2;\n", "delete one statement")
    win.key("u", "g", "g", "v", "i", "p")
    eventually(lambda: area(win)["selection"] == [0, 6], "personal text object")
    win.key("Escape")
    replace(script, SCRIPT.replace("0, 6", "7, 8"))
    win.wait(0.6)
    win.key("v", "i", "p")
    eventually(lambda: area(win)["selection"] == [7, 8], "live object replacement")
    win.key("Escape")
    replace(script, "pub fn setup(")
    wait_for(win, lambda e: "editor-script-diagnostic" in e, "editor.rn diagnostic")
    win.key("v", "i", "p")
    assert area(win)["selection"] == [7, 8]
    win.key("Escape")
    replace(script, SCRIPT)
    wait_for(win, lambda e: "editor-script-diagnostic" not in e, "repairing editor.rn")
    print("Verified operator composition, reload, error recovery and selection.")


def public_commands(win, script, layout):
    original = layout.read_text()
    action = "editor.command.demo.mark"
    tool = "tool-" + action
    title = "Insert SQL marker"
    marker = "-- mark\n"
    replace(script, SCRIPT.replace(
        "pub fn setup() {",
        'pub fn setup() {\n'
        '    editor::command("demo.mark", "Insert SQL marker", mark);\n'
        '    editor::map("normal", "<leader>zx", "demo.mark");\n'
        '    editor::map("normal", "<leader>sq", "demo.mark");\n'
        '    editor::map("normal", "Qx", "demo.mark");\n'
        '    editor::map("normal", "Zw", "sql.run");\n'
    ) + 'pub fn mark(ctx) { editor::edit([(0, 0, "-- mark\\n")]) }\n')
    replace(layout, original.replace(
        "pub fn layout() {",
        'pub fn layout() {\n'
        f'    ui::tool("pencil", "{title}", "{action}");\n'
        f'    ui::bind("mod+shift+y", "{action}");\n'))
    wait_for(win, lambda e: tool in e, "a live ui.rn button")
    win.wait(0.35)
    assert "editor-script-diagnostic" not in elements(win)

    def verify(surface):
        eventually(lambda: area(win)["text"] == marker + SQL, "Rune command from " + surface)
        win.key("u")
        eventually(lambda: area(win)["text"] == SQL, "undo from " + surface)

    click(win, tool)
    verify("toolbar")
    click(win, "editor-path")
    win.key("ctrl+shift+y")
    win.wait(0.25)
    assert area(win)["text"] == SQL
    click(win, "editor-code")
    win.key("ctrl+shift+y")
    verify("keyboard")
    win.key("alt+space", "m")
    wait_for(win, lambda e: "keys-continuations" in e, "init.rn editor-aware leader")
    assert title in text(win, "keys-continuations")
    win.key("k")
    verify("init.rn mapping")
    win.key("ctrl+shift+p")
    wait_for(win, lambda e: "palette-search" in e, "global command palette")
    type_text(win, title)
    eventually(lambda: title in text(win, "palette-choice-0"), "registered Rune label")
    win.key("Return")
    verify("palette")
    win.key("space", "z")
    wait_for(win, lambda e: "editor-mapping-0" in e, "custom leader guide")
    click(win, "editor-mapping-0")
    verify("leader guide")
    win.key("space", "s", "q")
    verify("extended search group")
    win.key("shift+q", "Escape")
    assert "editor-guide" not in elements(win)
    win.key("shift+q", "x")
    verify("multi-key mapping")

    # The personal script binds an existing approved command. A macro can
    # repeat a text edit, but it may never request a connection or run SQL.
    win.key("q", "f", "shift+z", "w")
    wait_for(win, lambda e: "editor-db-connect" in e, "package command mapping")
    click(win, "editor-db-hide")
    click(win, "editor-code")
    win.key("q", "shift+2", "f")
    eventually(lambda: any("macro cannot run" in e.get("text", "")
                            for e in win.inspect()["tree"]["elements"]), "declined SQL replay")
    assert "editor-db-connect" not in elements(win)
    click(win, "editor-error")
    replace(script, SCRIPT)
    win.wait(0.55)
    click(win, tool)
    win.wait(0.25)
    assert area(win)["text"] == SQL
    wait_for(win, lambda e: "unavailable" in e.get("notice", {}).get("label", ""),
             "safe stale command feedback")
    click(win, "notice")
    win.key("ctrl+shift+p")
    wait_for(win, lambda e: "palette-search" in e, "palette after command removal")
    type_text(win, title)
    assert title not in text(win, "palette-results")
    win.key("Escape")
    replace(layout, original)
    wait_for(win, lambda e: tool not in e, "restored layout")
    click(win, "editor-code")
    print("Verified live Rune toolbar, shortcut scope, palette, leader chords and safe replay.")


def plugin(win, package, output):
    def press(key):
        tree = wait_for(win, lambda e: key in e and not e[key].get("inert"), key)
        _, y, _, h = tree[key]["rect"]
        if y + h/2 > win.height - 20:
            win.x("mousemove", 960, 860, "click", "--repeat",
                  max(2, round((y + h - win.height + 110) / 55)), "5")
            win.wait(0.35)
        click(win, key)

    def packages():
        for key in ["rail-settings", "settings-plugins", "package-tab-local"]:
            press(key)

    def back():
        press("settings-close")
        press("editor-code")
        win.key("g", "g", "0")

    label = "Insert EXPLAIN QUERY PLAN"
    source = package / "editor.rn"
    code = source.read_text()
    packages()
    press("local-query-tools-info")
    press("local-query-tools-develop")
    press("local-cancel")
    assert "local-query-tools-disable" not in elements(win)
    press("local-query-tools-develop")
    press("local-confirm")
    wait_for(win, lambda e: "local-query-tools-disable" in e, "local editor activation")
    back()
    # Invoke from the package's own toolbar with a different cursor per view.
    # The second statement belongs to the linked view and only that view.
    win.key("ctrl+backslash")
    press("editor-linked")
    win.key("g", "g", "j", "0")
    tree = wait_for(win, lambda e: any(v.get("label") == "Explain statement" for v in e.values()),
                    "button registered by a local editor package")
    button = next(k for k, e in tree.items() if e.get("label") == "Explain statement")
    press(button)
    second = SQL.replace("SELECT 2", "EXPLAIN QUERY PLAN SELECT 2")
    eventually(lambda: area(win)["text"] == second, "package button targets the active linked view")
    assert area(win, "editor-linked")["text"] == second
    win.key("u", "ctrl+backslash")
    wait_for(win, lambda e: "editor-linked" not in e, "focus after package command")
    assert area(win)["text"] == SQL
    press("editor-code")
    win.key("g", "g", "0", "space", "s")
    eventually(lambda: label in text(win, "editor-guide"), "package command label")
    if output:
        win.snap(output / "editor-query-tools.png")
    win.key("e")
    expected = "EXPLAIN QUERY PLAN " + SQL
    eventually(lambda: area(win)["text"] == expected, "package edit")
    win.key("u", "space", "s", "q")
    wait_for(win, lambda e: "editor-db-connect" in e, "dependent command bound by a package")
    press("editor-db-hide")
    press("editor-code")
    win.key("g", "g", "0", "space", "s")
    replace(source, code.replace("EXPLAIN QUERY PLAN", "EXPLAIN"))
    eventually(lambda: "Insert EXPLAIN" in text(win, "editor-guide"), "live package update")
    win.key("e")
    eventually(lambda: area(win)["text"] == "EXPLAIN " + SQL, "new package code")
    replace(source, code)
    # Disable with an unsaved change. The text must survive, its provider
    # should leave the guide, and native undo should still restore the file.
    packages()
    press("local-query-tools-disable")
    wait_for(win, lambda e: "local-query-tools-enable" in e, "editor opt-out")
    back()
    assert area(win)["text"] == "EXPLAIN " + SQL
    assert not any(e.get("label") == "Explain statement" for e in elements(win).values())
    win.key("space", "s")
    assert not any("EXPLAIN" in title for title in text(win, "editor-guide"))
    win.key("Escape", "u")
    eventually(lambda: area(win)["text"] == SQL, "undo edit after package removal")
    print("Verified local package approval, dependency, live edits and opt-out without data loss.")


def database(win, db, layout, output):
    # Conventional input and an unsaved query use the same TextEdit.
    click(win, "editor-key-profile")
    win.key("ctrl+a")
    type_text(win, UNSAVED)
    assert area(win)["text"] == UNSAVED
    win.key("ctrl+Return")
    wait_for(win, lambda e: "editor-db-connect" in e, "read-only connection prompt")
    click(win, "editor-db-path")
    type_text(win, str(db))
    click(win, "editor-db-connect")
    wait_for(win, lambda e: "editor-relation-0" in e, "schema discovery")
    assert "editor-sql-grid" not in elements(win)
    click(win, "editor-relation-0")
    assert "title" in text(win, "editor-schema")
    click(win, "editor-run-query")
    wait_for(win, lambda e: "editor-sql-rows" in e, "read-only toolbar query")
    assert "development.db" in text(win,"editor-db-name")
    assert "project" in text(win, "editor-sql-grid")
    assert "Saturn" in text(win, "editor-sql-rows")
    assert len(text(win, "editor-sql-rows")) < 250
    if output:
        win.snap(output / "editor-sql.png")
    with sqlite3.connect(db) as connection:
        connection.execute("UPDATE items SET title='New value' WHERE id=1")
    original = layout.read_text()
    replace(layout, (ROOT / "examples/right.rn").read_text())
    wait_for(win, lambda e: e["rail-slot"]["rect"][0] > 900, "layout swap")
    assert area(win)["text"] == UNSAVED
    assert "Saturn" in text(win, "editor-sql-rows")
    replace(layout, original)
    wait_for(win, lambda e: e["rail-slot"]["rect"][0] < 1, "original layout")
    click(win, "editor-code")
    win.key("ctrl+Return")
    eventually(lambda: "New value" in text(win, "editor-sql-rows"), "explicit query rerun")
    win.key("ctrl+a")
    type_text(win, SLOW)
    win.key("ctrl+Return")
    wait_for(win, lambda e: "editor-db-cancel" in e, "cancellable query")
    click(win, "editor-db-cancel")
    eventually(lambda: "Query cancelled" in text(win, "editor-database"), "SQL cancellation")
    click(win, "editor-code")
    win.key("ctrl+a")
    type_text(win, UNSAVED)
    win.key("ctrl+Return")
    eventually(lambda: "New value" in text(win, "editor-sql-rows"), "reusing the grant")
    click(win, "editor-db-revoke")
    assert "editor-database" not in elements(win)
    print("Verified connection consent, virtual rows, cancellation and no SQL replay on reload.")


def split(win):
    click(win, "editor-code")
    win.key("ctrl+backslash")
    wait_for(win, lambda e: "editor-linked" in e, "linked view")
    click(win, "editor-linked")
    win.key("ctrl+Home")
    type_text(win, "-- local")
    assert area(win, "editor-linked")["text"] == "-- local" + UNSAVED
    assert area(win)["text"] == "-- local" + UNSAVED
    win.key("ctrl+z")
    eventually(lambda: area(win)["text"] == UNSAVED, "undo from the second view")
    win.key("ctrl+backslash")
    wait_for(win, lambda e: "editor-linked" not in e, "closing linked view")
    click(win, "editor-key-profile")
    print("Verified linked views and shared undo.")


def language(win, clangd, output):
    click(win, "editor-file-test.c")
    wait_for(win, lambda e: e["editor-path"]["text"] == "test.c", "opening C source")
    win.wait(0.35)
    win.key("space", "l", "s")
    wait_for(win, lambda e: "editor-hit-1" in e, "Tree-sitter symbols")
    win.key("Escape")
    win.key("ctrl+period")
    tree = wait_for(win, lambda e: "editor-hit-0" in e, "buffer actions")
    assert tree["editor-hit-0"]["label"] == "Insert final newline"
    win.key("Return")
    wait_for(win, lambda e: "editor-apply-edits" in e, "action preview")
    click(win, "editor-apply-edits")
    eventually(lambda: area(win)["text"] == C_SOURCE + "\n", "buffer action")
    win.key("u", "g", "g", "0", "ctrl+space")
    wait_for(win, lambda e: "editor-hit-0" in e, "local completions")
    win.key("Return")
    eventually(lambda: area(win)["text"] != C_SOURCE, "completion insertion")
    win.key("u")
    assert area(win)["text"] == C_SOURCE
    if clangd:
        win.key("space", "l", "l")
        wait_for(win, lambda e: "editor-start-server" in e, "local server approval")
        click(win, "editor-start-server")
        wait_for(win, lambda e: e.get("editor-language-status", {}).get("text") == "clangd",
                 "clangd initialization")
        win.wait(0.35)
    win.key("0", "w", "shift+F12")
    tree = wait_for(win, lambda e: "editor-hit-1" in e, "references")
    if clangd:
        assert tree["editor-hit-1"]["label"] == "test.c:2:23"
    win.key("Escape", "F2")
    wait_for(win, lambda e: "editor-rename" in e, "rename input")
    win.key("ctrl+a")
    type_text(win, "add")
    win.key("Return")
    wait_for(win, lambda e: "editor-apply-edits" in e, "change preview")
    assert area(win)["text"] == C_SOURCE
    if output:
        win.snap(output / "editor-language.png")
    click(win, "editor-apply-edits")
    eventually(lambda: area(win)["text"] == C_SOURCE.replace("sum", "add"), "rename transaction")
    win.key("u")
    assert area(win)["text"] == C_SOURCE
    if clangd:
        click(win, "editor-language-status")
        wait_for(win, lambda e: "editor-language-status" not in e, "stopping clangd")
    print("Verified symbols, references, rename preview and undo", "with clangd" if clangd else "locally")


def external_changes(win, query):
    def warning(piece):
        wait_for(win, lambda e: piece in e.get("editor-disk-warning", {}).get("text", ""),
                 "external change warning " + piece)

    # A clean buffer auto-refreshes, but undo returns to the previous text.
    query.write_text("SELECT 'agent';\n")
    eventually(lambda: area(win)["text"] == query.read_text(), "clean file refresh")
    win.key("u")
    eventually(lambda: area(win)["text"] == UNSAVED, "undo clean refresh")
    external = "SELECT 'another change';\n"
    query.write_text(external)
    warning("changed on disk")
    assert area(win)["text"] == UNSAVED
    click(win, "editor-reload")
    wait_for(win, lambda e: "editor-keep-draft" in e, "disk comparison for a dirty buffer")
    click(win, "editor-keep-draft")
    assert area(win)["text"] == UNSAVED and query.read_text() == external

    query.chmod(0o444)
    warning("Read-only")
    win.key("ctrl+s")
    assert query.read_text() == external
    assert area(win)["text"] == UNSAVED
    query.unlink()
    warning("unavailable")
    win.key("ctrl+s")
    assert not query.exists()
    assert area(win)["text"] == UNSAVED

    # Restore the same disk revision explicitly. The blocked save must
    # never retry itself, even when the path is available and writable.
    query.write_text(external)
    wait_for(win, lambda e: "editor-disk-warning" not in e, "write access restored")
    assert query.read_text() == external
    win.key("ctrl+s")
    eventually(lambda: query.read_text() == UNSAVED, "manual save after permission changes")
    print("Verified external refresh, dirty comparison, deletion and read-only recovery.")


def run(home, binary, daemon, clangd, output):
    config = home / "config"
    (config / "rune").mkdir(parents=True)
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n[rune]\nenabled=true\n")
    (config / "init.rn").write_text(
        'pub fn setup() { saturn::opt("keys.leader", "Alt+Space");'
        ' saturn::map_for("editor", "<leader>mk", "editor.command.demo.mark"); }')
    layout = config / "ui.rn"
    replace(layout, (ROOT / "ui.rn").read_text())
    script = config / "rune/editor.rn"
    replace(script, SCRIPT)
    package = config / "extensions/query-tools"
    shutil.copytree(ROOT.parents[1] / "examples/rune/extensions/query-tools", package)
    project = home / "checkout"
    project.mkdir()
    (project / "test.c").write_text(C_SOURCE)
    query = project / "query.sql"
    query.write_text(SQL)
    db = home / "development.db"
    with sqlite3.connect(db) as conn:
        conn.executescript("CREATE TABLE items(id INTEGER PRIMARY KEY, title TEXT);"
                           "INSERT INTO items(title) VALUES('Saturn');")
        conn.executemany("INSERT INTO items(title) VALUES(?)",
                         [(f"Issue {n}",) for n in range(1200)])
    if output:
        output.mkdir(exist_ok=True, parents=True)
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_URL=url, SATURN_TOKEN=token)
        with connect(f"{url}/?token={token}") as ws:
            data = call(ws, "projects.add", paths=[str(project)], name="Editor")
            shell = call(ws, "sessions.create", projectId=data["id"], kind="shell", title="Workspace")
            key = "home-thread-" + shell["id"]
            args = ["--live", "--ui", layout, "--inspect-socket", home / "rune.sock"]
            with Window(binary, home, args, 1820, 1060, env) as win:
                open_checkout(win, key)
                objects(win, script)
                public_commands(win, script, layout)
                plugin(win, package, output)
                database(win, db, layout, output)
                split(win)
                language(win, clangd, output)
                assert query.read_text() == SQL
                eventually(lambda: any(UNSAVED in f.read_text() for f in
                           (home / "state/rune/editor-drafts").glob("*.draft")),
                           "a private recovery draft")
            query.write_text("SELECT 17;\n")
            (home / "rune.sock").unlink(missing_ok=True)
            with Window(binary, home, args, 1820, 1060, env) as win:
                open_checkout(win, key)
                wait_for(win, lambda e: "editor-recovery-restore" in e, "draft recovery")
                click(win, "editor-recovery-restore")
                assert area(win)["text"] == UNSAVED
                assert query.read_text() == "SELECT 17;\n"
                assert "editor-database" not in elements(win)
                command(win, "reload")
                wait_for(win, lambda e: "editor-confirm-reload" in e, "compare unsaved edits")
                click(win, "editor-confirm-reload")
                assert area(win)["text"] == "SELECT 17;\n"
                win.key("u")
                assert area(win)["text"] == UNSAVED
                win.key("ctrl+s")
                eventually(lambda: query.read_text() == UNSAVED, "explicit save")
                print("Verified unsaved recovery across restart, disk conflict, reload and undo.")
                external_changes(win, query)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=ROOT / "target/main-parity")
    parser.add_argument("--clangd", action="store_true")
    parser.add_argument("--no-snapshots", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-editor-") as root:
        run(Path(root), args.binary, args.daemon, args.clangd,
            None if args.no_snapshots else args.out)


if __name__ == "__main__":
    main()
