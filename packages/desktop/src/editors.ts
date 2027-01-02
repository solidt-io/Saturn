import type {ForgeItem,ForgeDetail} from "@saturn/protocol";
import {createSignal} from "solid-js";
import type {FilePathPosition} from "./t3/filePosition.ts";
export type ReviewTarget = {base?:string;comments?:ForgeDetail["comments"];id:string;item:ForgeItem;diff:string;head:string;dirty:boolean;file?:string;line?:number};
export const [reviewTarget,setReviewTarget]=createSignal<ReviewTarget>();
export const [editorTarget,setEditorTarget]=createSignal<(FilePathPosition & {id:string})>();
export function revealSource(id:string,target:FilePathPosition) {
  const root=st.active;
  if(!root || st.view!=="terminal" || (id!==root && ownerOf(id)!==root) ||
     st.sessions[root]?.cwd!==st.sessions[id]?.cwd) return;
  setEditorTarget({...target,id:root});
  openEditorWindow(layout(root).panes.includes("editor")?undefined:"columns");
}

import { pluginPanes } from "./plugins.ts";
import { layout, members, compatible, ownerOf, reveal, store } from "./workspaceStore.ts";
export { layout } from "./workspaceStore.ts";
import { attempt, callOn, closeTab, focusedId, machineOf, newShell, openSession, st, setSt } from "./state.ts";
import { type Layout, type Mode, modes, placePane, windowLayout, windows, neighbor, removePane, swap } from "./paneLayout.ts";

export function visibleLayout(): Layout {
  const l = layout();
  const panes = l.panes.filter(
    (key) => key === "main" || key === "editor" || pluginPanes().some((p) => p.key === key) || (!!st.active && compatible(st.active, key)),
  );
  return { ...l, panes, active: panes.includes(l.active) ? l.active : "main" };
}
export function focusPane(key: string, focus = true) {
  const id = st.active;
  if (!id || !visibleLayout().panes.includes(key)) return;
  if (layout().active !== key) store(id, { ...layout(), active: key, zoom:false });
  if (focus)
    requestAnimationFrame(() => {
      if (st.active !== id || st.view !== "terminal" || visibleLayout().active !== key) return;
      if (document.activeElement?.matches(".pane-divider")) return;
      const pane = document.querySelector<HTMLElement>(".workspace-pane.current");
      (
        pane?.querySelector<HTMLElement>(".editor-host:not(.hidden) .cm-editor:not(.hidden) .cm-content,.editor-review:not(.hidden) .review-diff,.editor-empty,.xterm-helper-textarea,.chat-input textarea") ??
        pane?.querySelector(
          "input, .plugin-pane textarea, .plugin-pane button, .plugin-pane [tabindex], .plugin-pane [contenteditable=true]",
        )
      )?.focus();
    });
}
function add(id: string, key: string) {
  reveal(id, key);
  if (st.active === id) focusPane(key);
}
export function closePane(key = visibleLayout().active) {
  const id = st.active;
  if (!id || key === "main" || st.view !== "terminal") return;
  const next = removePane(layout(), key);
  if (compatible(id, key)) next.hidden = [...(next.hidden ?? []), key];
  store(id, next);
  focusPane(visibleLayout().active);
}
export function openPluginPane(key: string) {
  const id = st.active;
  if (!id || st.view !== "terminal" || !pluginPanes().some((p) => p.key === key)) return;
  if (layout().panes.includes(key)) focusPane(key);
  else add(id, key);
}
export function toggleEditor() {
  const id = st.active;
  if (!id || st.view !== "terminal") return;
  if (layout().panes.includes("editor")) return closePane("editor");
  add(id, "editor");
}
export function openEditorWindow(split?: "columns" | "rows") {
  const id = st.active;
  if (!id) return;
  if (split || !layout(id).panes.includes("editor")) store(id,placePane(layout(id),"editor",split));
  focusPane("editor");
}
export async function splitShell(tab = false, direction: "columns" | "rows" = "columns") {
  const id = st.active;
  if (!id || st.view !== "terminal") return;
  const m = machineOf(id);
  const shell = await attempt(callOn(m, "sessions.shellHere", { id: focusedId() ?? id }));
  if (!shell) return;
  setSt("sessions", shell.id, shell);
  store(id,placePane(layout(id), shell.id, tab ? undefined : direction));
  if (st.active === id) focusPane(shell.id);
}
export function arrange(mode?: Mode) {
  if (!st.active || st.view !== "terminal") return;
  const l = layout();
  store(st.active, { ...l, mode: mode ?? modes[(modes.indexOf(l.mode) + 1) % modes.length], zoom: false });
  focusPane(visibleLayout().active);
}
export function zoom() {
  if (!st.active || st.view !== "terminal" || visibleLayout().panes.length < 2) return;
  const l = layout();
  if (windowLayout(l).mode === "tabs") return arrange("columns");
  store(st.active, { ...l, zoom: !l.zoom });
  focusPane(visibleLayout().active);
}
export function resizePane(ratio: number) {
  if (!st.active) return;
  const l = layout();
  ratio = Math.max(20,Math.min(80,ratio));
  if (l.mode === "tabs") store(st.active,{...l,splits:l.splits?.map(g=>g.panes.includes(l.active)?{...g,ratio}:g)});
  else store(st.active,{...l,ratio});
}
export function movePane(from: string, to: string) {
  if (!st.active) return;
  store(st.active, swap(layout(), from, to));
  focusPane(from);
}
export function navigate(dir: string, move = false) {
  if (!st.active || st.view !== "terminal") return;
  const all = visibleLayout();
  const l = all.mode === "tabs" && !all.splits?.length ? all : windowLayout(all),
    next = neighbor(l, dir);
  if (move) movePane(l.active, next);
  else if (all.mode === "tabs" && next === l.active && (dir === "Left" || dir === "Right")) {
    const groups = windows(all);
    const index = groups.findIndex(group => group.panes.includes(l.active));
    const target = groups[index + (dir === "Left" ? -1 : 1)];
    if (target) focusPane(target.panes[dir === "Left" ? target.panes.length - 1 : 0]);
  } else focusPane(next);
}

