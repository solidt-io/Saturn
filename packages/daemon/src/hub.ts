import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import type {
  ChatItem,
  ChatState,
  DocLibrary,
  DocRequest,
  HubBoard,
  HubEnvironment,
  HubSettings,
  MachineInfo,
  PushNote,
} from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import type { SaturnPaths } from "./home.ts";
import { HubStore, openHubDatabase } from "./hubdb.ts";
import { asNote, type PushService } from "./push.ts";
import type { Database } from "bun:sqlite";

const RELAY_METHODS = new Set([
  "hello",
  "projects.list",
  "projects.create",
  "board.list",
  "board.get",
  "board.create",
  "board.update",
  "board.subtask",
  "forge.get",
  "forge.detail",
  "forge.patch",
  "forge.reviewerCandidates",
  "forge.setReviewers",
  "forge.approve",
  "forge.list",
  "composer.pulls",
  "forge.view",
  "forge.merge",
  "forge.close",
  "forge.reopen",
  "forge.comment",
  "forge.issue_create",
  "forge.clone",
  "sessions.list",
  "sessions.view",
  "agents.list",
  "app.get",
  "chat.get",
  "chat.suggestions",
  "chat.statuses",
  "chat.send",
  "chat.approve",
  "chat.answer",
  "chat.interrupt",
  "chat.branch",
  "chat.access",
  "chat.effort",
  "images.get",
  "images.file",
  "compose.start",
  "compose.preview",
  "voice.transcribe",
  "voice.models.list",
  "voice.models.download",
  "voice.models.select",
  "voice.models.remove",
  "design.proposals",
  "design.preview",
  "design.dismiss",
  "design.history",
  "design.read",
  "design.save",
  "usage.get",
  "usage.spend",
]);

const RELAY_EVENTS = [
  "session.changed",
  "session.removed",
  "board.changed",
  "project.changed",
  "project.removed",
  "app.changed",
  "chat.reset",
  "chat.suggestion",
  "chat.item",
  "chat.delta",
  "chat.status",
] as const;

type Link = {
  name: string;
  url: string;
  token: string;
  key: string;
  client: SaturnClient;
  offs: Array<() => void>;
};

type Emit = (event: string, data: unknown) => void;

function read(path: string): string {
  return existsSync(path) ? readFileSync(path, "utf8") : "";
}

function machineName(config: string): string {
  return /^\s*name\s*=\s*"([^"]*)"/m.exec(/\[daemon\]([\s\S]*?)(?:\n\[|$)/.exec(config)?.[1] ?? "")?.[1] ?? "";
}

function relayKey(name: string, url: string, token: string): string {
  return createHash("sha256").update(`${name}\0${url}\0${token}`).digest("hex");
}

function asIssueRequest(params: Record<string, unknown>) {
  const action = String(params.action ?? "");
  if (action === "list") return { action: "list" as const };
  if (action === "poll") return { action: "poll" as const, revision: String(params.revision ?? "") };
  if (action === "save") return { action: "save" as const, issue: params.issue as never };
  if (action === "thread") return { action: "thread" as const, issue: Number(params.issue) };
  if (action === "comment") {
    return { action: "comment" as const, issue: Number(params.issue), body: String(params.body ?? "") };
  }
  throw new Error("Unknown issue action");
}

async function remoteHub(method: string, origin: string, token: string, request: unknown): Promise<unknown> {
  let url: URL;
  try {
    url = new URL(origin);
  } catch {
    throw new Error("Enter only the Hub origin");
  }
  const local = url.hostname === "127.0.0.1" || url.hostname === "[::1]" || url.hostname === "::1";
  if (!(url.protocol === "https:" || (local && url.protocol === "http:"))) {
    throw new Error("Use HTTPS for a remote Hub");
  }
  if (url.pathname !== "/" || url.username || url.password || url.search || url.hash) {
    throw new Error("Enter only the Hub origin");
  }
  if (!token.startsWith("sat_") || token.length !== 68) {
    throw new Error("Enter a Hub member key, never a machine token");
  }
  url.pathname = method === "hub.docs" ? "/hub/docs" : "/hub/issues";
  const response = await fetch(url, {
    method: "POST",
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    body: JSON.stringify(request),
    redirect: "manual",
  });
  if (!response.ok) {
    throw new Error(`Hub returned ${response.status}. Check access or refresh the board.`);
  }
  return response.json();
}

