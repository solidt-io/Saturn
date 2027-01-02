import {jumpThread,jumpAllowed} from "./threadJumps.ts";
import { beginRecent, recentKey } from "./components/RecentThreads.tsx";
import { focusPane,visibleLayout,openTerminalHere,toggleEditor,splitShell,navigate,zoom,arrange,closePane } from "./editors.ts";
import { startPrefix, copyKeyInUse, leaveWindowMode, toggleWindowMode, windowMode, windowModeKey } from "./windowMode.ts";
import type { CustomBinding } from "@saturn/protocol";
import {
  activeSession,
  focusedId,
  attempt,
  call,
  closeTab,
  cycleTab,
  openSession,
  runCommand,
  runTest,
  setSt,
  st,
  switchView,
  toast,
  toggleInspector,
} from "./state.ts";
import type { View } from "./state.ts";
import { stopRecording, toggleSnapshots } from "./snapshots.ts";
import { toggleBrowser } from "./browser.ts";
import { toggleDevice } from "./device.ts";

function cycleWorkspaceTab(step: 1 | -1) {
  const { panes, active } = visibleLayout();
  if (st.view !== "terminal" || panes.length < 2) return cycleTab(step);
  focusPane(panes[(panes.indexOf(active) + step + panes.length) % panes.length]);
}

export interface Action {
  id: string;
  group: string;
  label: string;
  keys: string;
  run(): void;
}

export interface Bound {
  id: string | null;
  group: string;
  label: string;
  keys: string;
  run(): void;
}

const view = (v: View) => (): void => {
  setSt("view", st.view === v ? "terminal" : v);
};

export const VIEWS: { id: View; label: string }[] = [
  { id: "terminal", label: "Current session" },
  { id: "sessions", label: "Threads" },
  { id: "forge", label: "Forge" },
  { id: "services", label: "Docker Compose" },
  { id: "usage", label: "Usage" },
  { id: "skills", label: "Skills" },
  { id: "wiki", label: "LLM Wiki" },
  { id: "settings", label: "Settings" },
];

const QUICK = "windows.quick";

