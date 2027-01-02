import { execFileSync } from "node:child_process";
import type { ChatState, Session, Task, TaskStatus } from "@saturn/protocol";
import type { BoardService } from "./board.ts";
import type { BotService } from "./bots.ts";
import type { CatalogService } from "./catalog.ts";
import { chatAgents, readConfig } from "./config.ts";
import type { DesignService } from "./design.ts";
import type { SaturnPaths } from "./home.ts";
import type { OrchestratorService } from "./orchestrator.ts";

type ChatApi = {
  startTask(input: {
    projectId: string;
    repo: string;
    cwd: string;
    agent: string;
    model: string;
    prompt: string;
    title: string;
    parentId: string | null;
    access: Session["access"];
  }): Session;
  sendText(id: string, text: string): void;
  state(id: string): ChatState;
  stop(id: string): void;
};

function newId(): string {
  return crypto.randomUUID();
}

function checkoutInfo(cwd: string): { commit: string; dirty: boolean } | null {
  try {
    const out = execFileSync(
      "git",
      ["--no-optional-locks", "status", "--porcelain=v2", "--branch", "--no-ahead-behind", "--untracked-files=normal", "-z"],
      { cwd, encoding: "utf8", timeout: 3000 },
    );
    const lines = out.split("\0");
    const hash = lines[0]?.startsWith("# branch.oid ") ? lines[0].slice("# branch.oid ".length) : "";
    if (!/^[0-9a-f]{40}([0-9a-f]{24})?$/.test(hash)) return null;
    return { commit: hash, dirty: lines.some((line) => line && !line.startsWith("# ")) };
  } catch {
    return null;
  }
}

function taskText(task: Task): string {
  const who = [task.agent, task.model].filter(Boolean).join(" ");
  const head = `Task ${task.id} (${who}, "${task.title}"): ${task.status}`;
  if (task.status === "waiting") {
    return `${head}. It waits for the user to approve: ${task.waitingFor.join("; ")}. The user is shown this in Saturn. Call wait again later.`;
  }
  if (task.status === "running") return `${head}. Call wait again to keep waiting.`;
  return task.result ? `${head}\n\n${task.result}` : head;
}

function boardText(task: { ref: string; title: string; column: string; subtasks: { done: boolean }[]; waitingOn: string[]; body: string; path: string }, full: boolean): string {
  const done = task.subtasks.filter((sub) => sub.done).length;
  let head = `${task.ref} "${task.title}": ${task.column}`;
  if (task.subtasks.length) head += `, ${done}/${task.subtasks.length} subtasks done`;
  if (task.waitingOn.length) head += `, waits for ${task.waitingOn.join(", ")}`;
  if (!full) return head;
  return `${head}\n\nFile: ${task.path}\n\n${task.body}`;
}

export class TaskService {
  private readonly stopped = new Set<string>();
  private readonly catalog: CatalogService;
  private readonly chats: ChatApi;
  private readonly paths: SaturnPaths;

  constructor(catalog: CatalogService, chats: ChatApi, paths: SaturnPaths) {
    this.catalog = catalog;
    this.chats = chats;
    this.paths = paths;
  }

  supports(method: string): boolean {
    return method === "tasks.start" || method === "tasks.get" || method === "tasks.list" || method === "tasks.send" || method === "tasks.stop";
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    switch (method) {
      case "tasks.start":
        return this.start(params);
      case "tasks.get":
        return this.get(params);
      case "tasks.list":
        return this.list(String(params.parent ?? ""));
      case "tasks.send":
        return this.send(String(params.id ?? ""), String(params.text ?? ""));
      case "tasks.stop":
        return this.stop(String(params.id ?? ""));
      default:
        throw new Error(`Unknown task method: ${method}`);
    }
  }