/** Hub settings, paired machines, shared issues, private history, and notification relay. */
export class HubService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly push: PushService;
  private readonly db: Database;
  private readonly emit: Emit;
  readonly store: HubStore;
  private readonly links = new Map<string, Link>();
  private readonly recovering = new Set<string>();
  private workersClear: (() => Promise<void>) | null = null;

  constructor(catalog: CatalogService, paths: SaturnPaths, push: PushService, db: Database, emit: Emit) {
    this.catalog = catalog;
    this.paths = paths;
    this.push = push;
    this.db = db;
    this.emit = emit;
    this.store = new HubStore(openHubDatabase(paths));
    this.ensureHistory();
  }

  onWorkersClear(fn: () => Promise<void>): void {
    this.workersClear = fn;
  }

  supports(method: string): boolean {
    return (
      method === "hub.settings" ||
      method === "hub.configure" ||
      method === "hub.environments" ||
      method === "hub.call" ||
      method === "hub.invite" ||
      method === "hub.revoke" ||
      method === "hub.join" ||
      method === "hub.leave" ||
      method === "hub.issues" ||
      method === "hub.docs" ||
      method === "hub.historySetting" ||
      method === "hub.historySaved" ||
      method === "hub.history.list" ||
      method === "hub.history.read" ||
      method === "hub.history.exclude" ||
      method === "machines.add" ||
      method === "machines.list" ||
      method === "machines.remove"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "hub.settings") return this.store.settings();
    if (method === "hub.configure") {
      const settings = this.store.configure(params.enabled === true, String(params.organization ?? ""));
      await this.sync();
      if (!settings.enabled) await this.workersClear?.();
      this.emit("hub.environments", this.environments());
      return settings;
    }
    if (method === "hub.environments") return this.environments();
    if (method === "hub.call") {
      return this.forward(String(params.name ?? ""), String(params.method ?? ""), params.params ?? {});
    }
    if (method === "hub.invite") return this.store.invite(String(params.name ?? ""));
    if (method === "hub.revoke") return this.store.revoke(String(params.name ?? ""));
    if (method === "hub.join") {
      const url = String(params.url ?? "");
      const token = String(params.token ?? "");
      await remoteHub("hub.issues", url, token, { action: "list" });
      return this.store.join(url, token);
    }
    if (method === "hub.leave") return this.store.leave();
    if (method === "hub.issues") return this.issues(params);
    if (method === "hub.docs") return this.docs(params);
    if (method === "hub.historySetting") return this.historySetting(params);
    if (method === "hub.historySaved") return this.historySaved(params);
    if (method === "hub.history.list") return this.historyList(params);
    if (method === "hub.history.read") return this.historyRead(params);
    if (method === "hub.history.exclude") return this.historyExclude(params);
    if (method === "machines.add") return this.add(params);
    if (method === "machines.list") return this.machines();
    if (method === "machines.remove") return this.remove(String(params.name ?? ""));
    throw new Error(`Unknown hub method: ${method}`);
  }

  async http(path: string, token: string | null, body: unknown): Promise<{ status: number; body: unknown }> {
    if (!token) return { status: 401, body: "Unauthorized" };
    const actor = this.store.member(token);
    if (!actor) return { status: 401, body: "Unauthorized" };
    try {
      if (path === "/hub/docs") return { status: 200, body: this.store.documents(null, body as DocRequest, actor) };
      return { status: 200, body: this.store.board(asIssueRequest((body ?? {}) as Record<string, unknown>), actor) };
    } catch {
      return { status: 409, body: "Check the fields or refresh to see changes." };
    }
  }

  async start(): Promise<void> {
    if (this.store.settings().enabled) await this.sync();
  }

  close(): void {
    for (const link of this.links.values()) this.drop(link);
    this.links.clear();
  }

  machines(): MachineInfo[] {
    return this.configured().map((machine) => ({
      name: machine.name,
      url: machine.url,
      token: machine.token,
      icon: null,
      error: this.links.get(machine.name)?.client.state === "open" ? null : "offline",
    }));
  }

  environments(): HubEnvironment[] {
    if (!this.store.settings().enabled) return [];
    return [...this.links.values()].map((link) => ({
      name: link.name,
      online: link.client.state === "open",
    }));
  }

  key(name: string): string {
    const link = this.links.get(name);
    if (!link) throw new Error("Environment unavailable");
    return link.key;
  }

  worker(name: string, key: string): SaturnClient {
    const link = this.links.get(name);
    if (!link || link.key !== key || link.client.state !== "open") {
      throw new Error("Worker unavailable");
    }
    return link.client;
  }

  /** Dedicated upstream socket for one remote PTY. Closing it does not stop the shell. */
  terminalClient(name: string, key: string): SaturnClient {
    const link = this.links.get(name);
    if (!link || link.key !== key || link.client.state !== "open") {
      throw new Error("Environment offline");
    }
    return new SaturnClient(link.url, link.token || null, false);
  }

  reconcile(): void {
    for (const link of this.links.values()) void this.syncHistory(link, true);
  }

  private async issues(params: Record<string, unknown>): Promise<HubBoard> {
    const joined = this.store.joined();
    if (!joined) return this.store.board(asIssueRequest(params), null);
    return (await remoteHub("hub.issues", joined.url, joined.token, params)) as HubBoard;
  }

  private async docs(params: Record<string, unknown>): Promise<DocLibrary> {
    const joined = this.store.joined();
    if (!joined) return this.store.documents(null, params as DocRequest, null);
    return (await remoteHub("hub.docs", joined.url, joined.token, params)) as DocLibrary;
  }

  private async forward(name: string, method: string, params: unknown): Promise<unknown> {
    if (!RELAY_METHODS.has(method)) throw new Error("Method unavailable through the mobile Hub");
    const link = this.links.get(name);
    if (!link || link.client.state !== "open") throw new Error("Environment unavailable");
    return (link.client as unknown as { call(method: string, params: unknown): Promise<unknown> }).call(
      method,
      params,
    );
  }

  private async add(params: Record<string, unknown>): Promise<MachineInfo[]> {
    const name = String(params.name ?? "")
      .trim()
      .toLowerCase();
    if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(name)) {
      throw new Error("a machine name is lowercase letters, digits and dashes");
    }
    const config = read(join(this.paths.config, "config.toml"));
    if (name === machineName(config)) throw new Error(`${name} is this machine`);
    const url = String(params.url ?? "").trim();
    if (!url.startsWith("ws://") && !url.startsWith("wss://")) {
      throw new Error("the address starts with ws:// or wss://");
    }
    const token = String(params.token ?? "").trim();
    if (!token) throw new Error(`paste the token from \`saturn token\` on ${name}`);
    const dir = join(this.paths.config, "machines");
    mkdirSync(dir, { recursive: true });
    const file = join(dir, `${name}.token`);
    writeFileSync(file, `${token}\n`, { mode: 0o600 });
    chmodSync(file, 0o600);
    const block = `[machines.${name}]\nurl = "${url}"\ntoken_file = "${file}"\n`;
    const next = config.includes(`[machines.${name}]`)
      ? config.replace(new RegExp(`\\[machines\\.${name}\\][\\s\\S]*?(?=\\n\\[|$)`), block.trim())
      : `${config.trimEnd()}\n\n${block}`;
    writeFileSync(join(this.paths.config, "config.toml"), next.endsWith("\n") ? next : `${next}\n`);
    if (this.store.settings().enabled) await this.connect({ name, url, token });
    this.emit("hub.environments", this.environments());
    const machines = this.machines();
    this.emit("machines.changed", machines);
    return machines;
  }

  private async remove(name: string): Promise<MachineInfo[]> {
    const link = this.links.get(name);
    if (link) this.drop(link);
    this.links.delete(name);
    const file = join(this.paths.config, "machines", `${name}.token`);
    if (existsSync(file)) unlinkSync(file);
    const config = read(join(this.paths.config, "config.toml"));
    writeFileSync(
      join(this.paths.config, "config.toml"),
      config.replace(new RegExp(`\\n?\\[machines\\.${name}\\][\\s\\S]*?(?=\\n\\[|$)`), ""),
    );
    await this.sync();
    const machines = this.machines();
    this.emit("machines.changed", machines);
    return machines;
  }

  private configured(): Array<{ name: string; url: string; token: string }> {
    const config = read(join(this.paths.config, "config.toml"));
    const out: Array<{ name: string; url: string; token: string }> = [];
    const re = /\[machines\.([^\]]+)\]([\s\S]*?)(?=\n\[|$)/g;
    let match: RegExpExecArray | null;
    while ((match = re.exec(config))) {
      const body = match[2] ?? "";
      const url = /^\s*url\s*=\s*"([^"]*)"/m.exec(body)?.[1] ?? "";
      const tokenFile = /^\s*token_file\s*=\s*"([^"]*)"/m.exec(body)?.[1] ?? "";
      const token = tokenFile && existsSync(tokenFile) ? readFileSync(tokenFile, "utf8").trim() : "";
      if (url) out.push({ name: match[1]!, url, token });
    }
    return out;
  }

  private async sync(): Promise<void> {
    const enabled = this.store.settings().enabled;
    const wanted = new Set(enabled ? this.configured().map((machine) => machine.name) : []);
    for (const [name, link] of this.links) {
      if (!wanted.has(name)) {
        this.drop(link);
        this.links.delete(name);
      }
    }
    if (!enabled) return;
    for (const machine of this.configured()) {
      if (this.links.get(machine.name)?.client.state === "open") continue;
      await this.connect(machine);
    }
  }

  private drop(link: Link): void {
    for (const off of link.offs) off();
    link.client.close();
  }

  private async connect(machine: { name: string; url: string; token: string }): Promise<void> {
    const previous = this.links.get(machine.name);
    if (previous) this.drop(previous);
    const client = new SaturnClient(machine.url, machine.token, true);
    const key = relayKey(machine.name, machine.url, machine.token);
    const link: Link = { ...machine, key, client, offs: [] };
    this.links.set(machine.name, link);
    const call = (method: string, params: unknown) =>
      (client as unknown as { call(method: string, params: unknown): Promise<unknown> }).call(method, params);
    link.offs.push(
      client.on("push.note" as never, ((note: PushNote & { cursor?: { epoch: string; seq: number } }) => {
        if (note.environment || note.kind === "test") return;
        void this.push.forward({ ...asNote(note), environment: machine.name });
        if (note.cursor) this.catalog.setKv(`push-cursor:${key}`, JSON.stringify(note.cursor));
      }) as never),
    );
    for (const event of RELAY_EVENTS) {
      link.offs.push(
        client.on(event as never, ((data: Record<string, unknown>) => {
          if (this.links.get(machine.name)?.key !== key) return;
          const removed = event === "session.removed" || (event === "session.changed" && data.archived === true);
          if (
            (removed || ((event === "chat.status" || event === "chat.reset") && data.busy === false)) &&
            typeof data[removed ? "id" : "sessionId"] === "string"
          ) {
            const id = String(data[removed ? "id" : "sessionId"]);
            if (removed) this.forget(key, id);
            else void this.saveHistory(link, id);
          }
          this.emit("hub.event", { name: machine.name, event, data });
        }) as never),
      );
    }
    link.offs.push(
      client.onState((state) => {
        if (this.links.get(machine.name)?.key !== key) return;
        this.emit("hub.connection", { name: machine.name, online: state === "open" });
        this.emit("hub.environments", this.environments());
        if (state === "open") {
          void this.recover(link, call);
          void this.syncHistory(link, true);
        }
      }),
    );
    try {
      await client.connect();
      await this.recover(link, call);
      await this.syncHistory(link, true);
    } catch {
      client.close();
    }
  }

  private async recover(
    link: Link,
    call: (method: string, params: unknown) => Promise<unknown>,
  ): Promise<void> {
    if (this.recovering.has(link.key)) return;
    this.recovering.add(link.key);
    try {
      await this.recoverOnce(link, call);
    } finally {
      this.recovering.delete(link.key);
    }
  }

  private async recoverOnce(
    link: Link,
    call: (method: string, params: unknown) => Promise<unknown>,
  ): Promise<void> {
    const raw = this.catalog.kv(`push-cursor:${link.key}`);
    let after: { epoch: string; seq: number } | null = null;
    try {
      after = raw ? (JSON.parse(raw) as { epoch: string; seq: number }) : null;
    } catch {
      after = null;
    }
    try {
      const missed = (await call("push.missed", after ? { after } : {})) as {
        notes?: PushNote[];
        cursor?: { epoch: string; seq: number };
      };
      for (const note of missed.notes ?? []) {
        if (note.environment || note.kind === "test") continue;
        await this.push.forward({ ...asNote(note), environment: link.name });
      }
      if (missed.cursor) this.catalog.setKv(`push-cursor:${link.key}`, JSON.stringify(missed.cursor));
    } catch {
      // Catch-up is best effort.
    }
  }

  private ensureHistory(): void {
    this.db.run(`CREATE TABLE IF NOT EXISTS history_settings (enabled INTEGER NOT NULL);
      INSERT INTO history_settings SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM history_settings);
      CREATE TABLE IF NOT EXISTS history_options (name TEXT PRIMARY KEY);
      CREATE TABLE IF NOT EXISTS history_exclusions (
        environment TEXT NOT NULL, session TEXT NOT NULL,
        PRIMARY KEY(environment, session));
      CREATE TABLE IF NOT EXISTS transcripts (
        organization TEXT NOT NULL, owner TEXT NOT NULL, environment TEXT NOT NULL,
        session TEXT NOT NULL, revision INTEGER NOT NULL, items TEXT NOT NULL,
        PRIMARY KEY (organization, owner, environment, session));`);
  }

  private historyEnabled(): boolean {
    const row = this.db.prepare("SELECT enabled FROM history_settings").get() as { enabled: number };
    return row.enabled === 1;
  }

  private includeSaved(): boolean {
    return !!this.db.prepare("SELECT 1 FROM history_options WHERE name='saved'").get();
  }

  private historySetting(params: Record<string, unknown>): boolean {
    if (typeof params.enabled === "boolean") {
      this.db.prepare("UPDATE history_settings SET enabled=?").run(params.enabled ? 1 : 0);
      if (!params.enabled) {
        this.db.run("DELETE FROM transcripts");
        this.db.run("DELETE FROM history_options");
      } else {
        this.reconcile();
      }
    }
    return this.historyEnabled();
  }

  private historySaved(params: Record<string, unknown>): boolean {
    if (typeof params.enabled === "boolean") {
      if (params.enabled) {
        if (!this.historyEnabled()) throw new Error("Enable private history first");
        this.db.run("INSERT OR IGNORE INTO history_options VALUES ('saved')");
        this.reconcile();
      } else {
        this.db.run("DELETE FROM history_options WHERE name='saved'");
      }
    }
    return this.includeSaved();
  }

  private historyList(params: Record<string, unknown>) {
    const key = this.key(String(params.name ?? ""));
    const entries = (
      this.db
        .prepare(
          "SELECT session, revision, items FROM transcripts WHERE organization='personal' AND owner='local' AND environment=? ORDER BY revision DESC",
        )
        .all(key) as { session: string; revision: number; items: string }[]
    ).map((row) => {
      const items = JSON.parse(row.items) as ChatItem[];
      const title = items[0] && "text" in items[0] ? String(items[0].text).slice(0, 100) : "";
      return { id: row.session, at: row.revision, title };
    });
    if (params.includeExcluded === true) {
      for (const row of this.db
        .prepare("SELECT session FROM history_exclusions WHERE environment=? ORDER BY session")
        .all(key) as { session: string }[]) {
        entries.push({ id: row.session, title: "", at: 0, excluded: true } as never);
      }
    }
    return entries;
  }

  private historyRead(params: Record<string, unknown>) {
    const key = this.key(String(params.name ?? ""));
    const session = String(params.session ?? "");
    const row = this.db
      .prepare(
        "SELECT revision, items FROM transcripts WHERE organization='personal' AND owner='local' AND environment=? AND session=?",
      )
      .get(key, session) as { revision: number; items: string } | undefined;
    if (!row) throw new Error("No saved transcript");
    return { at: row.revision, items: JSON.parse(row.items) as ChatItem[] };
  }

  private historyExclude(params: Record<string, unknown>): boolean {
    const key = this.key(String(params.name ?? ""));
    const session = String(params.session ?? "");
    if (!session || session.length > 256) throw new Error("Invalid session");
    if (params.excluded === true) {
      this.db.prepare("INSERT OR IGNORE INTO history_exclusions VALUES (?,?)").run(key, session);
      this.db
        .prepare(
          "DELETE FROM transcripts WHERE organization='personal' AND owner='local' AND environment=? AND session=?",
        )
        .run(key, session);
    } else {
      this.db.prepare("DELETE FROM history_exclusions WHERE environment=? AND session=?").run(key, session);
      this.reconcile();
    }
    return true;
  }

  private forget(key: string, session: string): void {
    this.db.prepare("DELETE FROM transcripts WHERE environment=? AND session=?").run(key, session);
  }

  private excluded(key: string, session: string): boolean {
    return !!this.db
      .prepare("SELECT 1 FROM history_exclusions WHERE environment=? AND session=?")
      .get(key, session);
  }

  private remember(key: string, chat: ChatState): void {
    if (!this.historyEnabled() || !chat.ready || chat.busy || this.excluded(key, chat.sessionId)) return;
    const items = chat.items
      .filter((item) => item.kind === "user" || item.kind === "assistant")
      .map((item) => (item.kind === "user" ? { ...item, images: undefined } : item));
    if (!items.length) return;
    this.db
      .prepare(
        `INSERT INTO transcripts (organization, owner, environment, session, revision, items)
         VALUES ('personal','local',?,?,?,?)
         ON CONFLICT (organization, owner, environment, session) DO UPDATE SET
           revision=excluded.revision, items=excluded.items`,
      )
      .run(key, chat.sessionId, Date.now(), JSON.stringify(items));
  }

  private async saveHistory(link: Link, id: string): Promise<void> {
    if (!this.historyEnabled() || this.excluded(link.key, id)) return;
    try {
      const chat = (await (
        link.client as unknown as { call(method: string, params: unknown): Promise<ChatState | null> }
      ).call("chat.cached", { id, includeSaved: this.includeSaved() })) as ChatState | null;
      if (chat?.sessionId === id) this.remember(link.key, chat);
    } catch {
      // History is best effort.
    }
  }

  private async syncHistory(link: Link, reconcile: boolean): Promise<void> {
    if (!reconcile || !this.historyEnabled()) return;
    const saved = this.includeSaved();
    try {
      const index = (await (
        link.client as unknown as {
          call(method: string, params: unknown): Promise<[string[], string[]]>;
        }
      ).call("chat.cacheIndex", { includeSaved: saved })) as [string[], string[]];
      const active = new Set(index[0] ?? []);
      const loaded = index[1] ?? [];
      const recent = this.db
        .prepare(
          "SELECT session FROM transcripts WHERE organization='personal' AND owner='local' AND environment=?",
        )
        .all(link.key) as { session: string }[];
      for (const row of recent) {
        if (!active.has(row.session)) this.forget(link.key, row.session);
      }
      for (const id of loaded) {
        if (!active.has(id) || this.excluded(link.key, id)) continue;
        await this.saveHistory(link, id);
      }
    } catch {
      // History is best effort.
    }
  }
}
