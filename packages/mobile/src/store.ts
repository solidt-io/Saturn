import { useSyncExternalStore } from "react";
import { AppState } from "react-native";
import { SaturnClient } from "@saturn/protocol/client";
import type { ClientState } from "@saturn/protocol/client";
import type { AgentDef, AppConfig, ChatApproval, ChatItem, ChatState, Hello, Method, Params, Project, Result, Session } from "@saturn/protocol";
import { loadPairings, savePairings } from "./pairing.ts";
import type { Pairing } from "./pairing.ts";

/** Busy and approvals come for every chat session, also ones whose conversation is not loaded. */
export interface Live {
  busy: boolean;
  approvals: ChatApproval[];
}

export interface Machine {
  pairing: Pairing;
  conn: ClientState;
  error: string | null;
  hello: Hello | null;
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
  const c = clients.get(machine);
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

function connect(name: string): void {
  const m = state.machines[name];
  if (!m) return;
  const c = new SaturnClient(m.pairing.url, m.pairing.token);
  clients.set(name, c);
  wire(c, name);
  c.onState((conn) => {
    if (clients.get(name) !== c) return;
    patch(name, () => ({ conn }));
    if (conn === "open") void load(name);
  });
  c.connect().catch((e: Error) => clients.get(name) === c && patch(name, () => ({ error: e.message })));
}

function disconnect(name: string): void {
  const c = clients.get(name);
  clients.delete(name);
  c?.close();
  patch(name, () => ({ conn: "closed" }));
}

/** What was loaded before a reconnect may be stale, so chats are dropped and load again when shown. */
async function load(name: string): Promise<void> {
  try {
    const [hello, projects, sessions, agents, app, statuses] = await Promise.all([
      call(name, "hello", {}),
      call(name, "projects.list", {}),
      call(name, "sessions.list", {}),
      call(name, "agents.list", {}),
      call(name, "app.get", {}),
      // An older saturnd has no chat.statuses; its chats show as idle until they report.
      call(name, "chat.statuses", {}).catch(() => []),
    ]);
    const live = Object.fromEntries(statuses.map((x) => [x.sessionId, { busy: x.busy, approvals: x.approvals }]));
    patch(name, () => ({ hello, projects, sessions: Object.fromEntries(sessions.map((s) => [s.id, s])), agents, app, chats: {}, live, error: null }));
  } catch (e) {
    patch(name, () => ({ error: (e as Error).message }));
  }
}

export function reload(): Promise<void[]> {
  return Promise.all(Object.keys(state.machines).map((n) => (state.machines[n].conn === "open" ? load(n) : Promise.resolve())));
}

export async function loadChat(name: string, id: string): Promise<void> {
  const chat = await call(name, "chat.get", { id });
  patch(name, (m) => ({ chats: { ...m.chats, [id]: chat }, live: { ...m.live, [id]: { busy: chat.busy, approvals: chat.approvals } } }));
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

function wire(c: SaturnClient, name: string): void {
  c.on("session.changed", (s) =>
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
  c.on("session.removed", ({ id }) =>
    patch(name, (m) => {
      const sessions = { ...m.sessions };
      delete sessions[id];
      return { sessions };
    }),
  );
  c.on("project.changed", (p) => patch(name, (m) => ({ projects: m.projects.some((x) => x.id === p.id) ? m.projects.map((x) => (x.id === p.id ? p : x)) : [...m.projects, p] })));
  c.on("project.removed", ({ id }) => patch(name, (m) => ({ projects: m.projects.filter((x) => x.id !== id) })));
  c.on("app.changed", (app) => patch(name, () => ({ app })));
  c.on("chat.reset", (chat) =>
    patch(name, (m) => ({
      chats: m.chats[chat.sessionId] ? { ...m.chats, [chat.sessionId]: chat } : m.chats,
      live: { ...m.live, [chat.sessionId]: { busy: chat.busy, approvals: chat.approvals } },
    })),
  );
  c.on("chat.status", ({ sessionId, busy, approvals }) =>
    patch(name, (m) => ({
      live: { ...m.live, [sessionId]: { busy, approvals } },
      chats: m.chats[sessionId] ? { ...m.chats, [sessionId]: { ...m.chats[sessionId], busy, approvals } } : m.chats,
    })),
  );
  c.on("chat.item", ({ sessionId, item }) =>
    editItems(name, sessionId, (items) => {
      const i = indexOf(items, item.id);
      return i < 0 ? [...items, item] : items.map((x, j) => (j === i ? item : x));
    }),
  );
  c.on("chat.delta", ({ sessionId, itemId, text }) =>
    editItems(name, sessionId, (items) => {
      const i = indexOf(items, itemId);
      if (i < 0) return null;
      const it = items[i];
      const next: ChatItem = it.kind === "tool" ? { ...it, output: (it.output ?? "") + text } : "text" in it ? { ...it, text: it.text + text } : it;
      return items.map((x, j) => (j === i ? next : x));
    }),
  );
}

/** Saves a machine under the name its saturnd gives, replacing an earlier pairing with that name. */
export async function pair(url: string, token: string): Promise<string> {
  const probe = new SaturnClient(url, token, false);
  try {
    await probe.connect();
    const hello = await probe.call("hello", {});
    const p: Pairing = { name: hello.machine, url, token };
    disconnect(p.name);
    const rest = Object.values(state.machines)
      .map((m) => m.pairing)
      .filter((x) => x.name !== p.name);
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
  await savePairings(Object.values(machines).map((m) => m.pairing));
  set({ ...state, machines });
}
