import { recordPlans } from "./quota.ts";
import type { DrawTool } from "./drawTools.ts";
import { observePrompt, finishTurn } from "./turnClock.ts";
import { offerUndo } from "./threadUndo.ts";
import { createEffect, createRoot } from "solid-js";
import { windowLayout } from "./paneLayout.ts";
import { layout, compatible, ownerOf, reveal } from "./workspaceStore.ts";
import { createStore, produce, reconcile } from "solid-js/store";
import { SaturnClient } from "@saturn/protocol/client";
import { setDefaultIcon } from "./machines.ts";
import { prefs, receivePrefs } from "./prefs.ts";
import { confirmSheet } from "./ui/Confirm.tsx";
import { type Live, type Phase, phaseOf } from "./phase.ts";
import type {
  MachineInfo,
  AgentDef,
  Attachment,
  BoardTask,
  ChatItem,
  ChatState,
  EventName,
  Events,
  ForgeState,
  Hello,
  KeyConfig,
  Method,
  Params,
  PluginState,
  Project,
  ProviderAuthStatus,
  RepoConfig,
  Result,
  ServicesState,
  Session,
  SessionView,
  TestRun,
  UpdateStatus,
  Usage,
  WikiStatus,
} from "@saturn/protocol";

export type RemoteInfo = MachineInfo;

export interface CaptureWindow {
  id: string;
  title: string;
  app: string;
  workspace: string;
  width: number;
  height: number;
  saturn: boolean;
}

export interface CaptureCheck {
  region?: boolean;
  screenshot: boolean;
  record: boolean;
  missing: string[];
}

/** A screenshot or recording waiting on the desktop until it has gone to the session's machine. */
export interface CaptureFile {
  drawings?: { ms: number; file: string | null }[];
  file: string;
  size: number;
  kind: "image" | "video";
}

export type { DrawTool };

export interface DrawSettings {
  draw: boolean;
  tool: DrawTool;
  color: string;
  width: number;
}

/** Snapshots, where the desktop can take them (Hyprland with grim and wf-recorder). */
export interface CaptureHost {
  toolbar?(state: import("./recording").ToolbarState | null): Promise<void>;
  check(): Promise<CaptureCheck>;
  globalControls(enabled: boolean): Promise<string | null>;
  windows(): Promise<CaptureWindow[]>;
  /** Lays the drawing overlay over a window, or closes it with null. */
  overlay(target: string | null): Promise<void>;
  draw(d: DrawSettings): Promise<void>;
  command(cmd: "clear" | "undo"): Promise<void>;
  shoot(target: string): Promise<CaptureFile>;
  record(target: string, fps: number, microphone: boolean): Promise<void>;
  stop(): Promise<CaptureFile>;
  read(file: string, offset: number, length: number): Promise<{ data: string; eof: boolean }>;
  discard(file: string): Promise<void>;
  /** "escape" when you press Esc while drawing, "gone" when the window closed, "closed" when the overlay did. */
  on(f: (e: { event: string; description?: string }) => void): () => void;
}

export interface BrowserState {
  url: string;
  title: string;
  loading: boolean;
  progress: number;
  back: boolean;
  forward: boolean;
}

/** The element you clicked while picking in the browser, in the page's CSS pixels. */
export interface BrowserPick {
  url: string;
  title: string;
  selector: string;
  tag: string;
  css?: Record<string, string>;
  html: string;
  rect: number[];
  size: number[];
}

export type BrowserEvent =
  | ({ event: "state" } & BrowserState)
  | { event: "pick"; id: number; picks: BrowserPick[]; file?: CaptureFile; error?: string }
  | { event: "pickEnd"; id: number; moved?: boolean }
  | { event: "key"; key: "url" | "toggle" }
  | { event: "download"; name: string | null }
  | { event: "downloaded"; path: string | null; ok: boolean }
  | { event: "annotateState"; active: boolean; tool: string; marks: number; comments: number; canUndo: boolean; canRedo: boolean }
  | {
      event: "annotateCapture";
      url: string;
      title: string;
      markCount: number;
      comments: { index: number; note: string; pick: BrowserPick | null }[];
      includeMetadata: boolean;
      file?: CaptureFile;
      error?: string;
    };

/** Where the browser's page goes in the window, in CSS pixels: x, y, width, height. */
export type Bounds = [number, number, number, number];

