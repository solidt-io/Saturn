import { createStore, produce, reconcile } from "solid-js/store";
import { SaturnClient } from "@saturn/protocol/client";
import type {
  AgentDef,
  Attachment,
  BoardTask,
  ChatItem,
  ChatState,
  ForgeState,
  Hello,
  KeyConfig,
  Method,
  Params,
  Project,
  RepoConfig,
  Result,
  ServicesState,
  Session,
  SessionView,
  TestRun,
  Usage,
  WikiStatus,
} from "@saturn/protocol";

export interface Host {
  connection(): Promise<{ url: string; token: string | null; local: boolean; error: string | null }>;
  pickFolder(): Promise<string[]>;
  openExternal(url: string): Promise<void>;
  clipboardRead(): Promise<string>;
  clipboardWrite(text: string): Promise<void>;
  platform: string;
}

declare global {
  interface Window {
    saturnHost?: Host;
  }
}

export type View = "terminal" | "board" | "usage" | "wiki" | "sessions" | "forge" | "services" | "settings";

export interface ComposerSeed {
  projectId: string;
  branch: string | null;
  agent: string | null;
  model: string | null;
  prompt: string;
  attachments: Attachment[];
}

export interface State {
  conn: "connecting" | "open" | "closed";
  error: string | null;
  hello: Hello | null;
  projects: Project[];
  sessions: Record<string, Session>;
  chats: Record<string, ChatState>;
  tabs: string[];
  active: string | null;
  focusProject: string | null;
  view: View;
  runs: Record<string, TestRun[]>;
  repoCfg: Record<string, RepoConfig>;
  usage: Usage | null;
  wiki: WikiStatus | null;
  forge: ForgeState | null;
  board: BoardTask[];
  services: Record<string, ServicesState>;
  agents: AgentDef[];
  composer: boolean;
  seed: ComposerSeed | null;
  settle: string | null;
  palette: boolean;
  keys: KeyConfig | null;
  keysHelp: boolean;
  capturing: boolean;
  suggest: { projectId: string; repo: string; path: string; content: string } | null;
  adding: boolean;
  toast: { text: string; kind: "info" | "error" } | null;
  inspector: boolean;
  renaming: string | null;
}

const INSPECTOR_KEY = "saturn.inspector";

function storedFlag(key: string): boolean {
  try {
    return localStorage.getItem(key) === "1";
  } catch {
    return false;
  }
}

export const [st, setSt] = createStore<State>({
  conn: "connecting",
  error: null,
  hello: null,
  projects: [],
  sessions: {},
  chats: {},
  tabs: [],
  active: null,
  focusProject: null,
  view: "terminal",
  runs: {},
  repoCfg: {},
  usage: null,
  wiki: null,
  forge: null,
  board: [],
  services: {},
  agents: [],
  composer: false,
  seed: null,
  settle: null,
  palette: false,
  keys: null,
  keysHelp: false,
  capturing: false,
  suggest: null,
  adding: false,
  toast: null,
  inspector: storedFlag(INSPECTOR_KEY),
  renaming: null,
});

export function toggleInspector(): void {
  setSt("inspector", !st.inspector);
  try {
    localStorage.setItem(INSPECTOR_KEY, st.inspector ? "1" : "0");
  } catch {}
}

let client: SaturnClient | null = null;
const ptyListeners = new Map<string, (data: string) => void>();
const exitListeners = new Map<string, () => void>();

export function onPty(id: string, data: (d: string) => void, exit: () => void): () => void {
  ptyListeners.set(id, data);
  exitListeners.set(id, exit);
  return () => {
    if (ptyListeners.get(id) === data) ptyListeners.delete(id);
    if (exitListeners.get(id) === exit) exitListeners.delete(id);
  };
}

export function call<M extends Method>(method: M, params: Params<M>): Promise<Result<M>> {
  if (!client) return Promise.reject(new Error("not connected"));
  return client.call(method, params);
}

let toastTimer: ReturnType<typeof setTimeout> | undefined;
export function toast(text: string, kind: "info" | "error" = "info"): void {
  setSt("toast", { text, kind });
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => setSt("toast", null), kind === "error" ? 6000 : 3000);
}

