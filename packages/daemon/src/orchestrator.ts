import type {
  AgentDef,
  ChatAnswers,
  ChatApproval,
  ChatItem,
  ChatState,
  Project,
  Session,
} from "@saturn/protocol";
import type { BotService } from "./bots.ts";
import type { CatalogService } from "./catalog.ts";
import type { HubService } from "./hub.ts";

const READ_TIMEOUT = 15_000;
const START_TIMEOUT = 90_000;
const EXPIRES = 15 * 60_000;
const RECENT = 7 * 24 * 3_600_000;
const MAX_SESSIONS = 40;
const MAX_TEXT = 65_536;

type LocalCall = (method: string, params: Record<string, unknown>) => Promise<unknown> | unknown;

type Machine = { name: string; remote: boolean };

type Action =
  | { kind: "start"; project: Project; agent: string; model: string; prompt: string; worktree: boolean }
  | { kind: "send"; session: Session; text: string }
  | { kind: "stop"; session: Session }
  | { kind: "approve"; session: Session; approval: ChatApproval; decision: string }
  | { kind: "answer"; session: Session; approval: ChatApproval; answers: ChatAnswers };

type Pending = {
  parent: string;
  turn: number;
  created: number;
  machine: Machine;
  action: Action;
};

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString("base64url");
}

function cut(text: string, max: number): string {
  const chars = [...text];
  if (chars.length <= max) return text;
  return `${chars.slice(0, max).join("")}… [cut short]`;
}

function titleFrom(text: string, max: number): string {
  const line = text.split("\n").find((item) => item.trim())?.trim() ?? "";
  const chars = [...line];
  if (chars.length > max) return `${chars.slice(0, max - 1).join("").trimEnd()}…`;
  return line;
}

function sameApproval(a: ChatApproval, b: ChatApproval): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** Lets orchestrator threads see and steer chats after the user replies. */
export class OrchestratorService {
  private readonly catalog: CatalogService;
  private readonly hub: HubService;
  private readonly bots: BotService;
  private local: LocalCall = () => {
    throw new Error("Orchestrator is not ready");
  };
  private readonly turns = new Map<string, number>();
  private readonly pending = new Map<string, Pending>();

  constructor(catalog: CatalogService, hub: HubService, bots: BotService) {
    this.catalog = catalog;
    this.hub = hub;
    this.bots = bots;
  }

  setLocal(local: LocalCall): void {
    this.local = local;
  }

  supports(method: string): boolean {
    return method.startsWith("orchestrator.");
  }

  userWrote(session: string): void {
    this.turns.set(session, (this.turns.get(session) ?? 0) + 1);
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    const parent = String(params.parent ?? "");
    const allowed = this.bots.orchestrates(parent);
    if (method === "orchestrator.enabled") return allowed;
    if (!allowed) throw new Error("Only an orchestrator bot can do this");
    switch (method) {
      case "orchestrator.overview":
        return this.overview();
      case "orchestrator.read":
        return this.read(params);
      case "orchestrator.propose":
        return this.propose(parent, params);
      case "orchestrator.confirm":
        return this.confirm(parent, String(params.action ?? ""));
      default:
        throw new Error("Unknown orchestrator method");
    }
  }

  private machineName(): string {
    return String((this.catalog.handle("hello", {}) as { machine: string }).machine);
  }

  private find(name: string): Machine {
    if (name === this.machineName()) return { name, remote: false };
    const env = this.hub.environments().find((item) => item.name === name);
    if (!env) throw new Error(`No machine named ${name}. sessions_overview lists them.`);
    return { name, remote: true };
  }

