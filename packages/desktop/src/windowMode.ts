import { createSignal } from "solid-js";
import { arrange, closePane, focusPane, navigate, resizePane, splitShell, toggleEditor, visibleLayout, zoom } from "./editors.ts";
import { cycleTab, st } from "./state.ts";
import { type WindowCommand, windowCommand } from "./windowKeys.ts";

const [on, setOn] = createSignal(false);

/** While on, plain keys move between and arrange the panes instead of reaching them. */
export const windowMode = (): boolean => on() && canControl();
export const leaveWindowMode = (): void => void setOn(false);
export const toggleWindowMode = (): void => void setOn(!windowMode() && canControl());

function canControl(): boolean {
  return st.view === "terminal" && !!st.active && !!st.sessions[st.active] && !st.palette && !st.composer && !st.keysHelp && !st.settle;
}

function run(c: WindowCommand): void {
  const { panes, active } = visibleLayout();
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
      if (panes.length === 2) resizePane(visibleLayout().ratio + (active === panes[0] ? c.step : -c.step));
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