export async function attempt<T>(p: Promise<T>): Promise<T | undefined> {
  try {
    return await p;
  } catch (e) {
    toast((e as Error).message, "error");
    return undefined;
  }
}

const TABS_KEY = "saturn.tabs";

function saveTabs(): void {
  try {
    localStorage.setItem(TABS_KEY, JSON.stringify({ tabs: st.tabs, active: st.active }));
  } catch {}
}

function restoreTabs(): void {
  try {
    const raw = localStorage.getItem(TABS_KEY);
    if (!raw) return;
    const v = JSON.parse(raw) as { tabs: string[]; active: string | null };
    const tabs = v.tabs.filter((id) => st.sessions[id]);
    setSt({ tabs, active: v.active && tabs.includes(v.active) ? v.active : (tabs[0] ?? null) });
  } catch {}
}

async function loadAll(): Promise<void> {
  const [hello, projects, sessions, agents, wiki] = await Promise.all([
    call("hello", {}),
    call("projects.list", {}),
    call("sessions.list", {}),
    call("agents.list", {}),
    call("wiki.status", {}),
  ]);
  void call("forge.get", {}).then((f) => setSt("forge", reconcile(f)), () => {});
  void call("keys.get", {}).then((k) => setSt("keys", k), () => {});
  loadBoard();
  const map: Record<string, Session> = {};
  for (const s of sessions) map[s.id] = s;
  setSt({ hello, projects, agents, wiki, error: null, chats: {} });
  setSt("sessions", reconcile(map));
  if (!st.tabs.length) restoreTabs();
  setSt("tabs", (t) => t.filter((id) => st.sessions[id]));
  if (st.active && !st.sessions[st.active]) setSt("active", st.tabs[0] ?? null);
  if (!st.tabs.length) {
    const latest = sessions.filter((s) => s.status !== "exited").sort((a, b) => b.lastActivity - a.lastActivity)[0];
    if (latest) openSession(latest.id);
  }
  void refreshUsage(false);
}

let boardTimer: ReturnType<typeof setTimeout> | undefined;
/** The board is read from the markdown files each time, so edits made by hand show up on the next load. */
export function loadBoard(): void {
  clearTimeout(boardTimer);
  boardTimer = setTimeout(() => {
    void call("board.list", {}).then(
      (list) => setSt("board", reconcile(list, { key: "ref" })),
      () => {},
    );
  }, 50);
}

export async function refreshUsage(refresh: boolean): Promise<void> {
  const u = await call("usage.get", { refresh }).catch(() => null);
  if (u) setSt("usage", u);
}

export async function init(): Promise<void> {
  const host = window.saturnHost;
  if (!host) {
    setSt({ conn: "closed", error: "Saturn must run inside the desktop app." });
    return;
  }
  const c = await host.connection();
  if (c.error) setSt("error", c.error);
  client = new SaturnClient(c.url, c.token, true);
  client.onState((s) => {
    setSt("conn", s);
    if (s === "open") void loadAll().catch((e: Error) => setSt("error", e.message));
  });
  client.on("pty.data", ({ id, data }) => ptyListeners.get(id)?.(data));
  client.on("pty.exit", ({ id }) => exitListeners.get(id)?.());
  client.on("session.changed", (s) => {
    if (s.archived) {
      setSt(produce((d) => delete d.sessions[s.id]));
      closeTab(s.id);
      return;
    }
    setSt("sessions", s.id, reconcile(s));
  });
  client.on("chat.reset", (c) => setSt("chats", c.sessionId, reconcile(c)));
  client.on("chat.item", ({ sessionId, item }) => {
    if (!st.chats[sessionId]) return;
    setSt(
      "chats",
      sessionId,
      "items",
      produce((list: ChatItem[]) => {
        const i = indexOf(list, item.id);
        if (i < 0) list.push(item);
        else list[i] = item;
      }),
    );
  });
  client.on("chat.delta", ({ sessionId, itemId, text }) => {
    const items = st.chats[sessionId]?.items;
    const i = items ? indexOf(items, itemId) : -1;
    if (i < 0) return;
    setSt(
      "chats",
      sessionId,
      "items",
      i,
      produce((it: ChatItem) => {
        if (it.kind === "tool") it.output = (it.output ?? "") + text;
        else it.text += text;
      }),
    );
  });
  client.on("chat.status", ({ sessionId, busy, approvals }) => {
    if (st.chats[sessionId]) setSt("chats", sessionId, { busy, approvals });
  });
  client.on("project.changed", (p) =>
    setSt("projects", (list) => (list.some((x) => x.id === p.id) ? list.map((x) => (x.id === p.id ? p : x)) : [...list, p])),
  );
  client.on("project.removed", ({ id }) => setSt("projects", (list) => list.filter((x) => x.id !== id)));
  client.on("test.changed", (r) =>
    setSt("runs", r.sessionId, (list = []) => [r, ...list.filter((x) => x.id !== r.id)].slice(0, 50)),
  );
  client.on("usage.changed", (u) => setSt("usage", u));
  client.on("wiki.changed", (w) => setSt("wiki", w));
  client.on("board.changed", () => loadBoard());
  client.on("forge.changed", (f) => setSt("forge", reconcile(f)));
  client.on("services.changed", (sv) => setSt("services", sv.cwd, reconcile(sv)));
  client.on("keys.changed", (k) => setSt("keys", k));
  client.on("session.settled", (e) => {
    if (e.error) toast(`Summary failed: ${e.error}`, "error");
    else if (e.summarized) toast("Settle summary written");
  });
  await client.connect().catch((e: Error) => setSt("error", e.message));
  setInterval(() => {
    if (st.conn === "open") void refreshUsage(false);
  }, 60_000);
}