  private async call(machine: Machine, method: string, params: Record<string, unknown>, limit: number): Promise<unknown> {
    const work = machine.remote
      ? this.hub.handle("hub.call", { name: machine.name, method, params })
      : Promise.resolve(this.local(method, params));
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      return await Promise.race([
        work,
        new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error(`${machine.name} did not answer in time`)), limit);
        }),
      ]);
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  private async session(machine: Machine, sid: string): Promise<Session> {
    const list = (await this.call(machine, "sessions.list", {}, READ_TIMEOUT)) as Session[];
    const session = list.find((item) => item.id === sid);
    if (!session) throw new Error(`No open session ${sid} on ${machine.name}`);
    if (session.view !== "chat") throw new Error("That session is a terminal. Only chats can be read or steered.");
    return session;
  }

  private async chat(machine: Machine, sid: string): Promise<ChatState> {
    return (await this.call(machine, "chat.get", { id: sid }, READ_TIMEOUT)) as ChatState;
  }

  private async approval(machine: Machine, sid: string, approval: string): Promise<ChatApproval> {
    const found = (await this.chat(machine, sid)).approvals.find((item) => item.id === approval);
    if (!found) throw new Error("The session no longer waits for this");
    return found;
  }

  private async overview(): Promise<unknown> {
    const me = this.machineName();
    const machines: Machine[] = [{ name: me, remote: false }];
    const unreachable: string[] = [];
    for (const env of this.hub.environments()) {
      if (env.name === me) continue;
      if (env.online) machines.push({ name: env.name, remote: true });
      else unreachable.push(env.name);
    }
    const found = await Promise.all(
      machines.map(async (machine) => {
        try {
          return await this.machineOverview(machine);
        } catch (error) {
          return { machine: machine.name, error: error instanceof Error ? error.message : String(error) };
        }
      }),
    );
    return { machines: found, unreachable };
  }

  private async machineOverview(machine: Machine): Promise<unknown> {
    const [projects, agents, sessions, statuses] = await Promise.all([
      this.call(machine, "projects.list", {}, READ_TIMEOUT) as Promise<Project[]>,
      this.call(machine, "agents.list", {}, READ_TIMEOUT) as Promise<AgentDef[]>,
      this.call(machine, "sessions.list", {}, READ_TIMEOUT) as Promise<Session[]>,
      this.call(machine, "chat.statuses", {}, READ_TIMEOUT) as Promise<
        { sessionId: string; busy: boolean; approvals: ChatApproval[] }[]
      >,
    ]);
    const live = new Map(statuses.map((item) => [item.sessionId, item]));
    const now = Date.now();
    let rows = sessions
      .filter((session) => session.view === "chat" && !(!machine.remote && this.bots.orchestrates(session.id)))
      .map((session) => {
        const status = live.get(session.id);
        const waiting = !!status?.approvals.length;
        const busy = !!status?.busy;
        return { waiting, busy, session };
      })
      .filter(
        ({ waiting, busy, session }) =>
          waiting || (!session.parentId && (busy || now - session.lastActivity < RECENT)),
      );
    rows.sort((a, b) => Number(b.waiting) - Number(a.waiting) || Number(b.busy) - Number(a.busy) || b.session.lastActivity - a.session.lastActivity);
    const omitted = Math.max(0, rows.length - MAX_SESSIONS);
    rows = rows.slice(0, MAX_SESSIONS);
    return {
      machine: machine.name,
      projects: projects.filter((project) => project.id !== "wiki").map((project) => project.name),
      agents: agents
        .filter((agent) => agent.chat && agent.installed !== false)
        .map((agent) => ({ agent: agent.name, models: agent.models })),
      sessions: rows.map(({ waiting, busy, session }) => ({
        session: session.id,
        title: session.title,
        project: projects.find((project) => project.id === session.projectId)?.name,
        branch: session.branch,
        agent: session.agent,
        status: waiting ? "waiting for the user" : busy ? "working" : "idle",
        waitsFor: live.get(session.id)?.approvals.map((item) => item.title) ?? [],
        minutesSinceActivity: Math.max(0, now - session.lastActivity) / 60_000,
      })),
      olderSessionsOmitted: omitted,
    };
  }

  private async read(params: Record<string, unknown>): Promise<unknown> {
    const machine = this.find(String(params.machine ?? ""));
    const session = await this.session(machine, String(params.session ?? ""));
    const chat = await this.chat(machine, session.id);
    const limit = Math.min(20, Math.max(1, Number(params.messages ?? 4) || 4));
    const messages: { from: string; text: string }[] = [];
    for (const item of [...chat.items].reverse()) {
      const row = messageOf(item);
      if (!row) continue;
      messages.push(row);
      if (messages.length >= limit) break;
    }
    messages.reverse();
    return {
      title: session.title,
      loading: !chat.ready,
      working: chat.busy,
      waitsFor: chat.approvals,
      messages,
    };
  }

  private checkAnswers(approval: ChatApproval, answers: ChatAnswers): void {
    const questions = approval.questions ?? [];
    if (!questions.length) throw new Error("This is a request for approval, not a question. Use session_approve.");
    if (questions.some((question) => question.secret)) {
      throw new Error("The session asks for a secret. The user must enter it in that chat.");
    }
    if (!Object.keys(answers).length || Object.values(answers).some((value) => !value.length)) {
      throw new Error("Answer at least one question");
    }
    for (const [id, picked] of Object.entries(answers)) {
      const question = questions.find((item) => item.id === id);
      if (!question) throw new Error(`Unknown question ${id}`);
      if (!question.multi && picked.length !== 1) throw new Error(`Pick one answer to: ${question.question}`);
      if (
        !question.other &&
        question.options.length &&
        picked.some((answer) => !question.options.some((option) => option.label === answer))
      ) {
        throw new Error(`Use the exact option labels for: ${question.question}`);
      }
    }
  }

  private text(value: unknown): string {
    const text = String(value ?? "").trim();
    if (!text || text.length > MAX_TEXT) throw new Error("Write a message of at most 64 KiB");
    return text;
  }

  private async target(machine: Machine, sid: string): Promise<Session> {
    if (!machine.remote && this.bots.orchestrates(sid)) {
      throw new Error("An orchestrator cannot act on an orchestrator's chat");
    }
    return this.session(machine, sid);
  }

  private async propose(parent: string, params: Record<string, unknown>): Promise<unknown> {
    const machine = this.find(String(params.machine ?? ""));
    const actionName = String(params.action ?? "");
    let action: Action;
    if (actionName === "start") {
      const prompt = this.text(params.prompt);
      const projects = (await this.call(machine, "projects.list", {}, READ_TIMEOUT)) as Project[];
      const want = String(params.project ?? "");
      const hits = projects.filter((project) => project.id === want || project.name.toLowerCase() === want.toLowerCase());
      if (!hits[0]) throw new Error(`No project named ${want} on ${machine.name}`);
      if (hits.length > 1) throw new Error(`Several projects are named ${want} on ${machine.name}`);
      const agents = (await this.call(machine, "agents.list", {}, READ_TIMEOUT)) as AgentDef[];
      const agent = String(params.agent ?? "");
      if (!agents.some((item) => item.name === agent && item.chat && item.installed !== false)) {
        throw new Error(`${agent} cannot chat on ${machine.name}`);
      }
      action = {
        kind: "start",
        project: hits[0],
        agent,
        model: typeof params.model === "string" ? params.model : "",
        prompt,
        worktree: params.worktree !== false,
      };
    } else if (actionName === "send") {
      action = { kind: "send", text: this.text(params.text), session: await this.target(machine, String(params.session ?? "")) };
    } else if (actionName === "stop") {
      action = { kind: "stop", session: await this.target(machine, String(params.session ?? "")) };
    } else if (actionName === "approve") {
      const decision = String(params.decision ?? "");
      if (decision === "always") {
        throw new Error("Only allow or deny once here. Standing permission is given in the chat itself.");
      }
      const session = await this.target(machine, String(params.session ?? ""));
      const approval = await this.approval(machine, session.id, String(params.approval ?? ""));
      if ((approval.questions ?? []).length && decision !== "deny") {
        throw new Error("The session asks a question. Use session_answer.");
      }
      action = { kind: "approve", session, approval, decision };
    } else if (actionName === "answer") {
      const session = await this.target(machine, String(params.session ?? ""));
      const approval = await this.approval(machine, session.id, String(params.approval ?? ""));
      const answers = (params.answers ?? {}) as ChatAnswers;
      this.checkAnswers(approval, answers);
      action = { kind: "answer", session, approval, answers };
    } else {
      throw new Error("Unknown orchestrator action");
    }
    const now = Date.now();
    for (const [key, pending] of this.pending) {
      if (now - pending.created >= EXPIRES) this.pending.delete(key);
    }
    const key = newId();
    this.pending.set(key, {
      parent,
      turn: this.turns.get(parent) ?? 0,
      created: now,
      machine,
      action,
    });
    return {
      action: key,
      will: describe(machine.name, action),
      next: "Nothing has happened yet. Tell the user, ask for a yes and end your turn. Call action_confirm after they agree.",
    };
  }

  private claim(parent: string, action: string): Pending {
    const pending = this.pending.get(action);
    if (!pending || pending.parent !== parent || Date.now() - pending.created >= EXPIRES) {
      throw new Error("Unknown, expired or already used action. Prepare it again.");
    }
    if ((this.turns.get(parent) ?? 0) <= pending.turn) {
      throw new Error("The user has not replied yet. Tell them what will happen, ask for a yes and end your turn.");
    }
    this.pending.delete(action);
    return pending;
  }

  private async confirm(parent: string, actionId: string): Promise<unknown> {
    const pending = this.claim(parent, actionId);
    const { machine, action } = pending;
    const uncertain = (error: unknown) => {
      const message = error instanceof Error ? error.message : String(error);
      throw new Error(`${message}. The outcome is uncertain. Read the session before trying again.`);
    };
    try {
      if (action.kind === "start") {
        const session = (await this.call(
          machine,
          "compose.start",
          {
            projectId: action.project.id,
            agent: action.agent,
            model: action.model,
            prompt: action.prompt,
            view: "chat",
            access: "ask",
            worktree: action.worktree,
          },
          START_TIMEOUT,
        )) as Session;
        return { started: session.id, title: session.title, machine: machine.name, branch: session.branch };
      }
      if (action.kind === "send") {
        const chat = await this.chat(machine, action.session.id);
        if (chat.approvals.length) throw new Error("The session waits for an approval or answer. Handle that first.");
        if (chat.busy) throw new Error("The session is working. Wait until it is done, or stop it first.");
        await this.call(machine, "chat.send", { id: action.session.id, text: action.text }, READ_TIMEOUT);
        return { sent: titleFrom(action.text, 80), session: action.session.id };
      }
      if (action.kind === "stop") {
        await this.call(machine, "chat.interrupt", { id: action.session.id }, READ_TIMEOUT);
        return { "asked to stop": action.session.title };
      }
      const current = await this.approval(machine, action.session.id, action.approval.id);
      if (!sameApproval(current, action.approval)) {
        throw new Error("What the session waits for has changed. Prepare it again.");
      }
      if (action.kind === "approve") {
        await this.call(
          machine,
          "chat.approve",
          { id: action.session.id, approval: action.approval.id, decision: action.decision },
          READ_TIMEOUT,
        );
        return { decided: action.decision, session: action.session.title };
      }
      await this.call(
        machine,
        "chat.answer",
        { id: action.session.id, approval: action.approval.id, answers: action.answers },
        READ_TIMEOUT,
      );
      return { answered: action.session.title };
    } catch (error) {
      if (error instanceof Error && error.message.includes("Prepare it again")) throw error;
      if (error instanceof Error && (error.message.includes("waits for") || error.message.includes("working"))) throw error;
      uncertain(error);
    }
  }
}

function messageOf(item: ChatItem): { from: string; text: string } | null {
  if (item.kind === "user") return { from: "user", text: cut(item.text, 6000) };
  if (item.kind === "assistant") return { from: "agent", text: cut(item.text, 6000) };
  if (item.kind === "notice") return { from: "notice", text: cut(item.text, 6000) };
  return null;
}

function describe(machine: string, action: Action): unknown {
  if (action.kind === "start") {
    return {
      start: action.agent,
      model: action.model,
      machine,
      project: action.project.name,
      where: action.worktree ? "a new worktree" : "the project's normal checkout",
      prompt: action.prompt,
    };
  }
  if (action.kind === "send") return { sendTo: action.session.title, machine, text: action.text };
  if (action.kind === "stop") return { stop: action.session.title, machine };
  if (action.kind === "approve") {
    return {
      decision: action.decision,
      session: action.session.title,
      machine,
      title: action.approval.title,
      detail: action.approval.detail,
    };
  }
  return {
    answer: action.session.title,
    machine,
    questions: action.approval.questions,
    answers: action.answers,
  };
}
