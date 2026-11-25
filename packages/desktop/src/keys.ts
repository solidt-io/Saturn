import { activeSession, closeTab, cycleTab, newShell, openSession, runTest, setSt, st } from "./state.ts";

export interface Shortcut {
  keys: string;
  label: string;
  run(): void;
}

export const shortcuts: Shortcut[] = [
  { keys: "Ctrl+Shift+P", label: "Command palette", run: () => setSt({ palette: !st.palette, composer: false }) },
  { keys: "Ctrl+Shift+N", label: "New agent session", run: () => setSt({ composer: !st.composer, palette: false, seed: null }) },
  { keys: "Ctrl+`", label: "New shell here", run: () => void newShell() },
  { keys: "Ctrl+Shift+W", label: "Close tab (session keeps running)", run: () => st.active && closeTab(st.active) },
  { keys: "Ctrl+Tab", label: "Next tab", run: () => cycleTab(1) },
  { keys: "Ctrl+Shift+Tab", label: "Previous tab", run: () => cycleTab(-1) },
  { keys: "Ctrl+Shift+S", label: "Sessions: search all", run: () => setSt("view", st.view === "sessions" ? "terminal" : "sessions") },
  { keys: "Ctrl+Shift+D", label: "Services for this checkout", run: () => setSt("view", st.view === "services" ? "terminal" : "services") },
  { keys: "Ctrl+Shift+G", label: "Forge: reviews, PRs and issues", run: () => setSt("view", st.view === "forge" ? "terminal" : "forge") },
  {
    keys: "Ctrl+Shift+E",
    label: "Settle this session",
    run: () => {
      if (st.active && st.view === "terminal") setSt("settle", st.active);
    },
  },
  { keys: "Ctrl+Shift+U", label: "Usage", run: () => setSt("view", st.view === "usage" ? "terminal" : "usage") },
  {
    keys: "Ctrl+Shift+T",
    label: "Run first test",
    run: () => {
      const s = activeSession();
      const t = s && st.repoCfg[s.id]?.tests[0];
      if (s && t) void runTest(s.id, t.name);
    },
  },
];

export function combo(e: KeyboardEvent): string {
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Meta");
  let k = e.key;
  if (e.code === "Backquote") k = "`";
  else if (e.code.startsWith("Key")) k = e.code.slice(3);
  else if (e.code.startsWith("Digit")) k = e.code.slice(5);
  parts.push(k);
  return parts.join("+");
}

function tabIndex(c: string): number | null {
  const m = /^Alt\+([1-9])$/.exec(c);
  return m ? Number(m[1]) - 1 : null;
}

export function isAppShortcut(e: KeyboardEvent): boolean {
  const c = combo(e);
  return shortcuts.some((s) => s.keys === c) || tabIndex(c) !== null || c === "Ctrl+Shift+C" || c === "Ctrl+Shift+V";
}

export function handleKey(e: KeyboardEvent): boolean {
  const c = combo(e);
  if (c === "Escape" && (st.palette || st.composer || st.suggest || st.settle)) {
    setSt({ palette: false, composer: false, suggest: null, settle: null, seed: null });
    return true;
  }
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
  const s = shortcuts.find((x) => x.keys === c);
  if (!s) return false;
  s.run();
  return true;
}