  start(params: Record<string, unknown>): Task {
    const parent = this.catalog.session(String(params.parent ?? ""));
    const prompt = String(params.prompt ?? "").trim();
    if (!prompt) throw new Error("the task needs a prompt");
    const agent = String(params.agent ?? "");
    const agents = chatAgents(readConfig(this.paths));
    if (!agents.includes(agent)) {
      throw new Error(`${agent} cannot run as a task; these can: ${agents.join(", ")}`);
    }
    let depth = 0;
    let up = parent.parentId;
    while (up) {
      depth += 1;
      up = this.catalog.session(up).parentId;
    }
    if (depth >= 2) throw new Error("a task cannot start tasks more than two levels down");
    const session = this.chats.startTask({
      projectId: parent.projectId,
      repo: parent.repo,
      cwd: parent.cwd,
      agent,
      model: String(params.model ?? ""),
      prompt,
      title: String(params.title ?? "").trim() || prompt.slice(0, 60),
      parentId: parent.id,
      access: parent.access,
    });
    this.stopped.delete(session.id);
    return this.asTask(session);
  }

  asTask(session: Session): Task {
    const chat = this.chats.state(session.id);
    const base = (status: TaskStatus, result: string | null, waitingFor: string[] = []): Task => ({
      id: session.id,
      agent: session.agent ?? session.driver ?? "agent",
      model: session.model,
      title: session.title,
      status,
      result,
      waitingFor,
    });
    if (session.archived) return base("stopped", null);
    if (this.stopped.has(session.id) && !chat.busy) return base("stopped", null);
    const last = chat.items.at(-1);
    const answer = [...chat.items].reverse().find((item) => item.kind === "assistant")?.text ?? null;
    const failed = last?.kind === "notice" && last.tone === "error" ? last.text : null;
    const status: TaskStatus = chat.approvals.length
      ? "waiting"
      : chat.busy || !chat.ready || !last
        ? "running"
        : failed
          ? "failed"
          : "done";
    return base(status, failed ?? answer, chat.approvals.map((item) => item.title));
  }

  list(parent: string): Task[] {
    return this.catalog
      .allSessions()
      .filter((session) => session.parentId === parent)
      .sort((a, b) => a.createdAt - b.createdAt)
      .map((session) => this.asTask(session));
  }

  private async get(params: Record<string, unknown>): Promise<Task> {
    const id = String(params.id ?? "");
    const wait = Number(params.wait ?? 0);
    let task = this.asTask(this.catalog.session(id));
    if (wait > 0) {
      const end = Date.now() + Math.min(wait, 3600) * 1000;
      while (task.status === "running" && Date.now() < end) {
        await Bun.sleep(200);
        task = this.asTask(this.catalog.session(id));
      }
    }
    if (params.checkout === true && (task.status === "done" || task.status === "failed")) {
      const session = this.catalog.session(id);
      const info = checkoutInfo(session.cwd);
      if (info) return { ...task, checkout: info } as Task;
    }
    return task;
  }

  private send(id: string, text: string): Task {
    const session = this.catalog.session(id);
    if (!session.parentId) throw new Error("that session is not a task");
    if (session.archived) throw new Error("that task was archived");
    this.stopped.delete(id);
    this.chats.sendText(id, text);
    return this.asTask(this.catalog.session(id));
  }

  stop(id: string): Task {
    this.stopped.add(id);
    this.chats.stop(id);
    return this.asTask(this.catalog.session(id));
  }

  archiveChildren(parent: string): void {
    for (const session of this.catalog.allSessions()) {
      if (session.parentId !== parent || session.archived) continue;
      this.chats.stop(session.id);
      session.archived = true;
      this.catalog.saveSession(session);
      this.archiveChildren(session.id);
    }
  }
}

export class McpService {
  private readonly connections = new Map<string, string>();
  private readonly catalog: CatalogService;
  private readonly tasks: TaskService;
  private readonly board: BoardService;
  private readonly design: DesignService;
  private readonly paths: SaturnPaths;
  private bots: BotService | null = null;
  private orchestrator: OrchestratorService | null = null;

  constructor(
    catalog: CatalogService,
    tasks: TaskService,
    board: BoardService,
    design: DesignService,
    paths: SaturnPaths,
  ) {
    this.catalog = catalog;
    this.tasks = tasks;
    this.board = board;
    this.design = design;
    this.paths = paths;
  }

