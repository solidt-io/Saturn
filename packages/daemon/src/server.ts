import { SkillService } from "./skills.ts";
import { Database } from "bun:sqlite";
import { BoardService } from "./board.ts";
import { BotService } from "./bots.ts";
import { CatalogService } from "./catalog.ts";
import { ChatService } from "./chat.ts";
import { CloneService } from "./clone.ts";
import { DesignService, type DesignRequest } from "./design.ts";
import { DesktopService } from "./desktop.ts";
import { DeviceService } from "./device.ts";
import { ForgeService } from "./forge.ts";
import { claudeLiveWindows, codexAppWindows, UsageService } from "./usage.ts";
import { saturnPaths, type SaturnPaths } from "./home.ts";
import { HubService } from "./hub.ts";
import { Terminals } from "./terminal_link.ts";
import { ImportService } from "./import.ts";
import { McpService, TaskService } from "./mcp.ts";
import { OrchestratorService } from "./orchestrator.ts";
import { ProvidersService } from "./providers.ts";
import { PushService, type PhoneSink, type PushCursor } from "./push.ts";
import { SessionService } from "./sessions.ts";
import { SettleService } from "./settle.ts";
import { RuntimeService } from "./runtime.ts";
import { SnapshotService, sweepTmp } from "./snapshots.ts";
import { SyncService } from "./sync.ts";
import { WikiService } from "./wiki.ts";
import { WorkspaceService } from "./workspace.ts";
import { WorktreeService } from "./worktrees.ts";
import { WorkersService } from "./workers.ts";
import { join } from "node:path";
import type { ChatApproval, ChatItem, PushNote } from "@saturn/protocol";
import { readConfig } from "./config.ts";

export type DesignServerOptions = {
  token: string;
  projects?: ReadonlySet<string>;
  sessions?: ReadonlyMap<string, string>;
  hostname?: string;
  port?: number;
  databasePath?: string;
  database?: Database;
  paths?: SaturnPaths;
};

type SocketData = {
  phone?: boolean;
  after?: PushCursor | null;
  previews?: boolean;
  sink?: PhoneSink;
  terminals?: Terminals;
  hubPty?: Promise<void>;
};

type Socket = { send(data: string): void; data?: SocketData };