export const ACTIONS: Action[] = [
  ...Array.from({length:9},(_,i)=>({
    id:"thread.jump."+(i+1),group:"Threads",label:"Jump to sidebar row "+(i+1),
    keys:"Ctrl+"+(i+1),run:()=>jumpThread(i),
  })),
  {
    id: "palette",
    group: "General",
    label: "Command palette",
    keys: "Ctrl+Shift+P",
    run: () => setSt({ palette: !st.palette, composer: false, keysHelp: false }),
  },
  {
    id: "composer",
    group: "General",
    label: "New thread",
    keys: "Ctrl+Shift+N",
    run: () => setSt({ composer: !st.composer, palette: false, keysHelp: false, seed: null }),
  },
  {
    id: "keys.help",
    group: "General",
    label: "Keyboard shortcuts",
    keys: "Ctrl+Shift+/",
    run: () => setSt({ keysHelp: !st.keysHelp, palette: false, composer: false }),
  },
  { id: "view.settings", group: "General", label: "Settings", keys: "Ctrl+,", run: view("settings") },
  { id: "shell.new", group: "Tabs", label: "New terminal here", keys: "Ctrl+`", run: () => void openTerminalHere() },
  { id: "tab.close", group: "Tabs", label: "Close tab (session keeps running)", keys: "Ctrl+Shift+W", run: () => { if (st.view === "terminal" && visibleLayout().active !== "main") closePane(); else if (st.active) closeTab(st.active); } },
  { id: "tab.next", group: "Tabs", label: "Next tab", keys: "Ctrl+Tab", run: () => cycleWorkspaceTab(1) },
  { id: "tab.prev", group: "Tabs", label: "Previous tab", keys: "Ctrl+Shift+Tab", run: () => cycleWorkspaceTab(-1) },
  { id: "view.board", group: "Views", label: "Tasks", keys: "Ctrl+Shift+B", run: view("board") },
  { id: "view.bots", group: "Views", label: "Manage agents", keys: "", run: view("bots") },
  { id: "view.sessions", group: "Views", label: "Search threads and archives", keys: "Ctrl+Shift+S", run: view("sessions") },
  { id: "view.forge", group: "Views", label: "Code review and assigned issues", keys: "Ctrl+Shift+G", run: view("forge") },
  { id: "view.services", group: "Views", label: "Docker Compose for this checkout", keys: "Ctrl+Shift+D", run: view("services") },
  { id: "view.usage", group: "Views", label: "Usage", keys: "Ctrl+Alt+U", run: view("usage") },
  { id: "view.wiki", group: "Views", label: "LLM Wiki", keys: "", run: view("wiki") },
  {
    id: "settle",
    group: "Session",
    label: "Settle this session",
    keys: "Ctrl+Shift+E",
    run: () => {
      if (st.active && st.view === "terminal") setSt("settle", focusedId());
    },
  },
  {
    id: "session.view",
    group: "Session",
    label: "Switch between chat and terminal",
    keys: "Ctrl+Shift+M",
    run: () => {
      if (st.active && st.view === "terminal") void switchView(focusedId()!);
    },
  },
  { id: "prefix", group: "Session", label: "Session command prefix", keys: "Ctrl+Alt+A", run: startPrefix },
  { id: "windows", group: "Session", label: "Control windows with plain keys", keys: "Ctrl+Shift+Space", run: toggleWindowMode },
  { id: QUICK, group: "Session", label: "Control windows (outside terminals, with nothing selected)", keys: "Ctrl+C", run: toggleWindowMode },
  {id:"pane.shell",group:"Session",label:"Split terminal",keys:"Ctrl+Alt+T",run:()=>void splitShell()},
  {id:"pane.mode",group:"Session",label:"Cycle pane layout",keys:"Ctrl+Alt+L",run:()=>arrange()},
  {id:"pane.zoom",group:"Session",label:"Toggle pane zoom",keys:"Ctrl+Alt+Enter",run:zoom},
  {id:"pane.hide",group:"Session",label:"Hide focused pane",keys:"Ctrl+Alt+W",run:()=>closePane()},
  ...["Left","Right","Up","Down"].flatMap(dir=>[false,true].map(move=>({
    id:"pane."+(move?"move":"focus")+dir,group:"Session",label:(move?"Move":"Focus")+" pane "+dir.toLowerCase(),keys:"Ctrl+Alt+"+(move?"Shift+":"")+"Arrow"+dir,run:()=>navigate(dir,move)
  }))),
  { id: "editor", group: "Session", label: "Show or hide the editor", keys: "Ctrl+Alt+E", run: toggleEditor },
  { id: "inspector", group: "Session", label: "Show or hide the inspector", keys: "Ctrl+Alt+I", run: toggleInspector },
  { id: "browser", group: "Session", label: "Browser: open or close", keys: "Ctrl+Shift+O", run: toggleBrowser },
  { id: "device", group: "Session", label: "Emulator: open or close", keys: "Ctrl+Alt+D", run: toggleDevice },
  { id: "design", group: "Session", label: "Design canvas", keys: "", run: view("design") },
  { id: "snapshots", group: "Session", label: "Snapshots: capture a window or screen", keys: "Ctrl+Alt+S", run: () => void toggleSnapshots(focusedId()) },
  {
    id: "dictation",
    group: "Session",
    label: "Start or stop dictation",
    keys: "Ctrl+Alt+V",
    run: () => {
      window.dispatchEvent(new Event("saturn-dictate"));
    },
  },
  { id: "recording.stop", group: "Session", label: "Stop recording", keys: "Ctrl+Alt+R", run: () => void stopRecording() },
  {
    id: "test.first",
    group: "Session",
    label: "Run first test",
    keys: "Ctrl+Shift+T",
    run: () => {
      const s = activeSession();
      const t = s && st.repoCfg[s.id]?.tests[0];
      if (s && t) void runTest(s.id, t.name);
    },
  },
  { id: "terminal.copy", group: "Terminal", label: "Copy selection", keys: "Ctrl+Shift+C", run: () => {} },
  { id: "terminal.paste", group: "Terminal", label: "Paste", keys: "Ctrl+Shift+V", run: () => {} },
];

export const FIXED: { group: string; label: string; keys: string }[] = [
  { group: "General", label: "Close a dialog or return to the current session", keys: "Escape" },
  { group: "Tabs", label: "Go to tab 1–9", keys: "Alt+1…9" },
];