  attach(bots: BotService, orchestrator: OrchestratorService): void {
    this.bots = bots;
    this.orchestrator = orchestrator;
  }

  supports(method: string): boolean {
    return method.startsWith("mcp.");
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    switch (method) {
      case "mcp.open":
        return this.open(String(params.sessionId ?? ""));
      case "mcp.request":
        return this.request(params);
      case "mcp.changes":
        return { notifications: [] };
      case "mcp.cancel":
      case "mcp.close":
        return {};
      default:
        throw new Error(`Unknown MCP method: ${method}`);
    }
  }

  private open(sessionId: string) {
    const session = this.catalog.session(sessionId);
    if (session.archived || session.access === "readonly") {
      throw new Error("An MCP adapter requires an active writable session");
    }
    const id = newId();
    this.connections.set(id, sessionId);
    return {
      connectionId: id,
      capabilities: { tools: { listChanged: true } },
      instructions: "Saturn MCP",
    };
  }

  private tools(sessionId: string) {
    const agents = chatAgents(readConfig(this.paths));
    const agentEnum = { type: "string", enum: agents };
    const tools: { name: string; description: string; inputSchema: Record<string, unknown> }[] = [
      {
        name: "delegate",
        description: "Start another coding agent on a task.",
        inputSchema: {
          type: "object",
          properties: { agent: agentEnum, prompt: { type: "string" }, model: { type: "string" }, title: { type: "string" }, branch: { type: "string" } },
          required: ["agent", "prompt"],
        },
      },
      { name: "wait", description: "Wait for a task.", inputSchema: { type: "object", properties: { task: { type: "string" }, timeout_seconds: { type: ["number", "string"] } }, required: ["task"] } },
      { name: "status", description: "Task status.", inputSchema: { type: "object", properties: { task: { type: "string" } } } },
      { name: "send", description: "Send a follow-up.", inputSchema: { type: "object", properties: { task: { type: "string" }, message: { type: "string" } }, required: ["task", "message"] } },
      { name: "stop", description: "Stop a task.", inputSchema: { type: "object", properties: { task: { type: "string" } }, required: ["task"] } },
      { name: "tasks_list", description: "List board tasks.", inputSchema: { type: "object", properties: { project: { type: "string" }, status: { type: "string" } } } },
      { name: "task_read", description: "Read a board task.", inputSchema: { type: "object", properties: { task: { type: "string" } } } },
      { name: "task_create", description: "Create a board task.", inputSchema: { type: "object", properties: { title: { type: "string" } }, required: ["title"] } },
      { name: "task_update", description: "Update a board task.", inputSchema: { type: "object", properties: { task: { type: "string" }, status: { type: "string" } } } },
      { name: "task_review", description: "Mark a subtask for review.", inputSchema: { type: "object", properties: { note: { type: "string" } }, required: ["note"] } },
      { name: "design_history", description: "Design history.", inputSchema: { type: "object", properties: {} } },
      { name: "design_read", description: "Read design.", inputSchema: { type: "object", properties: { revision: { type: "integer" } } } },
      { name: "design_propose", description: "Propose design.", inputSchema: { type: "object", properties: { version: { type: "integer" } }, required: ["version"] } },
      { name: "design_update", description: "Update design.", inputSchema: { type: "object", properties: { version: { type: "integer" } }, required: ["version"] } },
    ];
    if (this.bots?.orchestrates(sessionId)) {
      tools.push(
        { name: "sessions_overview", description: "List machines, projects, agents and sessions.", inputSchema: { type: "object", properties: {} } },
        { name: "session_read", description: "Read a session.", inputSchema: { type: "object", properties: { machine: { type: "string" }, session: { type: "string" }, messages: { type: "integer" } }, required: ["machine", "session"] } },
        { name: "session_start", description: "Prepare a new chat.", inputSchema: { type: "object", properties: { machine: { type: "string" }, project: { type: "string" }, agent: { type: "string" }, model: { type: "string" }, prompt: { type: "string" }, worktree: { type: "boolean" } }, required: ["machine", "project", "agent", "prompt"] } },
        { name: "session_send", description: "Prepare a message.", inputSchema: { type: "object", properties: { machine: { type: "string" }, session: { type: "string" }, text: { type: "string" } }, required: ["machine", "session", "text"] } },
        { name: "session_stop", description: "Prepare to stop a session.", inputSchema: { type: "object", properties: { machine: { type: "string" }, session: { type: "string" } }, required: ["machine", "session"] } },
        { name: "session_approve", description: "Prepare an approval.", inputSchema: { type: "object", properties: { machine: { type: "string" }, session: { type: "string" }, approval: { type: "string" }, decision: { type: "string" } }, required: ["machine", "session", "approval", "decision"] } },
        { name: "session_answer", description: "Prepare answers.", inputSchema: { type: "object", properties: { machine: { type: "string" }, session: { type: "string" }, approval: { type: "string" }, answers: { type: "object" } }, required: ["machine", "session", "approval", "answers"] } },
        { name: "action_confirm", description: "Carry out a prepared action.", inputSchema: { type: "object", properties: { action: { type: "string" } }, required: ["action"] } },
      );
    }
    return tools;
  }