export type BrowserOp =
  | { op: "show"; bounds: Bounds; viewport: [number, number]; url?: string }
  | { op: "bounds"; bounds: Bounds; viewport: [number, number] }
  | { op: "navigate"; url: string }
  | { op: "zoom"; level: number }
  | { op: "pick"; on: boolean; id: number; batch: boolean }
  | { op: "review"; id: number }
  | { op: "annotate"; active?: boolean; tool?: string; color?: string; sizeIdx?: number; eraserIdx?: number; fontBase64?: string }
  | { op: "annotateAction"; action: "undo" | "redo" | "clear" | "capture"; includeMetadata?: boolean }
  | { op: "hide" | "close" | "back" | "forward" | "reload" | "stop" | "focus" | "inspect" | "clear" };

/** Saturn's browser: a native page the desktop lays over a spot the UI keeps free. Picked elements come as a picture
 * read through the capture host, like a screenshot. */
export interface BrowserHost {
  send(op: BrowserOp): Promise<void>;
  on(f: (e: BrowserEvent) => void): () => void;
}

export interface Host {
  desktopUpdates?: {
    info(): Promise<{ version: string; channel: "stable" | "nightly"; busy: boolean }>;
    check(channel: "stable" | "nightly"): Promise<string>;
  };
  voice?: { start(): Promise<number>; stop(id: number, discard: boolean): Promise<string> };
  browser?: BrowserHost;
  capture?: CaptureHost;
  connection(): Promise<{ url: string; token: string | null; local: boolean; bundled?: boolean; error: string | null; machines?: RemoteInfo[] }>;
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

export type View = "terminal" | "project" | "bots" | "board" | "design" | "usage" | "wiki" | "skills" | "sessions" | "forge" | "services" | "settings" | `plugin:${string}`;

export interface ComposerSeed {
  useProjectPlacement?: boolean;
  workspaceId?: string;
  split?: "columns" | "rows";
  projectId: string;
  branch: string | null;
  agent: string | null;
  model: string | null;
  prompt: string;
  attachments: Attachment[];
}

export type Conn = "connecting" | "open" | "closed";

/** Another saturnd from `[machines]`. Its projects and sessions live in the same lists as this one's, marked in `owner`. */
export interface Machine {
  name: string;
  url: string;
  conn: Conn;
  error: string | null;
  hello: Hello | null;
  usage: Usage | null;
  agents: AgentDef[];
}

export interface State {
  conn: Conn;
  error: string | null;
  hello: Hello | null;
  projects: Project[];
  sessions: Record<string, Session>;
  chats: Record<string, ChatState>;
  /** Every chat's busy flag and approvals, also for chats that are not loaded. */
  limited: Record<string, boolean>;
  live: Record<string, Live>;
  /** The lastActivity each session had when it was last shown, so one that finished since is marked done. */
  seen: Record<string, number>;
  tabs: string[];
  active: string | null;
  focusProject: string | null;
  view: View;
  runs: Record<string, TestRun[]>;
  repoCfg: Record<string, RepoConfig>;
  usage: Usage | null;
  wiki: WikiStatus | null;
  /** Bumped when a wiki page is written or removed, so open lists reload. */
  wikiRev: number;
  plugins: PluginState | null;
  forge: ForgeState | null;
  board: BoardTask[];
  services: Record<string, ServicesState>;
  agents: AgentDef[];
  providers: ProviderAuthStatus[];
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
  machines: Record<string, Machine>;
  owner: Record<string, string>;
  machinesOpen: boolean;
  bundledService: boolean;
  updatesOpen: boolean;
  /** Each machine's update status; "" is this machine. */
  updates: Record<string, UpdateStatus>;
  /** Machines whose saturnd is too old to update from here. */
  updatesUnsupported: Record<string, boolean>;
  /** This machine's saturnd runs a newer build than the UI that is loaded. */
  uiStale: boolean;
  /** Machines listed under [machines] in this machine's config.toml, which Settings › Environments can remove. */
  configured: string[];
}

const INSPECTOR_KEY = "saturn.inspector";

function storedFlag(key: string): boolean {
  try {
    return localStorage.getItem(key) === "1";
  } catch {
    return false;
  }
}

const SEEN_KEY = "saturn.seen";
const SEEN_MAX = 500;

function storedSeen(): Record<string, number> {
  try {
    return JSON.parse(localStorage.getItem(SEEN_KEY) ?? "{}") as Record<string, number>;
  } catch {
    return {};
  }
}

function saveSeen(): void {
  const keep = Object.entries(st.seen)
    .sort((a, b) => b[1] - a[1])
    .slice(0, SEEN_MAX);
  try {
    localStorage.setItem(SEEN_KEY, JSON.stringify(Object.fromEntries(keep)));
  } catch {}
}

export function markThreads(ids: string[], read: boolean) {
  const values: Record<string,number> = {};
  const visible = onScreen();
  for (const id of ids) {
    const s = st.sessions[id];
    if (!s || s.kind !== "agent" || (!read && visible.has(id))) continue;
    values[id] = s.lastActivity - (read ? 0 : 1);
  }
  setSt("seen", values);
  saveSeen();
}

export function phase(s: Session): Phase {
  const phase = phaseOf(s, st.live[s.id], st.seen[s.id]);
  return st.limited[s.id] && ["done","idle","background"].includes(phase) ? "limited" : phase;
}

/** The active thread and the tabs open in a pane beside it. */
export function onScreen(): Set<string> {
  if (st.view !== "terminal" || !st.active) return new Set();
  const l = windowLayout(layout());
  return new Set((l.zoom ? [l.active] : l.panes).map(k => compatible(st.active!, k) ? k : st.active!));
}

/** A session seen for the first time counts as looked at, so only what finishes after that is marked done. */
function trackSeen(): void {
  createRoot(() =>
    createEffect(() => {
      const shown = onScreen();
      const next: Record<string, number> = {};
      for (const s of Object.values(st.sessions)) {
        const was = st.seen[s.id];
        if (was === undefined || (shown.has(s.id) && was !== s.lastActivity)) next[s.id] = s.lastActivity;
      }
      if (!Object.keys(next).length) return;
      setSt("seen", next);
      saveSeen();
    }),
  );
}

/** Replaces what one machine's chats reported, as chat.statuses lists them; an older saturnd has no chat.statuses. */
async function loadLive(machine: string | null): Promise<void> {
  const limited = await callOn(machine, "chat.limited", {}).catch(() => []);
  setSt("limited", produce(flags => {
    for (const id of Object.keys(flags)) if (machineOf(id) === machine) delete flags[id];
    for (const id of limited) flags[id] = true;
  }));
  const list = await callOn(machine, "chat.statuses", {}).catch(() => []);
  setSt(
    produce((d) => {
      for (const id of Object.keys(d.live)) if ((d.owner[id] ?? null) === machine) delete d.live[id];
      for (const x of list) d.live[x.sessionId] = { busy: x.busy, background: x.background, approvals: x.approvals };
    }),
  );
}

export const [st, setSt] = createStore<State>({
  conn: "connecting",
  error: null,
  hello: null,
  projects: [],
  sessions: {},
  chats: {},
  limited: {},
  live: {},
  seen: storedSeen(),
  tabs: [],
  active: null,
  focusProject: null,
  view: "terminal",
  runs: {},
  repoCfg: {},
  usage: null,
  wiki: null,
  wikiRev: 0,
  plugins: null,
  forge: null,
  board: [],
  services: {},
  agents: [],
  providers: [],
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
  machines: {},
  owner: {},
  machinesOpen: false,
  bundledService: false,
  updatesOpen: false,
  updates: {},
  updatesUnsupported: {},
  uiStale: false,
  configured: [],
});

export function toggleInspector(): void {
  setSt("inspector", !st.inspector);
  try {
    localStorage.setItem(INSPECTOR_KEY, st.inspector ? "1" : "0");
  } catch {}
}

let client: SaturnClient | null = null;
const remotes = new Map<string, SaturnClient>();
const WIKI = "wiki";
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

/** The machine a session or project id belongs to, or null for the one Saturn connected to first. */
export function machineOf(id: string | null | undefined): string | null {
  return (id && st.owner[id]) || null;
}

export function machineName(id: string | null | undefined): string {
  return machineOf(id) ?? st.hello?.machine ?? "saturnd";
}

export function connOf(id: string | null | undefined): Conn {
  const m = machineOf(id);
  return m ? (st.machines[m]?.conn ?? "closed") : st.conn;
}

export function homeOf(id: string | null | undefined): string | undefined {
  const m = machineOf(id);
  return (m ? st.machines[m]?.hello : st.hello)?.home;
}

export function agentsOf(id: string | null | undefined): AgentDef[] {
  const m = machineOf(id);
  return m ? (st.machines[m]?.agents ?? []) : st.agents;
}

export function localProjects(): Project[] {
  return st.projects.filter((p) => !st.owner[p.id]);
}

const svcKey = (machine: string | null, cwd: string): string => (machine ? `${machine}:${cwd}` : cwd);

export function servicesOf(s: Session): ServicesState | undefined {
  return st.services[svcKey(machineOf(s.id), s.cwd)];
}

function route(params: unknown): string | null {
  const p = params as { id?: unknown; sessionId?: unknown; projectId?: unknown };
  for (const k of [p.id, p.sessionId, p.projectId]) if (typeof k === "string" && st.owner[k]) return st.owner[k];
  return null;
}

/** Follows an event from this machine's saturnd. */
export function listenOn<E extends EventName>(machine: string | null, event: E, fn: (data: Events[E]) => void): () => void {
  return (machine ? remotes.get(machine) : client)?.on(event, fn) ?? (() => {});
}

export function listen<E extends EventName>(event: E, fn: (data: Events[E]) => void): () => void {
  return client ? client.on(event, fn) : () => {};
}

/** Sends a request to the machine that owns the session or project it names. */
export function call<M extends Method>(method: M, params: Params<M>): Promise<Result<M>> {
  return callOn(route(params), method, params);
}

export async function callOn<M extends Method>(machine: string | null, method: M, params: Params<M>): Promise<Result<M>> {
  const c = machine ? remotes.get(machine) : client;
  if (!c) throw new Error(machine ? `${machine} is not connected` : "not connected");
  const r = await c.call(method, params);
  const made = r as { id?: unknown; projectId?: unknown; repos?: unknown } | null;
  if (machine && made && typeof made.id === "string" && (typeof made.projectId === "string" || Array.isArray(made.repos))) setSt("owner", made.id, machine);
  return r;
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
    const owner: Record<string, string> = {};
    for (const id of st.tabs) if (st.owner[id]) owner[id] = st.owner[id];
    localStorage.setItem(TABS_KEY, JSON.stringify({ tabs: st.tabs, active: st.active, owner }));
  } catch {}
}