/** Streamed items are nearly always at the end. */
function indexOf(list: ChatItem[], id: string): number {
  for (let i = list.length - 1; i >= 0; i--) if (list[i].id === id) return i;
  return -1;
}

export async function loadChat(id: string): Promise<void> {
  const c = await call("chat.get", { id }).catch((e: Error) => {
    toast(e.message, "error");
    return null;
  });
  if (c) setSt("chats", id, reconcile(c));
}

/** ACP agents can only be opened in their CLI when their config says how. */
export function canSwitch(s: Session | undefined): boolean {
  return !!s?.driver && !!s.ref && (s.driver !== "acp" || !!st.agents.find((a) => a.name === s.agent)?.resume);
}

export async function switchView(id: string, view?: SessionView): Promise<void> {
  const s = st.sessions[id];
  if (!canSwitch(s)) {
    toast(s?.view === "chat" ? "This agent has no command to open its conversation in a terminal" : "Switching to chat needs a Claude Code or Codex conversation running in this terminal", "error");
    return;
  }
  const next = view ?? (s.view === "chat" ? "terminal" : "chat");
  if (next === s.view) return;
  const r = await attempt(call("sessions.view", { id, view: next }));
  if (!r) return;
  if (next === "chat") setSt(produce((d) => delete d.chats[id]));
  setSt("sessions", id, reconcile(r));
}

export async function loadServices(sessionId: string): Promise<ServicesState | null> {
  const sv = await call("services.get", { sessionId }).catch(() => null);
  if (sv) setSt("services", sv.cwd, reconcile(sv));
  return sv;
}

export function activeSession(): Session | null {
  return st.active ? (st.sessions[st.active] ?? null) : null;
}

export function currentProject(): Project | null {
  const s = activeSession();
  const id = s?.projectId ?? st.focusProject ?? st.projects.find((p) => p.id !== "wiki")?.id ?? st.projects[0]?.id;
  return st.projects.find((p) => p.id === id) ?? null;
}

export function openSession(id: string): void {
  setSt(
    produce((d) => {
      if (!d.tabs.includes(id)) d.tabs.push(id);
      d.active = id;
      d.view = "terminal";
      const s = d.sessions[id];
      if (s) d.focusProject = s.projectId;
    }),
  );
  saveTabs();
  void loadSessionInfo(id);
}

export function closeTab(id: string): void {
  if (!st.tabs.includes(id)) return;
  setSt(
    produce((d) => {
      const i = d.tabs.indexOf(id);
      d.tabs.splice(i, 1);
      if (d.active === id) d.active = d.tabs[Math.min(i, d.tabs.length - 1)] ?? null;
    }),
  );
  void call("pty.detach", { id }).catch(() => {});
  saveTabs();
}

export async function stopSession(id: string): Promise<void> {
  await attempt(call("sessions.kill", { id }));
}