  private async request(params: Record<string, unknown>) {
    const connection = String(params.connectionId ?? "");
    const sessionId = this.connections.get(connection);
    if (!sessionId) throw new Error("MCP connection is closed or belongs to another client");
    const method = String(params.method ?? "");
    const inner = (params.params ?? {}) as Record<string, unknown>;
    if (method === "tools/list") return { result: { tools: this.tools(sessionId) } };
    if (method !== "tools/call") return { error: { code: -32601, message: "Unsupported MCP method" } };
    const name = String(inner.name ?? "");
    const args = (inner.arguments ?? {}) as Record<string, unknown>;
    try {
      const text = await this.callTool(sessionId, name, args);
      return { result: { content: [{ type: "text", text }] } };
    } catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      return { result: { content: [{ type: "text", text }], isError: true } };
    }
  }

  private async callTool(sessionId: string, name: string, args: Record<string, unknown>): Promise<string> {
    const session = this.catalog.session(sessionId);
    const orchestratorTools: Record<string, string> = {
      sessions_overview: "overview",
      session_read: "read",
      session_start: "start",
      session_send: "send",
      session_stop: "stop",
      session_approve: "approve",
      session_answer: "answer",
      action_confirm: "confirm",
    };
    if (name in orchestratorTools) {
      if (!this.bots?.orchestrates(sessionId) || !this.orchestrator) {
        throw new Error("Only an orchestrator can perform this action");
      }
      const action = orchestratorTools[name]!;
      const method =
        action === "overview" || action === "read" || action === "confirm"
          ? `orchestrator.${action}`
          : "orchestrator.propose";
      const params =
        method === "orchestrator.propose"
          ? { ...args, parent: sessionId, action }
          : { ...args, parent: sessionId };
      return JSON.stringify(await this.orchestrator.handle(method, params));
    }
    switch (name) {
      case "delegate": {
        const task = this.tasks.start({
          parent: sessionId,
          agent: args.agent,
          prompt: args.prompt,
          model: args.model,
          title: args.title,
          branch: args.branch,
        });
        return `Started task ${task.id} with ${task.agent}. Call wait with task "${task.id}" for its answer.`;
      }
      case "wait": {
        const timeout = Number(args.timeout_seconds ?? 600) || 600;
        const task = (await this.tasks.handle("tasks.get", {
          id: args.task,
          wait: Math.min(3000, Math.max(1, timeout)),
        })) as Task;
        return taskText(task);
      }
      case "status":
        if (args.task) return taskText(this.tasks.asTask(this.catalog.session(String(args.task))));
        {
          const list = this.tasks.list(sessionId);
          return list.length ? list.map(taskText).join("\n\n---\n\n") : "No tasks yet.";
        }
      case "send": {
        const task = (await this.tasks.handle("tasks.send", { id: args.task, text: args.message })) as Task;
        return `Sent to task ${task.id}. Call wait for the answer.`;
      }
      case "stop":
        return taskText(this.tasks.stop(String(args.task ?? "")));
      case "tasks_list": {
        const list = this.board.list(typeof args.project === "string" && args.project !== "*" ? args.project : args.project === "*" ? undefined : session.projectId);
        const want = typeof args.status === "string" ? args.status : "";
        const lines = list.filter((task) => !want || task.column === want).map((task) => boardText(task, false));
        return lines.length ? lines.join("\n") : "No tasks on the board here yet.";
      }
      case "task_read": {
        const task = this.board.handle("board.get", {
          ref: args.task,
          session: sessionId,
        }) as { ref: string; title: string; column: string; subtasks: { index: number; text: string; done: boolean; review: boolean; sessionId: string | null }[]; waitingOn: string[]; body: string; path: string };
        const full = boardText(task, true);
        const subs = task.subtasks
          .map((sub) => {
            const state = sub.done ? "done" : sub.review ? "in review" : sub.sessionId ? "sent to an agent" : "open";
            return `${sub.index}. ${sub.text} (${state})`;
          })
          .join("\n");
        return subs ? `${full.split("\n\nFile:")[0]}\n\nSubtasks:\n${subs}\n\nFile: ${task.path}\n\n${task.body}` : full;
      }
      case "task_create": {
        const created = this.board.handle("board.create", {
          session: sessionId,
          title: args.title,
          body: args.description,
          project: args.project,
          status: args.status,
          subtasks: typeof args.subtasks === "string" ? String(args.subtasks).split(",").map((item) => item.trim()) : args.subtasks,
          blockedBy: args.blocked_by,
        }) as { ref: string; title: string; column: string; subtasks: { done: boolean }[]; waitingOn: string[]; body: string; path: string };
        return `Added ${boardText(created, false)}`;
      }
      case "task_update": {
        const updated = this.board.handle("board.update", {
          session: sessionId,
          ref: args.task,
          title: args.title,
          status: args.status,
          body: args.description,
          blockedBy: args.blocked_by,
          addSubtasks: args.add_subtasks,
        }) as { ref: string; title: string; column: string; subtasks: { done: boolean }[]; waitingOn: string[]; body: string; path: string };
        return `Updated ${boardText(updated, false)}`;
      }
      case "task_review": {
        const reviewed = this.board.handle("board.review", { session: sessionId, note: args.note }) as {
          ref: string;
          title: string;
          column: string;
          subtasks: { done: boolean }[];
          waitingOn: string[];
          body: string;
          path: string;
        };
        return `Marked for review. The user ticks it off. ${boardText(reviewed, false)}`;
      }
      case "design_history":
        return JSON.stringify(this.design.handle("design.history", { projectId: session.projectId }));
      case "design_read":
        return JSON.stringify(
          this.design.handle("design.read", {
            projectId: session.projectId,
            ...(args.revision !== undefined ? { revision: Number(args.revision) } : {}),
          }),
        );
      case "design_update": {
        const saved = this.design.handle("design.save", {
          projectId: session.projectId,
          version: Number(args.version),
          html: typeof args.html === "string" ? args.html : undefined,
          css: typeof args.css === "string" ? args.css : undefined,
          purposes: args.purposes as Record<string, string> | undefined,
        }) as { version: number };
        return `Saved design version ${saved.version}`;
      }
      case "design_propose": {
        const proposal = this.design.handle("design.propose", {
          session: sessionId,
          version: Number(args.version),
          html: typeof args.html === "string" ? args.html : undefined,
          css: typeof args.css === "string" ? args.css : undefined,
          purposes: args.purposes as Record<string, string> | undefined,
        }) as number;
        return `Submitted design proposal ${proposal} for review`;
      }
      default:
        throw new Error(`Unknown tool ${name}`);
    }
  }
}