/** Tabs on another machine stay until that machine has answered, so a slow connection doesn't close them. */
function restoreTabs(): void {
  try {
    const raw = localStorage.getItem(TABS_KEY);
    if (!raw) return;
    const v = JSON.parse(raw) as { tabs: string[]; active: string | null; owner?: Record<string, string> };
    const later = (id: string) => {
      const m = v.owner?.[id];
      return !!m && !!st.machines[m] && !st.machines[m].hello;
    };
    const tabs = v.tabs.filter((id) => st.sessions[id] || later(id));
    setSt(
      produce((d) => {
        for (const id of tabs) if (v.owner?.[id]) d.owner[id] = v.owner[id];
        d.tabs = tabs;
        d.active = v.active && tabs.includes(v.active) ? v.active : (tabs[0] ?? null);
      }),
    );
  } catch {}
}

async function loadAll(): Promise<void> {
  const [hello, projects, sessions, wiki] = await Promise.all([call("hello", {}), call("projects.list", {}), call("sessions.list", {}), call("wiki.status", {})]);
  // Listing agents runs each one to see what it has, which takes seconds; projects and sessions show without waiting.
  void call("agents.list", {}).then(
    (agents) => setSt("agents", agents),
    () => {},
  );
  void call("forge.get", {}).then(
    (f) => setSt("forge", reconcile(f)),
    () => {},
  );
  void call("keys.get", {}).then(
    (k) => setSt("keys", k),
    () => {},
  );
  void call("plugins.get", {}).then(
    (p) => setSt("plugins", p),
    () => {},
  );
  void call("machines.list", {}).then(syncMachines, () => {});
  void call("app.get", {}).then(
    (a) => receivePrefs(a, (patch) => call("app.set", { patch })),
    () => {},
  );
  loadBoard();
  void loadLive(null);
  const map: Record<string, Session> = {};
  for (const s of Object.values(st.sessions)) if (st.owner[s.id]) map[s.id] = s;
  for (const s of sessions) map[s.id] = s;
  const was = st.hello?.commit;
  if (was && hello.commit && was !== hello.commit) {
    if (reloadOnUpdate) location.reload();
    else setSt("uiStale", true);
  }
  void loadUpdate("");
  setSt({ hello, projects: [...projects, ...st.projects.filter((p) => st.owner[p.id])], wiki, error: null });
  setSt(
    produce((d) => {
      for (const id of Object.keys(d.chats)) if (!d.owner[id]) delete d.chats[id];
    }),
  );
  setSt("sessions", reconcile(map));
  if (!st.tabs.length) restoreTabs();
  setSt("tabs", (t) => t.filter((id) => st.sessions[id] || st.owner[id]));
  if (st.active && !st.sessions[st.active]) setSt("active", st.tabs[0] ?? null);
  if (!st.tabs.length) {
    const latest = sessions.filter((s) => s.status !== "exited" && !ownerOf(s.id)).sort((a, b) => b.lastActivity - a.lastActivity)[0];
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

function receiveUsage(machine: string | null, u: Usage) {
  recordPlans(u.plans, machine);
  if (machine) setSt("machines", machine, "usage", u);
  else setSt("usage", u);
}

export async function refreshUsage(refresh: boolean): Promise<void> {
  const u = await call("usage.get", { refresh }).catch(() => null);
  if (u) receiveUsage(null, u);
}

export async function init(): Promise<void> {
  const host = window.saturnHost;
  if (!host) {
    setSt({ conn: "closed", error: "Saturn must run inside the desktop app." });
    return;
  }
  const c = await host.connection();
  setSt("bundledService", !!host.desktopUpdates && c.local && c.bundled !== false);
  localUrl = c.url;
  localToken = c.token;
  if (c.error) setSt("error", c.error);
  client = new SaturnClient(c.url, c.token, true);
  client.onState((s) => {
    setSt("conn", s);
    if (s === "open") void loadAll().catch((e: Error) => setSt("error", e.message));
  });
  wire(client, null);
  trackSeen();
  for (const m of c.machines ?? []) if (m.url !== c.url) connectRemote(m);
  await client.connect().catch((e: Error) => setSt("error", e.message));
  setInterval(() => {
    if (st.conn === "open") void refreshUsage(false);
    for (const [name, m] of Object.entries(st.machines)) if (m.conn === "open") void remoteUsage(name);
  }, 60_000);
}

/** Events look the same from every machine; only this one's wiki, board, forge and keys are shown. */
function wire(c: SaturnClient, machine: string | null): void {
  c.on("pty.data", ({ id, data }) => ptyListeners.get(id)?.(data));
  c.on("pty.exit", ({ id }) => exitListeners.get(id)?.());
  c.on("session.changed", (s) => {
    if (s.archived) {
      setSt(
        produce((d) => {
          delete d.sessions[s.id];
          delete d.live[s.id];
          delete d.seen[s.id];
        }),
      );
      saveSeen();
      closeTab(s.id);
      return;
    }
    if (machine) setSt("owner", s.id, machine);
    setSt("sessions", s.id, reconcile(s));
  });
  c.on("chat.limited", x => setSt("limited", x.sessionId, x.limited));
  c.on("chat.reset", (x) => {
    setSt("chats", x.sessionId, reconcile(x));
    setSt("live", x.sessionId, { busy: x.busy, background: x.background, approvals: x.approvals });
  });
  c.on("chat.item", ({ sessionId, item }) => {
    observePrompt(sessionId,item);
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
  c.on("chat.delta", ({ sessionId, itemId, text }) => {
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
  c.on("chat.suggestion", ({ sessionId, enabled, text }) => {
    if (st.chats[sessionId]) setSt("chats", sessionId, { suggestions: enabled, suggestion: text });
  });
  c.on("chat.status", ({ sessionId, busy, background, approvals }) => {
    if(!busy)finishTurn(sessionId);
    if (st.chats[sessionId]) setSt("chats", sessionId, { busy, background, approvals, ...(busy ? { suggestion: null } : {}) });
    setSt("live", sessionId, { busy, background, approvals });
  });
  c.on("project.changed", (p) => {
    if (machine && p.id === WIKI) return;
    if (machine) setSt("owner", p.id, machine);
    setSt("projects", (list) => (list.some((x) => x.id === p.id) ? list.map((x) => (x.id === p.id ? p : x)) : [...list, p]));
  });
  c.on("project.removed", ({ id }) => {
    if (machineOf(id) === machine) setSt("projects", (list) => list.filter((x) => x.id !== id));
  });
  c.on("test.changed", (r) => setSt("runs", r.sessionId, (list = []) => [r, ...list.filter((x) => x.id !== r.id)].slice(0, 50)));
  c.on("services.changed", (sv) => setSt("services", svcKey(machine, sv.cwd), reconcile(sv)));
  c.on("session.settled", (e) => {
    if (e.error) toast(`Summary failed: ${e.error}`, "error");
    else if (e.summarized) toast("Settle summary written");
  });
  c.on("update.changed", (u) => setSt("updates", machine ?? "", reconcile(u)));
  if (machine) {
    c.on("usage.changed", (u) => receiveUsage(machine, u));
    return;
  }
  c.on("usage.changed", (u) => receiveUsage(null, u));
  c.on("wiki.changed", (w) => setSt("wiki", w));
  c.on("wiki.pages", () => setSt("wikiRev", (n) => n + 1));
  c.on("plugins.changed", (p) => setSt("plugins", p));
  c.on("board.changed", () => loadBoard());
  c.on("forge.changed", (f) => {
    setSt("forge", reconcile(f));
    if (!f.loading) loadBoard();
  });
  c.on("keys.changed", (k) => setSt("keys", k));
  c.on("agents.changed", (a) => setSt("agents", a));
  c.on("providers.changed", (e) => setSt("providers", reconcile(e.providers)));
  c.on("app.changed", (a) => receivePrefs(a));
  c.on("machines.changed", syncMachines);
}

let localUrl = "";
let localToken: string | null = null;

/** Puts this machine under [machines] on the one at url, so that one shows this one's projects and sessions too. */
export async function addBack(url: string, token: string): Promise<void> {
  const me = st.hello?.machine;
  if (!me || !localToken) throw new Error("not connected to this machine's saturnd");
  const self = await callOn(null, "pair.link", {});
  if (self.localOnly) throw new Error(`saturnd here only listens on ${self.url}. Set host under [daemon] in config.toml.`);
  const c = new SaturnClient(url, token, false);
  try {
    await c.connect();
    await c.call("machines.add", { name: me, url: self.url, token: localToken });
  } finally {
    c.close();
  }
}

const used = new Map<string, RemoteInfo>();
const fromConfig = new Set<string>();

/** Brings the connections in line with [machines] in this machine's config.toml: new ones connect, changed ones
 * reconnect, and removed ones go away with their projects, sessions and tabs. */
function syncMachines(list: MachineInfo[]): void {
  const names = new Set(list.map((m) => m.name));
  for (const name of fromConfig) if (!names.has(name)) dropRemote(name);
  fromConfig.clear();
  setSt(
    "configured",
    list.map((m) => m.name),
  );
  for (const m of list) {
    if (m.url === localUrl) continue;
    fromConfig.add(m.name);
    const was = used.get(m.name);
    if (was && was.url === m.url && was.token === m.token) {
      if (m.icon) setDefaultIcon(m.name, m.icon);
      continue;
    }
    if (was) dropRemote(m.name);
    connectRemote(m);
  }
}

function dropRemote(name: string): void {
  remotes.get(name)?.close();
  remotes.delete(name);
  used.delete(name);
  setSt(
    produce((d) => {
      d.projects = d.projects.filter((p) => d.owner[p.id] !== name);
      for (const [id, m] of Object.entries(d.owner)) {
        if (m !== name) continue;
        delete d.owner[id];
        delete d.sessions[id];
        delete d.chats[id];
        delete d.live[id];
      }
      d.tabs = d.tabs.filter((id) => d.sessions[id]);
      if (d.active && !d.tabs.includes(d.active)) d.active = d.tabs[0] ?? null;
      delete d.machines[name];
    }),
  );
}

function connectRemote(m: RemoteInfo): void {
  used.set(m.name, m);
  setSt("machines", m.name, { name: m.name, url: m.url, conn: "connecting", error: m.error, hello: null, usage: null, agents: [] });
  if (m.icon) setDefaultIcon(m.name, m.icon);
  if (!m.token) {
    setSt("machines", m.name, { conn: "closed", error: m.error ?? `No token. Set token or token_file under [machines.${m.name}].` });
    return;
  }
  const c = new SaturnClient(m.url, m.token, true);
  remotes.set(m.name, c);
  c.onState((s) => {
    if (remotes.get(m.name) !== c) return;
    setSt("machines", m.name, "conn", s);
    if (s === "open") void loadRemote(m.name).catch((e: Error) => setSt("machines", m.name, "error", e.message));
  });
  wire(c, m.name);
  void c.connect().catch((e: Error) => setSt("machines", m.name, "error", e.message));
}

async function loadRemote(name: string): Promise<void> {
  const connection = remotes.get(name);
  const [hello, projects, sessions] = await Promise.all([callOn(name, "hello", {}), callOn(name, "projects.list", {}), callOn(name, "sessions.list", {})]);
  if (remotes.get(name) !== connection) return;
  void callOn(name, "agents.list", {}).then(
    (agents) => remotes.get(name) === connection && st.machines[name] && setSt("machines", name, "agents", agents),
    () => {},
  );
  const ps = projects.filter((p) => p.id !== WIKI);
  const keep = new Set([...ps.map((p) => p.id), ...sessions.map((s) => s.id)]);
  setSt(
    produce((d) => {
      d.machines[name].hello = hello;
      d.machines[name].error = null;
      for (const [id, m] of Object.entries(d.owner)) {
        if (m !== name || keep.has(id)) continue;
        delete d.owner[id];
        delete d.sessions[id];
      }
      for (const id of keep) d.owner[id] = name;
      d.projects = [...d.projects.filter((p) => d.owner[p.id] !== name), ...ps];
      d.tabs = d.tabs.filter((id) => d.owner[id] !== name || keep.has(id));
      if (d.active && !d.tabs.includes(d.active)) d.active = d.tabs[0] ?? null;
    }),
  );
  for (const s of sessions) setSt("sessions", s.id, reconcile(s));
  // Keep the last transcript available offline. Reconcile cached remote chats
  // with the daemon once its session ownership is known again.
  for (const id of Object.keys(st.chats)) {
    if (keep.has(id) && st.sessions[id]?.view === "chat") void loadChat(id);
  }
  void loadLive(name);
  void remoteUsage(name);
  void loadUpdate(name);
}

/** The UI reloads by itself when saturnd comes back with a new build after an update started here. */
let reloadOnUpdate = false;

export function machineKey(key: string): string | null {
  return key === "" ? null : key;
}

export async function loadUpdate(key: string, opts: { check?: boolean; channel?: string } = {}): Promise<void> {
  try {
    const u = await callOn(machineKey(key), "update.status", opts);
    setSt("updates", key, reconcile(u));
    setSt("updatesUnsupported", key, false);
  } catch (e) {
    if (/unknown method/.test((e as Error).message)) setSt("updatesUnsupported", key, true);
    else if (opts.check || opts.channel) throw e;
  }
}

export async function startUpdate(key: string, how: { rollback?: boolean } = {}): Promise<void> {
  const u = how.rollback ? await callOn(machineKey(key), "update.rollback", {}) : await callOn(machineKey(key), "update.run", {});
  if (key === "") reloadOnUpdate = true;
  setSt("updates", key, reconcile(u));
}

export async function updateAgent(key: string, name: string): Promise<void> {
  setSt("updates", key, reconcile(await callOn(machineKey(key), "update.agent", { name })));
}

/** Updates that can be installed from here: Saturn itself and agent CLIs that update themselves. */
export function updatesAvailable(): number {
  let n = 0;
  for (const u of Object.values(st.updates)) {
    if (u.available) n++;
    n += u.agents.filter((a) => a.available && (a.method === "self" || a.method === "npm")).length;
  }
  return n;
}

async function remoteUsage(name: string): Promise<void> {
  const u = await callOn(name, "usage.get", { refresh: false }).catch(() => null);
  if (u) receiveUsage(name, u);
}

/** Streamed items are nearly always at the end. */
function indexOf(list: ChatItem[], id: string): number {
  for (let i = list.length - 1; i >= 0; i--) if (list[i].id === id) return i;
  return -1;
}

const loadingChats = new Map<string, Promise<void>>();

/** Concurrent loads of one chat share a request, since several views may ask for it before the first answer. */
export function loadChat(id: string): Promise<void> {
  const pending = loadingChats.get(id);
  if (pending) return pending;
  const load = call("chat.get", { id })
    .then((c) => {
      setSt("chats", id, reconcile(c));
      setSt("live", id, { busy: c.busy, background: c.background, approvals: c.approvals });
    })
    .catch((e: Error) => toast(e.message, "error"))
    .finally(() => loadingChats.delete(id));
  loadingChats.set(id, load);
  return load;
}

/** ACP agents can only be opened in their CLI when their config says how. */
export function canSwitch(s: Session | undefined): boolean {
  return !!s?.driver && !!s.ref && (s.driver !== "acp" || !!agentsOf(s.id).find((a) => a.name === s.agent)?.resume);
}

export async function switchView(id: string, view?: SessionView): Promise<void> {
  const s = st.sessions[id];
  if (!canSwitch(s)) {
    toast(
      s?.view === "chat"
        ? "This agent has no command to open its conversation in a terminal"
        : "Switching to chat needs a Claude Code or Codex conversation running in this terminal",
      "error",
    );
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
  if (sv) setSt("services", svcKey(machineOf(sessionId), sv.cwd), reconcile(sv));
  return sv;
}

export function activeSession(): Session | null {
  const id = focusedId();
  return id ? st.sessions[id] ?? null : null;
}

/** The outer session owns the layout. Tools act on its focused chat or terminal. */
export function focusedId(): string | null {
  const root = st.active;
  const key = layout(root).active;
  return root && compatible(root, key) ? key : root;
}

export function currentProject(): Project | null {
  const s = activeSession();
  const find = (id?: string | null) => st.projects.find((p) => p.id === id);
  // An orchestrator's thread belongs to no project.
  return find(st.view === "project" ? st.focusProject : s?.projectId) ?? find(st.focusProject) ?? st.projects.find((p) => p.id !== "wiki") ?? st.projects[0] ?? null;
}

export function openSession(id: string): void {
  const owner = ownerOf(id);
  if (owner) {
    reveal(owner, id);
    id = owner;
  }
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
  saveTabs();
}

export async function stopSession(id: string): Promise<void> {
  await attempt(call("sessions.kill", { id }));
}

export async function restartSession(id: string): Promise<void> {
  await attempt(call("sessions.restart", { id }));
}

export async function archiveSession(id: string): Promise<void> {
  const s = st.sessions[id];
  const working = s && ["working", "approval", "question"].includes(phase(s));
  if (working && prefs().confirm_archive) {
    const yes = await confirmSheet({
      title: "Archive a running session?",
      body: `${s.title} is still running. Archiving stops it. Find it in thread history afterwards.`,
      ok: "Archive",
      danger: true,
    });
    if (!yes) return;
  }
  const archived = await attempt(call("sessions.archive", { id, archived: true }));
  if (!archived) return;
  closeTab(id);
  offerUndo("Archived", () => reopen(archived));
}

export function renameSession(id: string): void {
  if (!ownerOf(id) && layout(id).active !== "main") reveal(id, "main");
  openSession(id);
  setSt("renaming", id);
}

export async function removeProject(id: string): Promise<void> {
  const p = st.projects.find((x) => x.id === id);
  if (!p) return;
  const where = machineOf(id) ? ` on ${machineOf(id)}` : "";
  const yes = await confirmSheet({
    title: `Remove ${p.name}?`,
    body: `Saturn stops and archives its sessions${where}. The folders on disk are left alone, and you can add them again later.`,
    ok: "Remove",
    danger: true,
  });
  if (!yes) return;
  if ((await attempt(call("projects.remove", { id }))) === undefined) return;
  if (st.focusProject === id) setSt("focusProject", null);
  toast(`Removed ${p.name}`);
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
  const m = machineOf(id);
  const [runs, cfg] = await Promise.all([
    callOn(m, "tests.list", { sessionId: id }).catch(() => []),
    callOn(m, "config.repo", { projectId: s.projectId, repo: s.repo, branch: s.branch ?? undefined }).catch(() => null),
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
      agent: s.kind === "agent" && agentsOf(s.id).some((a) => a.name === s.agent) ? s.agent : null,
      model: s.kind === "agent" ? s.model : null,
      prompt: `Continue the work from the settled session "${s.title}". Its summary is attached; read it first.\n\n`,
      attachments: [{ kind: "file", label: `Settled: ${s.title}`, value: s.summaryPath }],
    },
    composer: true,
    palette: false,
  });
}