export function canAttach(root: string, id: string) {
  return (
    compatible(root, id) &&
    !ownerOf(id) &&
    !ownerOf(root) &&
    !members(id).length &&
    !st.sessions[id].parentId &&
    layout(id).panes.length === 1
  );
}

export function attach(root: string, id: string, split?: "columns" | "rows") {
  if (!canAttach(root, id)) return openSession(id);
  closeTab(id);
  store(root,placePane(layout(root),id,split));
  openSession(root);
  focusPane(id);
}

/** Opens a subagent or side chat right beside the active chat in a side-by-side split pane. */
export function openBeside(root: string | null | undefined, id: string) {
  if (!root || !compatible(root, id)) {
    openSession(id);
    return;
  }
  closeTab(id);
  const current = layout(root);
  if (current.panes.includes(id)) {
    store(root, { ...current, active: id, zoom: false, mode: current.mode === "tabs" ? "columns" : current.mode });
  } else {
    store(root, placePane(current, id, "columns"));
  }
  openSession(root);
  focusPane(id);
}

export function detach(root: string, id: string) {
  if (!members(root).includes(id)) return;
  const next = removePane(layout(root), id);
  store(root, { ...next, hidden: next.hidden?.filter((k) => k !== id) });
  openSession(id);
}

export function openTerminalHere() {
  if (st.view === "terminal" && st.active) return splitShell(true);
  return newShell();
}

export function newChatTab(root: string, prompt = "", split: "columns" | "rows" = "columns") {
  const s = st.sessions[focusedId() ?? root];
  if (!s) return;
  setSt({
    composer: true,
    seed: {
      workspaceId: root, split,
      projectId: s.projectId,
      branch: s.branch,
      agent: s.view === "chat" ? s.agent : null,
      model: s.view === "chat" ? s.model : null,
      prompt,
      attachments: [],
    },
  });
}

export function openChild(root: string, id: string, mode = localStorage.getItem("saturn.childView")) {
  if (mode !== "main") return openBeside(root, id);
  if (!ownerOf(id)) return openSession(id);
  openSession(id);
  store(root, { ...layout(root), active: id, zoom: true });
  focusPane(id);
}
