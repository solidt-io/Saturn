import { pluginPanes } from "./plugins.ts";
import { layout, members, compatible, ownerOf, reveal, store } from "./workspaceStore.ts";
export { layout } from "./workspaceStore.ts";
import { attempt, callOn, closeTab, focusedId, machineOf, newShell, openSession, st, setSt } from "./state.ts";
import { type Layout, type Mode, modes, neighbor, removePane, swap } from "./paneLayout.ts";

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
  if (layout().active !== key) store(id, { ...layout(), active: key });
  if (focus)
    requestAnimationFrame(() => {
      if (st.active !== id || st.view !== "terminal" || visibleLayout().active !== key) return;
      if (document.activeElement?.matches(".pane-divider")) return;
      const pane = document.querySelector<HTMLElement>(".workspace-pane.current");
      (
        pane?.querySelector<HTMLElement>(".cm-content,.xterm-helper-textarea,.chat-input textarea") ??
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
export async function splitShell(tab = false) {
  const id = st.active;
  if (!id || st.view !== "terminal") return;
  const m = machineOf(id);
  const shell = await attempt(callOn(m, "sessions.shellHere", { id: focusedId() ?? id }));
  if (!shell) return;
  setSt("sessions", shell.id, shell);
  reveal(id, shell.id, tab);
  if (!tab && layout(id).mode === "tabs") store(id, { ...layout(id), mode: "columns" });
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
  if (l.mode === "tabs") return arrange("columns");
  store(st.active, { ...l, zoom: !l.zoom });
  focusPane(visibleLayout().active);
}
export function resizePane(ratio: number) {
  if (st.active) store(st.active, { ...layout(), ratio: Math.max(20, Math.min(80, ratio)) });
}
export function movePane(from: string, to: string) {
  if (!st.active) return;
  store(st.active, swap(layout(), from, to));
  focusPane(from);
}
export function navigate(dir: string, move = false) {
  if (!st.active || st.view !== "terminal") return;
  const l = visibleLayout(),
    next = neighbor(l, dir);
  if (move) movePane(l.active, next);
  else focusPane(next);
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

export function attach(root: string, id: string) {
  if (!canAttach(root, id)) return openSession(id);
  closeTab(id);
  reveal(root, id, true);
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

export function newChatTab(root: string) {
  const s = st.sessions[focusedId() ?? root];
  if (!s) return;
  setSt({
    composer: true,
    seed: {
      workspaceId: root,
      projectId: s.projectId,
      branch: s.branch,
      agent: s.view === "chat" ? s.agent : null,
      model: s.view === "chat" ? s.model : null,
      prompt: "",
      attachments: [],
    },
  });
}
