import { expect, test } from "bun:test";
import { neighbor, restore, removePane, swap } from "../src/paneLayout.ts";
test("layout recovery keeps the primary session reachable", () => {
  expect(restore({ panes: ["editor", "editor", null, "?"], active: "gone", ratio: 999, mode: "bad" })).toEqual({
    panes: ["main", "editor"],
    active: "main",
    ratio: 80,
    mode: "columns",
    zoom: false,
  });
  expect(restore({ panes: [] }).panes).toEqual(["main"]);
});
test("navigation respects grid edges and moving keeps focus with the pane", () => {
  const l = restore({ mode: "grid", panes: ["main", "editor", "shell"], active: "editor" });
  expect(neighbor(l, "Right")).toBe("editor");
  expect(neighbor(l, "Down")).toBe("shell");
  expect(neighbor({ ...l, active: "shell" }, "Down")).toBe("shell");
  const moved = swap(l, "editor", neighbor(l, "Left"));
  expect(moved.panes).toEqual(["editor", "main", "shell"]);
  expect(neighbor(moved, "Down")).toBe("shell");
  expect(removePane(moved, "editor").active).toBe("main");
  expect(removePane(moved, "main")).toEqual(moved);
});
test("restores plugin panes with distinct owners and rejects malformed keys", () => {
  const key = "plugin:one/notes";
  const l = restore({ panes: [key, "plugin:two/notes", key, "plugin:/", "plugin:one/../../x"], active: key });
  expect(l.panes).toEqual(["main", key, "plugin:two/notes"]);
  expect(l.active).toBe(key);
  expect(removePane(l, key).panes).toEqual(["main", "plugin:two/notes"]);
});

test("hidden tabs are distinct from visible panes and can never include main", () => {
  const layout = restore({ panes: ["main", "chat1"], hidden: ["main", "editor", "chat1", "chat2", "chat2", "bad/key"] });
  expect(layout.hidden).toEqual(["chat2"]);
});

import {placePane,windowLayout,windows} from "../src/paneLayout.ts";
test("separate windows retain their own splits after reload and closing a pane", () => {
  let l = placePane(restore(null),"editor","columns");
  l = placePane(l,"shell");
  l = placePane(l,"review","rows");
  l = restore(JSON.parse(JSON.stringify(l)));
  expect(windows(l).map(g=>g.panes)).toEqual([["main","editor"],["shell","review"]]);
  expect(windowLayout(l).mode).toBe("rows");
  expect(windowLayout({...l,active:"main"}).mode).toBe("columns");
  expect(removePane(l,"review").active).toBe("shell");
  expect(windowLayout(removePane(l,"review")).panes).toEqual(["shell"]);
});