/** Bun transport for the saturnd methods ported so far. */
export function startDesignServer(options: DesignServerOptions) {
  const db =
    options.database ?? new Database(options.databasePath ?? ":memory:");
  const service = new DesignService(db, options.projects, options.sessions);
  const paths = options.paths ?? saturnPaths();
  const catalog = new CatalogService(db, paths);
  const workspace = new WorkspaceService(catalog);
  const sockets = new Set<Socket>();
  const lastAssistant = new Map<string, string>();
  const push = new PushService(join(paths.state, "push.json"), {
    session(id) {
      try {
        return catalog.session(id);
      } catch {
        return undefined;
      }
    },
    items(id) {
      const text = lastAssistant.get(id);
      return text ? [{ kind: "assistant", id: "last", text }] : [];
    },
  });
  const emit = (event: string, data: unknown) => {
    const payload = JSON.stringify({ event, data });
    for (const socket of sockets) socket.send(payload);
    if (event === "chat.item") {
      const item = data as { sessionId?: string; item?: ChatItem };
      if (
        item.sessionId &&
        item.item?.kind === "assistant" &&
        item.item.text.trim()
      ) {
        lastAssistant.set(item.sessionId, item.item.text);
      }
    }
    if (event === "chat.status") {
      const status = data as {
        sessionId: string;
        busy: boolean;
        approvals?: ChatApproval[];
      };
      push.status(status.sessionId, status.busy, status.approvals ?? []);
    }
  };
  push.setEmit(emit);
  const desktop = new DesktopService(paths, emit);
  const providers = new ProvidersService(paths, emit);
  const devices = new DeviceService(paths, emit, (id) => catalog.session(id));
  const worktrees = new WorktreeService(catalog, paths);
  const wiki = new WikiService(catalog, paths, emit);
  const chats = new ChatService(catalog, emit, paths, worktrees);
  const runtime = new RuntimeService(db, catalog, emit, options.token, paths);
  chats.finishUpload = (token) => runtime.finishUpload(token);
  chats.attachUpload = (sessionId, token) => runtime.attachToChat(sessionId, token);
  const sessions = new SessionService(catalog, emit, paths, worktrees);
  runtime.attach((input) => sessions.startSession(input));
  const forge = new ForgeService(catalog, paths, emit, worktrees, (input) => sessions.startSession(input));
  const usage = new UsageService(catalog, paths, emit, db);
  chats.onSpend = (sessionId, agent, model, spent) => usage.addSpend(sessionId, agent, model, spent);
  chats.onPlanLimits = (sessionId, provider, data) => {
    let session;
    try {
      session = catalog.session(sessionId);
    } catch {
      return;
    }
    const agent = session.agent;
    if (!agent) return;
    const home = /^\s*home\s*=\s*"([^"]*)"/m.exec(
      readConfig(paths)
        .split(/\n(?=\[)/)
        .find((part) => part.startsWith(`[agents.${agent}]`)) ?? "",
    )?.[1];
    const own = provider === "codex" && !!home;
    if (agent !== provider && !own) return;
    const windows = provider === "claude" ? claudeLiveWindows(data) : provider === "codex" ? codexAppWindows(data) : [];
    usage.updateLimits(agent, windows);
  };
  wiki.attach(
    forge,
    (input) => sessions.startSession(input),
    (id) => sessions.isLive(id),
  );
  const board = new BoardService(catalog, paths, emit, (input) =>
    chats.startTask({
      projectId: input.projectId,
      repo: catalog.project(input.projectId).repos[0]?.name ?? "",
      cwd: catalog.project(input.projectId).repos[0]?.path ?? "",
      agent: input.agent,
      model: input.model,
      prompt: input.prompt,
      title: input.title,
      parentId: null,
      access: input.access ?? "auto",
    }),
    () => forge.snapshot(),
  );
  const tasks = new TaskService(catalog, chats, paths);
  const mcp = new McpService(catalog, tasks, board, service, paths);
  const clones = new CloneService(catalog, emit);
  const imported = new ImportService(catalog, paths);
  const hub = new HubService(catalog, paths, push, db, emit);
  const workers = new WorkersService(db, catalog, chats, hub);
  hub.onWorkersClear(() => workers.clear());
  sweepTmp(paths.state, (id) => {
    try {
      return catalog.session(id).settledAt == null;
    } catch {
      return false;
    }
  });
  const snapshots = new SnapshotService(catalog, paths, emit, chats);
  const sync = new SyncService(paths, emit);
  const skills = new SkillService(catalog,paths);
  const bots = new BotService(catalog, chats, paths);
  const orchestrator = new OrchestratorService(catalog, hub, bots);
  mcp.attach(bots, orchestrator);
  void hub.start();
  const settle = new SettleService(
    catalog,
    paths,
    emit,
    (session) =>
      session.view === "chat"
        ? chats.transcript(session.id)
        : sessions.scrollback(session.id) || chats.transcript(session.id),
    (id) => {
      chats.stop(id);
      tasks.archiveChildren(id);
    },
  );
  sessions.onArchive = (id) => {
    chats.stop(id);
    tasks.archiveChildren(id);
  };
  const dispatch = async (method: string, params: Record<string, unknown>, requestParams?: DesignRequest) => {
    if (method === "sessions.list") sessions.detect();
    if (method === "projects.remove") {
      const id = String(params.id ?? "");
      for (const session of catalog.sessionsOf(id)) {
        sessions.handle("sessions.kill", { id: session.id });
        chats.stop(session.id);
        const next = { ...session, archived: true };
        catalog.saveSession(next);
        emit("session.changed", next);
      }
      const removed = catalog.handle(method, params);
      emit("project.removed", { id });
      return removed;
    }
    if (catalog.supports(method)) {
      const result = catalog.handle(method, params);
      if (
        (method === "projects.add" || method === "projects.create" || method === "projects.update") &&
        result &&
        typeof result === "object"
      ) {
        emit("project.changed", result);
        forge.relink();
      }
      return result;
    }
    if (sessions.supports(method)) {
      if (method === "sessions.view" && params.view === "terminal") {
        chats.stop(String(params.id ?? ""));
      }
      if (
        method === "sessions.kill" ||
        (method === "sessions.archive" && params.archived === true)
      ) {
        chats.stop(String(params.id ?? ""));
      }
      const handled = sessions.handle(method, params);
      if (method === "sessions.view" && params.view === "chat") {
        chats.onView(String(params.id ?? ""), "chat");
      }
      return handled;
    }
    if (workspace.supports(method)) return await workspace.handle(method, params);
    if (wiki.supports(method)) return wiki.handle(method, params);
    if (forge.supports(method)) return forge.handle(method, params);
    if (usage.supports(method)) return usage.handle(method, params);
    if (worktrees.supports(method)) return worktrees.handle(method, params);
    if (board.supports(method)) return board.handle(method, params);
    if (clones.supports(method)) return clones.handle(method, params);
    if (settle.supports(method)) return settle.handle(method, params);
    if (tasks.supports(method)) return tasks.handle(method, params);
    if (mcp.supports(method)) return mcp.handle(method, params);
    if (method === "keys.set") return desktop.setKeys(params);
    if (providers.supports(method)) return providers.handle(method, params);
    if (desktop.supports(method)) return desktop.handle(method, params);
    if (devices.supports(method)) return devices.handle(method, params);
    if (workers.supports(method)) return workers.handle(method, params);
    if (chats.supports(method)) {
      const started = await chats.handle(method, params);
      if (method === "chat.send" || method === "chat.plan") {
        orchestrator.userWrote(String(params.id ?? ""));
      }
      if (
        (method === "compose.start" || method === "compose.plan") &&
        started &&
        typeof started === "object" &&
        (started as { view?: string }).view === "terminal"
      ) {
        sessions.spawnExisting(started as never);
      }
      return started;
    }
    if (method === "skills.document") return skills.document(params);
    if (method === "skills.list") return skills.handle(params);
    if (bots.supports(method)) return bots.handle(method, params);
    if (orchestrator.supports(method)) return orchestrator.handle(method, params);
    if (method === "android.latest") return runtime.androidLatest();
    if (method === "android.read") return runtime.androidRead(params);
    if (runtime.supports(method)) return runtime.handle(method, params);
    if (push.supports(method)) return push.handle(method, params);
    if (imported.supports(method)) return imported.handle(params);
    if (hub.supports(method)) return hub.handle(method, params);
    if (snapshots.supports(method)) return snapshots.handle(method, params);
    if (sync.supports(method)) return sync.handle(method, params);
    if (method.startsWith("design.")) return service.handle(method, requestParams ?? {});
    throw new Error(`Unknown method: ${method}`);
  };
  orchestrator.setLocal((method, params) => dispatch(method, params));
  const server = Bun.serve<SocketData>({
    hostname: options.hostname ?? "127.0.0.1",
    port: options.port ?? 0,
    async fetch(request, server) {
      const url = new URL(request.url);
      if (url.pathname === "/hub/issues" || url.pathname === "/hub/docs") {
        if (request.method === "OPTIONS") return new Response(null, { status: 204 });
        if (request.method !== "POST") return new Response("Not found", { status: 404 });
        const token = (request.headers.get("authorization") ?? "").replace(/^Bearer /, "") || null;
        let body: unknown = {};
        try {
          body = await request.json();
        } catch {
          return new Response("Check the fields or refresh to see changes.", { status: 409 });
        }
        const reply = await hub.http(url.pathname, token, body);
        return Response.json(reply.body, { status: reply.status });
      }
      if (url.pathname !== "/") {
        return new Response("Unauthorized", { status: 401 });
      }
      const phone = url.searchParams.get("notifications") === "1";
      const given = phone
        ? (request.headers.get("authorization") ?? "").replace(/^Bearer /, "")
        : (url.searchParams.get("token") ?? "");
      if (given !== options.token) {
        return new Response("Unauthorized", { status: 401 });
      }
      if (phone) {
        const epoch = url.searchParams.get("epoch");
        const seq = url.searchParams.get("seq");
        const after =
          epoch && seq && Number.isFinite(Number(seq))
            ? { epoch, seq: Number(seq) }
            : null;
        return server.upgrade(request, {
          data: {
            phone: true,
            after,
            previews: url.searchParams.get("previews") === "1",
          },
        })
          ? undefined
          : new Response("WebSocket upgrade failed", { status: 400 });
      }
      return server.upgrade(request, { data: {} })
        ? undefined
        : new Response("WebSocket upgrade failed", { status: 400 });
    },
    websocket: {
      open(socket) {
        if (socket.data.phone) {
          const sink: PhoneSink = {
            previews: socket.data.previews === true,
            send(cursor, note) {
              socket.send(JSON.stringify({ cursor, notes: [note] }));
            },
          };
          socket.data.sink = sink;
          const snapshot = push.subscribePhone(socket.data.after ?? null, sink);
          socket.send(JSON.stringify({ cursor: snapshot.cursor, notes: snapshot.notes }));
          return;
        }
        socket.data.terminals = new Terminals(hub);
        sockets.add(socket);
      },
      close(socket) {
        if (socket.data.sink) push.unsubscribePhone(socket.data.sink);
        socket.data.terminals?.close();
        sockets.delete(socket);
      },
      async message(socket, message) {
        if (socket.data.phone) {
          if (String(message) === "test") socket.send(JSON.stringify({ test: true }));
          return;
        }
        let request: { id?: number; method?: string; params?: DesignRequest };
        try {
          request = JSON.parse(String(message)) as typeof request;
        } catch {
          socket.send(
            JSON.stringify({ error: { message: "Invalid request" } }),
          );
          return;
        }
        const method = request.method ?? "";
        const params = (request.params ?? {}) as Record<string, unknown>;
        const reply = (result: unknown) => socket.send(JSON.stringify({ id: request.id, result }));
        const fail = (error: unknown) =>
          socket.send(
            JSON.stringify({
              id: request.id,
              error: {
                message: error instanceof Error ? error.message : String(error),
              },
            }),
          );
        if (method === "hub.pty") {
          const terminals = socket.data.terminals ?? new Terminals(hub);
          socket.data.terminals = terminals;
          const run = async () => {
            try {
              reply(await terminals.call(socket, params));
            } catch (error) {
              fail(error);
            }
          };
          socket.data.hubPty = (socket.data.hubPty ?? Promise.resolve()).then(run, run);
          await socket.data.hubPty;
          return;
        }
        try {
          reply(await dispatch(method, params, request.params));
        } catch (error) {
          fail(error);
        }
      },
    },
  });
  const scheduleTimer = setInterval(() => bots.tick(), 30000);
  runtime.setPort(server.port ?? 0);
  return {
    server,
    service,
    runtime,
    close() {
      clearInterval(scheduleTimer);
      for (const socket of sockets) socket.data?.terminals?.close();
      workers.close();
      hub.close();
      sessions.close();
      runtime.close();
      chats.close();
      devices.close();
      providers.close();
      usage.close();
      runtime.close();
      service.close();
    },
  };
}
