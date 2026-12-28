import { useSyncExternalStore } from "react";
import { AppState } from "react-native";
import { SaturnClient } from "@saturn/protocol/client";
import type { ClientState } from "@saturn/protocol/client";
import type {
  HubEnvironment,
  EventName,
  Events,
  AgentDef,
  AppConfig,
  ChatApproval,
  ChatItem,
  ChatState,
  Hello,
  Method,
  Params,
  Project,
  Result,
  Session,
} from "@saturn/protocol";
import { loadPairings, savePairings } from "./pairing.ts";
import type { Pairing } from "./pairing.ts";

/** Busy and approvals come for every chat session, also ones whose conversation is not loaded. */
export interface Live {
  busy: boolean;
  background?: number;
  approvals: ChatApproval[];
}

export interface Machine {
  pairing: Pairing;
  via?: { hub: string; environment: string };
  conn: ClientState;
  error: string | null;
  hello: Hello | null;
  boardRevision?: number;
  projects: Project[];
  sessions: Record<string, Session>;
  agents: AgentDef[];
  app: AppConfig;
  chats: Record<string, ChatState>;
  live: Record<string, Live>;
}

export interface State {
  loaded: boolean;
  machines: Record<string, Machine>;
}

let state: State = { loaded: false, machines: {} };
const listeners = new Set<() => void>();
const clients = new Map<string, SaturnClient>();

function set(next: State): void {
  state = next;
  for (const l of listeners) l();
}

function patch(name: string, fn: (m: Machine) => Partial<Machine>): void {
  const m = state.machines[name];
  if (m) set({ ...state, machines: { ...state.machines, [name]: { ...m, ...fn(m) } } });
}

export function getState(): State {
  return state;
}

export function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

export function useStore<T>(pick: (s: State) => T): T {
  return useSyncExternalStore(subscribe, () => pick(state));
}

export function call<M extends Method>(machine: string, method: M, params: Params<M>): Promise<Result<M>> {
  const via = state.machines[machine]?.via;
  if (via && state.machines[machine].conn !== "open") return Promise.reject(new Error(`${machine} is offline`));
  const c = clients.get(via?.hub ?? machine);
  if (via && c) return c.call("hub.call", { name: via.environment, method, params }) as Promise<Result<M>>;
  return c ? c.call(method, params) : Promise.reject(new Error(`${machine} is not paired`));
}

function blank(p: Pairing): Machine {
  return { pairing: p, conn: "closed", error: null, hello: null, projects: [], sessions: {}, agents: [], app: {}, chats: {}, live: {} };
}

export async function start(): Promise<void> {
  const list = await loadPairings();
  set({ loaded: true, machines: Object.fromEntries(list.map((p) => [p.name, blank(p)])) });
  for (const p of list) connect(p.name);
  // A phone suspends apps in the background, so the sockets go then and come back, with fresh state, when it is opened.
  AppState.addEventListener("change", (s) => {
    if (s === "active") for (const name of Object.keys(state.machines)) if (!clients.has(name)) connect(name);
    if (s === "background") for (const name of [...clients.keys()]) disconnect(name);
  });
}

// Derived environments never receive or persist a machine token. Their event
// handlers live only as long as their parent connection.
const unlisten = new Map<string, () => void>();
function removeRoutes(hub: string, keep: string[] = []) {
  const machines = { ...state.machines };
  for (const [name, m] of Object.entries(machines)) {
    if (m.via?.hub !== hub || keep.includes(m.via.environment)) continue;
    loads.delete(name);
    unlisten.get(name)?.();
    unlisten.delete(name);
    delete machines[name];
  }
  set({ ...state, machines });
}
function pairings() {
  return Object.values(state.machines)
    .filter((m) => !m.via)
    .map((m) => m.pairing);
}
function discover(c: SaturnClient, hub: string, envs: HubEnvironment[]) {
  if (clients.get(hub) !== c || c.state !== "open") return;
  removeRoutes(
    hub,
    envs.map((x) => x.name),
  );
  for (const env of envs) {
    const name = hub + " › " + env.name;
    const present = state.machines[name];
    if (present && !present.via) continue;
    if (!present) {
      const m = blank({ name, url: "Via " + hub, token: "" });
      m.via = { hub, environment: env.name };
      set({ ...state, machines: { ...state.machines, [name]: m } });
      unlisten.set(name, wire(c, name, env.name));
    }
    routeState(hub, env);
  }
}
function routeState(hub: string, env: HubEnvironment) {
  const name = hub + " › " + env.name;
  const m = state.machines[name];
  if (m?.via?.hub !== hub || (m.conn === "open") === env.online) return;
  patch(name, () => ({ conn: env.online ? "open" : "closed", error: null, live: {}, ...(env.online ? { chats: {} } : {}) }));
  if (env.online) void load(name);
}

