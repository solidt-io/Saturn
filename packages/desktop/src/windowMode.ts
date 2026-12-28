import { createSignal } from "solid-js";
import { toggleSnapshots } from "./snapshots.ts";
import { windows, windowLayout } from "./paneLayout.ts";
import { arrange, openEditorWindow, newChatTab, closePane, focusPane, navigate, resizePane, splitShell, toggleEditor, visibleLayout, zoom } from "./editors.ts";
import { cycleTab, focusedId, renameSession, st } from "./state.ts";
import { type WindowCommand, windowCommand } from "./windowKeys.ts";

const [on, setOn] = createSignal(false);

/** While on, plain keys move between and arrange the panes instead of reaching them. */
export const windowMode = (): boolean => on() && canControl();
let prefix = false;
const [split,setSplit] = createSignal<"columns" | "rows">();
export const pendingSplit = split;
export function leaveWindowMode() { prefix = false; setSplit(undefined); setOn(false); }
export function startPrefix() { prefix = true; setSplit(undefined); setOn(canControl()); }
export const toggleWindowMode = (): void => void setOn(!windowMode() && canControl());

function canControl(): boolean {
  return st.view === "terminal" && !!st.active && !!st.sessions[st.active] && !st.palette && !st.composer && !st.keysHelp && !st.settle;
}

function run(c: WindowCommand): void {
  const { panes, active } = c.do === "resize" ? windowLayout(visibleLayout()) : visibleLayout();
  switch (c.do) {
    case "focus":
    case "move":
      return navigate(c.dir, c.do === "move");
    case "pane":
      if (panes[c.index]) focusPane(panes[c.index]);
      return;
    case "next":
      return focusPane(panes[(panes.indexOf(active) + 1) % panes.length]);
    case "resize":
      if (panes.length === 2) resizePane(windowLayout(visibleLayout()).ratio + (active === panes[0] ? c.step : -c.step));
      return;
    case "tab":
      return cycleTab(c.step);
    case "terminal":
      return void splitShell();
    case "editor":
      return toggleEditor();
    case "zoom":
      return zoom();
    case "layout":
      return arrange();
    case "close":
      return closePane();
    case "leave":
      leaveWindowMode();
      return focusPane(active);
  }
}

/** Takes every plain key while the mode is on. A key with Ctrl, Alt or Super ends it and does what it normally does. */
export function windowModeKey(e: KeyboardEvent): boolean {
  if (["Control", "Shift", "Alt", "AltGraph", "Meta"].includes(e.key)) return false;
  if (e.ctrlKey || e.altKey || e.metaKey) {
    leaveWindowMode();
    return false;
  }
  if (prefix) {
    const key = e.key.toLowerCase();
    if (key === "v" || key === "%" || key === "-") { setSplit(key === "-" ? "rows" : "columns"); return true; }
    const direction = split();
    leaveWindowMode();
    if (key === "p") { void toggleSnapshots(focusedId()); return true; }
    const l = visibleLayout();
    const groups = windows(l);
    if (key === "," && focusedId()) { renameSession(focusedId()!); return true; }
    if (key === "n" || /^[1-9]$/.test(key)) {
      const current = groups.findIndex(g=>g.panes.includes(l.active));
      const index = key === "n" ? (current + (e.shiftKey ? -1 : 1) + groups.length) % groups.length : Number(key)-1;
      if (groups[index]) focusPane(groups[index].panes[0]);
      return true;
    }
    if (key === "c" || key === "t") { void splitShell(!direction,direction); return true; }
    if (key === "s" && st.active) { newChatTab(st.active,"",direction); return true; }
    if (key === "e") {
      openEditorWindow(direction);
      return true;
    }
  }
  const c = windowCommand(e);
  if (c) run(c);
  return true;
}

/** Whether Ctrl+C has a job where the focus is: interrupting a program, leaving insert mode in Vim, or copying. */
export function copyKeyInUse(): boolean {
  const el = document.activeElement;
  if (el?.closest(".xterm, .cm-editor, .device, [role=dialog], dialog")) return true;
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) return el.selectionStart !== el.selectionEnd;
  return !!window.getSelection()?.toString();
}