export async function restartSession(id: string): Promise<void> {
  await attempt(call("sessions.restart", { id }));
}

export async function archiveSession(id: string): Promise<void> {
  if (!(await attempt(call("sessions.archive", { id, archived: true })))) return;
  closeTab(id);
  toast("Archived. Find it under Sessions.");
}

export function renameSession(id: string): void {
  openSession(id);
  setSt("renaming", id);
}

export async function setHidden(projectId: string, key: string, hide: boolean): Promise<void> {
  const p = st.projects.find((x) => x.id === projectId);
  if (!p) return;
  const cur = p.hidden ?? [];
  const hidden = hide ? [...new Set([...cur, key])] : cur.filter((k) => k !== key);
  const r = await attempt(call("projects.update", { id: projectId, hidden }));
  if (r) setSt("projects", (ps) => ps.map((x) => (x.id === r.id ? r : x)));
}

export function cycleTab(dir: 1 | -1): void {
  if (!st.tabs.length) return;
  const i = st.active ? st.tabs.indexOf(st.active) : -1;
  openSession(st.tabs[(i + dir + st.tabs.length) % st.tabs.length]);
}

export async function loadSessionInfo(id: string): Promise<void> {
  const s = st.sessions[id];
  if (!s) return;
  const [runs, cfg] = await Promise.all([
    call("tests.list", { sessionId: id }).catch(() => []),
    call("config.repo", { projectId: s.projectId, repo: s.repo, branch: s.branch ?? undefined }).catch(() => null),
  ]);
  setSt("runs", id, runs);
  if (cfg) setSt("repoCfg", id, cfg);
}

export async function newShell(projectId?: string, branch?: string): Promise<void> {
  const p = projectId ? st.projects.find((x) => x.id === projectId) : currentProject();
  if (!p) {
    toast("Add a project first", "error");
    return;
  }
  const cur = activeSession();
  const b = branch ?? (cur && cur.projectId === p.id ? (cur.branch ?? undefined) : undefined);
  const s = await attempt(call("sessions.create", { projectId: p.id, kind: "shell", branch: b, repo: cur?.projectId === p.id ? cur.repo : undefined }));
  if (s) {
    setSt("sessions", s.id, s);
    openSession(s.id);
  }
}

/** Opens the Add project dialog: folders on this machine, or a git repo to clone. */
export function addProject(): void {
  setSt("adding", true);
}

export async function pickFolders(): Promise<void> {
  const dirs = await window.saturnHost?.pickFolder();
  if (!dirs?.length) return;
  const p = await attempt(call("projects.add", { paths: dirs }));
  if (p) {
    setSt("focusProject", p.id);
    toast(`Added ${p.name}`);
  }
}

export async function openInEditor(sessionId: string, file: string, line: number | null): Promise<void> {
  const s = await attempt(call("editor.open", { sessionId, file, line }));
  if (s) {
    setSt("sessions", s.id, s);
    openSession(s.id);
  }
}

export async function runTest(sessionId: string, name: string): Promise<void> {
  await attempt(call("tests.run", { sessionId, name }));
}

export async function runCommand(sessionId: string, name: string): Promise<void> {
  const s = await attempt(call("commands.run", { sessionId, name }));
  if (s) {
    setSt("sessions", s.id, s);
    openSession(s.id);
  }
}

export async function reopen(s: Session): Promise<void> {
  if (s.archived) {
    const r = await attempt(call("sessions.archive", { id: s.id, archived: false }));
    if (!r) return;
    setSt("sessions", r.id, r);
  } else if (!st.sessions[s.id]) setSt("sessions", s.id, s);
  openSession(s.id);
}

export function continueFrom(s: Session): void {
  if (!s.summaryPath) return;
  setSt({
    seed: {
      projectId: s.projectId,
      branch: s.branch,
      agent: s.kind === "agent" && st.agents.some((a) => a.name === s.agent) ? s.agent : null,
      model: s.kind === "agent" ? s.model : null,
      prompt: `Continue the work from the settled session "${s.title}". Its summary is attached; read it first.\n\n`,
      attachments: [{ kind: "file", label: `Settled: ${s.title}`, value: s.summaryPath }],
    },
    composer: true,
    palette: false,
  });
}