function connect(name: string): void {
  const m = state.machines[name];
  if (!m || m.via) return;
  const c = new SaturnClient(m.pairing.url, m.pairing.token);
  clients.set(name, c);
  wire(c, name);
  c.on("hub.environments", (envs) => discover(c, name, envs));
  c.on("hub.connection", (env) => {
    if (clients.get(name) === c) routeState(name, env);
  });
  c.onState((conn) => {
    if (clients.get(name) !== c) return;
    patch(name, () => ({ conn, live: {}, ...(conn === "open" ? { chats: {} } : {}) }));
    if (conn === "open") {
      void load(name);
      // Older daemons support direct pairing only.
      void c
        .call("hub.environments", {})
        .then((envs) => discover(c, name, envs))
        .catch(() => {});
    } else for (const [id, m] of Object.entries(state.machines)) if (m.via?.hub === name) patch(id, () => ({ conn: "closed", live: {} }));
  });
  c.connect().catch((e: Error) => clients.get(name) === c && patch(name, () => ({ error: e.message })));
}

function disconnect(name: string): void {
  const c = clients.get(name);
  loads.delete(name);
  clients.delete(name);
  removeRoutes(name);
  c?.close();
  patch(name, () => ({ conn: "closed", live: {} }));
}

/** What was loaded before a reconnect may be stale, so chats are dropped and load again when shown. */
const loads = new Map<string, symbol>();
async function load(name: string): Promise<void> {
  const request = Symbol();
  loads.set(name, request);
  const current = () => loads.get(name) === request && state.machines[name]?.conn === "open";
  // A slow provider probe should never hold up the sessions list.
  void call(name, "agents.list", {}).then((agents) => {
    if (current()) patch(name, () => ({ agents }));
  }).catch(() => {});
  try {
    const [hello, projects, sessions, app, statuses] = await Promise.all([
      call(name, "hello", {}),
      call(name, "projects.list", {}),
      call(name, "sessions.list", {}),
      call(name, "app.get", {}),
      // An older saturnd has no chat.statuses; its chats show as idle until they report.
      call(name, "chat.statuses", {}).catch(() => []),
    ]);
    if (!current()) return;
    const live = Object.fromEntries(statuses.map((x) => [x.sessionId, { busy: x.busy, background: x.background, approvals: x.approvals }]));
    patch(name, () => ({ hello, projects, sessions: Object.fromEntries(sessions.map((s) => [s.id, s])), app, chats: {}, live, error: null }));
  } catch (e) {
    if (current()) patch(name, () => ({ error: (e as Error).message }));
  }
}

export function reload(): Promise<void[]> {
  return Promise.all(Object.keys(state.machines).map((n) => (state.machines[n].conn === "open" ? load(n) : Promise.resolve())));
}

export async function loadChat(name: string, id: string): Promise<void> {
  const generation = loads.get(name);
  const chat = await call(name, "chat.get", { id });
  if (generation !== loads.get(name) || state.machines[name]?.conn !== "open") return;
  patch(name, (m) => ({ chats: { ...m.chats, [id]: chat }, live: { ...m.live, [id]: { busy: chat.busy, background: chat.background, approvals: chat.approvals } } }));
}

function editItems(name: string, id: string, fn: (items: ChatItem[]) => ChatItem[] | null): void {
  patch(name, (m) => {
    const chat = m.chats[id];
    const items = chat && fn(chat.items);
    return items ? { chats: { ...m.chats, [id]: { ...chat, items } } } : {};
  });
}

/** Streamed items are nearly always at the end. */
function indexOf(list: ChatItem[], id: string): number {
  for (let i = list.length - 1; i >= 0; i--) if (list[i].id === id) return i;
  return -1;
}