export const CUSTOM_ACTIONS: { id: CustomBinding["action"]; label: string; hint: string }[] = [
  { id: "command", label: "Run a repo command", hint: "Script name, e.g. dev or e2e/stack:up" },
  { id: "test", label: "Run a test", hint: "Test name, e.g. test or e2e/test" },
  { id: "shell", label: "Run a shell command", hint: "Runs in the current checkout, e.g. git pull --rebase" },
  { id: "prompt", label: "Start an agent with a prompt", hint: "Opens the composer with this prompt" },
  { id: "view", label: "Open a page", hint: VIEWS.map((v) => v.id).join(", ") },
];

const MODS = ["Ctrl", "Alt", "Shift", "Meta"];
const CODES: Record<string, string> = {
  Backquote: "`",
  Slash: "/",
  Backslash: "\\",
  Comma: ",",
  Period: ".",
  Semicolon: ";",
  Quote: "'",
  BracketLeft: "[",
  BracketRight: "]",
  Minus: "-",
  Equal: "=",
  Tab: "Tab",
};

function mods(e: KeyboardEvent): string[] {
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Meta");
  return parts;
}

export function combo(e: KeyboardEvent): string {
  let k = e.key;
  if (CODES[e.code]) k = CODES[e.code];
  else if (e.code.startsWith("Key")) k = e.code.slice(3);
  else if (e.code.startsWith("Digit")) k = e.code.slice(5);
  else if (k === " ") k = "Space";
  return [...mods(e), k].join("+");
}

/** A sign can sit on another key than on a US keyboard ("/" is Shift+7 on a Danish one), so the sign itself counts too. */
function pressed(e: KeyboardEvent, keys: string): boolean {
  if (!keys) return false;
  return keys === combo(e) || (/^[^\p{L}\p{N}\s]$/u.test(e.key) && keys === [...mods(e), e.key].join("+"));
}

/** Needs Ctrl, Alt or Meta, or an F-key, so a binding never swallows plain typing in a terminal. Mirrors validKeys in the daemon. */
export function validKeys(keys: string): boolean {
  const parts = keys.split("+");
  const key = parts.pop() ?? "";
  if (!key || MODS.includes(key) || parts.some((p) => !MODS.includes(p))) return false;
  return parts.some((p) => p !== "Shift") || /^F([1-9]|1[0-2])$/.test(key);
}

export function pretty(keys: string): string {
  if (!keys) return "";
  return keys
    .split("+")
    .map((k) => ({ Shift: "⇧", Meta: "Super", Escape: "Esc", Tab: "Tab", Enter: "↵" })[k] ?? k)
    .join(" ");
}

export function keyOf(id: string): string {
  const over = st.keys?.bindings[id];
  return over !== undefined ? over : (ACTIONS.find((a) => a.id === id)?.keys ?? "");
}

export function title(label: string, id: string): string {
  const k = keyOf(id);
  return k ? `${label} (${k})` : label;
}

function runCustom(b: CustomBinding): void {
  const s = activeSession();
  const needSession = (): boolean => {
    if (s) return true;
    toast(`${b.label}: open a session in the right checkout first`, "error");
    return false;
  };
  switch (b.action) {
    case "command":
      if (needSession()) void runCommand(s!.id, b.value);
      return;
    case "test":
      if (needSession()) void runTest(s!.id, b.value);
      return;
    case "shell":
      if (!needSession()) return;
      void attempt(
        call("sessions.create", { projectId: s!.projectId, repo: s!.repo, branch: s!.branch ?? undefined, kind: "command", command: b.value, title: b.label }),
      ).then((x) => {
        if (!x) return;
        setSt("sessions", x.id, x);
        openSession(x.id);
      });
      return;
    case "prompt":
      setSt({
        composer: true,
        palette: false,
        keysHelp: false,
        seed: {
          projectId: s?.projectId ?? st.focusProject ?? st.projects[0]?.id ?? "",
          branch: s?.branch ?? null,
          agent: null,
          model: null,
          prompt: b.value,
          attachments: [],
        },
      });
      return;
    case "view":
      if (VIEWS.some((v) => v.id === b.value)) setSt("view", b.value as View);
      else toast(`${b.label}: no page called ${b.value}`, "error");
  }
}