function wire(c: SaturnClient, name: string, remote?: string): () => void {
  const cleanups: (() => void)[] = [];
  function on<E extends EventName>(event: E, fn: (v: Events[E]) => void) {
    cleanups.push(
      remote
        ? c.on("hub.event", (m) => {
            if (m.name === remote && m.event === event) fn(m.data as Events[E]);
          })
        : c.on(event, fn),
    );
  }
  on("session.changed", (s) =>
    patch(name, (m) => {
      const sessions = { ...m.sessions };
      // Switching back to an agent that has a thread sends no chat.reset, so its chat loads again when shown.
      const switched = m.sessions[s.id] && m.sessions[s.id].agent !== s.agent;
      if (s.archived) delete sessions[s.id];
      else sessions[s.id] = s;
      if (!switched || !m.chats[s.id]) return { sessions };
      const chats = { ...m.chats };
      delete chats[s.id];
      return { sessions, chats };
    }),
  );
  on("session.removed", ({ id }) =>
    patch(name, (m) => {
      const sessions = { ...m.sessions };
      delete sessions[id];
      return { sessions };
    }),
  );
  on("board.changed", () => patch(name, m => ({ boardRevision: (m.boardRevision ?? 0) + 1 })));
  on("project.changed", (p) =>
    patch(name, (m) => ({ projects: m.projects.some((x) => x.id === p.id) ? m.projects.map((x) => (x.id === p.id ? p : x)) : [...m.projects, p] })),
  );
  on("project.removed", ({ id }) => patch(name, (m) => ({ projects: m.projects.filter((x) => x.id !== id) })));
  on("app.changed", (app) => patch(name, () => ({ app })));
  on("chat.reset", (chat) =>
    patch(name, (m) => ({
      chats: m.chats[chat.sessionId] ? { ...m.chats, [chat.sessionId]: chat } : m.chats,
      live: { ...m.live, [chat.sessionId]: { busy: chat.busy, background: chat.background, approvals: chat.approvals } },
    })),
  );
  on("chat.suggestion", ({ sessionId, enabled, text }) =>
    patch(name, (m) => ({
      chats: m.chats[sessionId] ? { ...m.chats, [sessionId]: { ...m.chats[sessionId], suggestions: enabled, suggestion: text } } : m.chats,
    })),
  );
  on("chat.status", ({ sessionId, busy, background, approvals }) =>
    patch(name, (m) => ({
      live: { ...m.live, [sessionId]: { busy, background, approvals } },
      chats: m.chats[sessionId] ? { ...m.chats, [sessionId]: { ...m.chats[sessionId], busy, background, approvals, ...(busy ? { suggestion: null } : {}) } } : m.chats,
    })),
  );
  on("chat.item", ({ sessionId, item }) =>
    editItems(name, sessionId, (items) => {
      const i = indexOf(items, item.id);
      return i < 0 ? [...items, item] : items.map((x, j) => (j === i ? item : x));
    }),
  );
  on("chat.delta", ({ sessionId, itemId, text }) =>
    editItems(name, sessionId, (items) => {
      const i = indexOf(items, itemId);
      if (i < 0) return null;
      const it = items[i];
      const next: ChatItem = it.kind === "tool" ? { ...it, output: (it.output ?? "") + text } : "text" in it ? { ...it, text: it.text + text } : it;
      return items.map((x, j) => (j === i ? next : x));
    }),
  );
  return () => cleanups.forEach((off) => off());
}

/** Saves a machine under the name its saturnd gives, replacing an earlier pairing with that name. */
export async function pair(url: string, token: string): Promise<string> {
  const probe = new SaturnClient(url, token, false);
  try {
    await probe.connect();
    const hello = await probe.call("hello", {});
    const p: Pairing = { name: hello.machine, url, token };
    disconnect(p.name);
    const rest = pairings().filter((x) => x.name !== p.name);
    await savePairings([...rest, p]);
    set({ ...state, machines: { ...state.machines, [p.name]: blank(p) } });
    connect(p.name);
    return p.name;
  } finally {
    probe.close();
  }
}

export async function unpair(name: string): Promise<void> {
  disconnect(name);
  const machines = { ...state.machines };
  delete machines[name];
  await savePairings(pairings().filter((p) => p.name !== name));
  set({ ...state, machines });
}