export function bindings(): Bound[] {
  const out: Bound[] = ACTIONS.map((a) => ({ id: a.id, group: a.group, label: a.label, keys: keyOf(a.id), run: a.run }));
  for (const c of st.keys?.custom ?? []) out.push({ id: null, group: "Custom", label: c.label, keys: c.keys, run: () => runCustom(c) });
  return out;
}

export function conflict(keys: string, except: { id?: string; index?: number }): string | null {
  if (!keys) return null;
  const a = ACTIONS.find((x) => x.id !== except.id && keyOf(x.id) === keys);
  if (a) return a.label;
  const i = (st.keys?.custom ?? []).findIndex((c, n) => n !== except.index && c.keys === keys);
  if (i >= 0) return st.keys!.custom[i].label;
  if (/^Alt\+[1-9]$/.test(keys)) return "Go to tab";
  return null;
}

export async function saveKeys(bindingsOver: Record<string, string>, custom: CustomBinding[]): Promise<boolean> {
  const k = await attempt(call("keys.set", { bindings: bindingsOver, custom }));
  if (k) setSt("keys", k);
  return !!k;
}

function tabIndex(c: string): number | null {
  const m = /^Alt\+([1-9])$/.exec(c);
  return m ? Number(m[1]) - 1 : null;
}

export function isAppShortcut(e: KeyboardEvent): boolean {
  if (st.capturing) return true;
  const c = combo(e);
  return tabIndex(c) !== null || bindings().some((b) => b.id !== QUICK && pressed(e, b.keys) && (!b.id?.startsWith("thread.jump.") || jumpAllowed()));
}

export function handleKey(e: KeyboardEvent): boolean {
  if (document.querySelector("dialog.bug-report[open], dialog.skill-dialog[open]")) return false;
  // Keep native selection shortcuts available even while a session prefix is active.
  if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey) {
    const key = e.key.toLowerCase();
    if (key === "c" && window.getSelection()?.toString()) return false;
    if (key === "a" && (st.view === "settings" || (e.target instanceof Element &&
        e.target.closest("input, textarea, [contenteditable=true], .cm-editor")))) return false;
  }
  if (recentKey(e)) return true;
  if (e.target instanceof Element && e.target.closest(".formatted-draft") && (e.ctrlKey || e.metaKey) && !e.altKey && /^(a|b|i|u|z|y|enter)$/i.test(e.key)) return false;
  if (document.querySelector("dialog[open]")) return false;
  if (st.capturing) return false;
  if (windowMode()) {
    if ([keyOf("windows"), keyOf(QUICK)].some((k) => pressed(e, k))) {
      leaveWindowMode();
      return true;
    }
    if (windowModeKey(e)) return true;
  }
  const c = combo(e);
  // An open menu inside a dialog, or a dialog that handles Escape itself, closes itself first.
  if (c === "Escape" && document.querySelector("[data-popover=open], [data-escape=self]")) return false;
  if (c === "Escape" && (st.palette || st.composer || st.suggest || st.settle || st.keysHelp || st.adding || st.machinesOpen || st.updatesOpen)) {
    setSt({ palette: false, composer: false, suggest: null, settle: null, seed: null, keysHelp: false, adding: false, machinesOpen: false, updatesOpen: false });
    return true;
  }
  if (c === "Escape" && e.target instanceof Element && e.target.closest(".document-editor .cm-editor")) return false;
  if (c === "Escape" && st.view !== "terminal") {
    setSt("view", "terminal");
    return true;
  }
  const idx = tabIndex(c);
  if (idx !== null) {
    const id = st.tabs[idx];
    if (id) openSession(id);
    return true;
  }
  const b = bindings().find((x) => pressed(e, x.keys) && x.id !== "terminal.copy" && x.id !== "terminal.paste");
  if (b?.id?.startsWith("thread.jump.") && !jumpAllowed())return false;
  if (!b || (b.id === QUICK && (st.view !== "terminal" || copyKeyInUse()))) return false;
  if (b.id === "prefix" && (st.view !== "terminal" || !st.active || st.composer || st.palette || !!document.querySelector("dialog[open]") || !document.activeElement?.closest(".workspace"))) return false;
  if (e.ctrlKey && (b.id === "tab.next" || b.id === "tab.prev") && !st.composer && !st.palette && !document.querySelector("dialog[open]") &&
      (st.view !== "terminal" || visibleLayout().panes.length < 2) && beginRecent(b.id === "tab.prev")) return true;
  b.run();
  return true;
}
