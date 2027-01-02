import type { Database } from "bun:sqlite";
import { execFileSync } from "node:child_process";
import { workerResources } from "./usage.ts";
import type { ChatApproval, Session, Task } from "@saturn/protocol";

type ChatStatus = { sessionId: string; busy: boolean; background?: number; approvals: ChatApproval[] };
import type { CatalogService } from "./catalog.ts";
import { git, tryGit } from "./git.ts";
import type { ChatService } from "./chat.ts";
import type { HubService } from "./hub.ts";

type Target = {
  machine: string;
  projectId: string;
  agent: string;
  model: string;
  limit: number;
  followups: boolean;
  maxCpu: number | null;
  minFreeMiB: number;
};

type Pool = {
  revision: string;
  targets: Array<{ target: Target; key: string }>;
  jobs: Map<string, { machine: string; key: string; session: string }>;
  reserved: Map<string, number>;
};

type Capacity = {
  active: number;
  receipts: boolean;
  available: boolean | null;
  cpu: number | null;
  freeMiB: number | null;
};

type QueueRow = {
  job: string;
  created: number;
  machine: string | null;
  state: string;
  session: string | null;
  prompt: string;
  revision: string;
  scope: string;
  base: string | null;
};

function id(): string {
  return crypto.randomUUID();
}

function asTarget(value: Record<string, unknown>): Target {
  return {
    machine: String(value.machine ?? ""),
    projectId: String(value.projectId ?? ""),
    agent: String(value.agent ?? ""),
    model: String(value.model ?? ""),
    limit: value.limit == null ? 4 : Number(value.limit),
    followups: value.followups === true,
    maxCpu: value.maxCpu == null ? null : Number(value.maxCpu),
    minFreeMiB: Number(value.minFreeMiB ?? 0),
  };
}

function accepts(load: Capacity, target: Target): boolean {
  return (
    load.active < target.limit &&
    (target.maxCpu == null || (load.cpu != null && load.cpu < target.maxCpu)) &&
    (target.minFreeMiB === 0 || (load.freeMiB != null && load.freeMiB >= target.minFreeMiB))
  );
}

function pressure(load: Capacity): number {
  const cpu = Math.floor((load.cpu ?? 50) / 20);
  const memory =
    load.freeMiB == null ? 1 : load.freeMiB <= 1023 ? 4 : load.freeMiB <= 4095 ? 2 : 0;
  return cpu + memory;
}

export async function checkout(cwd: string): Promise<{ commit: string; dirty: boolean } | null> {
  try {
    const out = execFileSync(
      "git",
      [
        "--no-optional-locks",
        "status",
        "--porcelain=v2",
        "--branch",
        "--no-ahead-behind",
        "--untracked-files=normal",
        "-z",
      ],
      { cwd, encoding: "utf8", timeout: 3000 },
    );
    const lines = out.split("\0");
    const hash = lines[0]?.startsWith("# branch.oid ") ? lines[0].slice("# branch.oid ".length) : "";
    if (!/^[0-9a-f]{40}([0-9a-f]{24})?$/.test(hash)) return null;
    return {
      commit: hash,
      dirty: lines.some((line) => line && !line.startsWith("# ")),
    };
  } catch {
    return null;
  }
}

export class WorkersService {
  private readonly db: Database;
  private readonly catalog: CatalogService;
  private readonly chats: ChatService;
  private readonly hub: HubService;
  private readonly pools = new Map<string, Pool>();
  private launching = Promise.resolve();
  private closed = false;
  private timer: ReturnType<typeof setInterval> | null = null;

  constructor(db: Database, catalog: CatalogService, chats: ChatService, hub: HubService) {
    this.db = db;
    this.catalog = catalog;
    this.chats = chats;
    this.hub = hub;
    this.db.run(`create table if not exists worker_queue (
      job text primary key,
      parent text not null,
      created integer not null,
      revision text not null,
      prompt text not null,
      machine text,
      state text not null,
      session text,
      scope text not null,
      base_commit text
    )`);
    this.db.run("create index if not exists worker_parent on worker_queue(parent,created)");
    this.db.run("update worker_queue set state='check' where state='launching'");
    this.timer = setInterval(() => void this.pump(), 1000);
  }

  close(): void {
    this.closed = true;
    if (this.timer) clearInterval(this.timer);
  }

  async clear(): Promise<void> {
    this.pools.clear();
  }

  supports(method: string): boolean {
    return (
      method === "workers.queue" ||
      method === "workers.pending" ||
      method === "workers.enqueue" ||
      method === "workers.dismiss" ||
      method === "workers.cancel" ||
      method === "workers.resume" ||
      method === "workers.start" ||
      method === "workers.list" ||
      method === "workers.send" ||
      method === "workers.jobs" ||
      method === "workers.configure" ||
      method === "workers.result" ||
      method === "workers.capacity" ||
      method === "workers.receive"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "workers.capacity") return this.capacity(params);
    if (method === "workers.receive") return this.receive(params);
    const parentId = String(params.parent ?? "");
    const parent = this.catalog.session(parentId);
    if (parent.archived || parent.view !== "chat" || parent.parentId) {
      throw new Error("Select an active root chat");
    }
    const sameCommit = params.sameCommit === true;
    const base =
      (method === "workers.start" || method === "workers.enqueue") && sameCommit
        ? git(parent.cwd, ["rev-parse", "--verify", "HEAD^{commit}"])
        : null;
    if (
      method === "workers.queue" ||
      method === "workers.pending" ||
      method === "workers.enqueue" ||
      method === "workers.resume" ||
      method === "workers.dismiss" ||
      method === "workers.cancel"
    ) {
      return this.manage(method, this.pools.get(parentId), params, base);
    }
    if (method === "workers.configure") return this.configure(parentId, params);
    const pool = this.pools.get(parentId);
    if (method === "workers.jobs") {
      if (!pool) return [];
      return [...pool.jobs.entries()]
        .filter(([, job]) => {
          try {
            return this.hub.key(job.machine) === job.key;
          } catch {
            return false;
          }
        })
        .map(([job, value]) => ({ job, machine: value.machine, session: value.session }));
    }
    if (method === "workers.list") {
      if (!pool) return [];
      return pool.targets
        .filter(({ target, key }) => {
          try {
            return this.hub.key(target.machine) === key;
          } catch {
            return false;
          }
        })
        .map(({ target }) => target);
    }
    if (!pool) throw new Error("No workers enabled for this chat");
    if (method === "workers.send") return this.send(parentId, pool, params);
    if (method === "workers.result") return this.result(parentId, pool, params);
    if (method !== "workers.start") throw new Error("Unknown worker action");
    const prompt = String(params.prompt ?? "");
    if (!prompt.trim()) throw new Error("Write a task brief");
    return this.launchJob(
      parentId,
      typeof params.machine === "string" ? params.machine : null,
      pool.revision,
      prompt,
      base,
      Math.min(Number(params.wait ?? 0) || 0, 60),
      null,
    );
  }

  capacity(params: Record<string, unknown>): Capacity {
    const load = workerResources();
    const cpu = load.cpu;
    const freeMiB = load.freeMiB;
    let available: boolean | null = null;
    if (typeof params.base === "string") {
      const hash = params.base;
      if (!/^[0-9a-f]{40}([0-9a-f]{24})?$/.test(hash)) throw new Error("Invalid Git commit");
      const project = this.catalog.project(String(params.projectId ?? ""));
      const repo = project.repos[0]?.path ?? "";
      available = tryGit(repo, ["--no-lazy-fetch", "cat-file", "-t", hash]) === "commit";
    }
    return {
      active: this.chats.workerLoad(),
      receipts: false,
      available,
      cpu,
      freeMiB,
    };
  }

  private async receive(params: Record<string, unknown>): Promise<boolean> {
    const target = asTarget((params.target ?? {}) as Record<string, unknown>);
    const text = String(params.text ?? "");
    const sessionId = String(params.id ?? "");
    if (!target.followups || target.limit < 1 || target.limit > 32 || !text.trim() || text.length > 65536) {
      throw new Error("Invalid worker follow-up");
    }
    const session = this.catalog.session(sessionId);
    if (
      session.archived ||
      session.projectId !== target.projectId ||
      session.view !== "chat" ||
      session.parentId ||
      session.agent !== target.agent ||
      (target.model && session.model !== target.model) ||
      session.access !== "ask"
    ) {
      throw new Error("Worker session changed. Check the remote chat.");
    }
    if (this.chats.isBusy(sessionId)) throw new Error("Worker is busy or waiting for approval");
    if (!accepts(this.capacity({}), target)) throw new Error("Worker at capacity");
    this.chats.sendText(sessionId, text.trim());
    return true;
  }

  private configure(parent: string, params: Record<string, unknown>): boolean {
    const list = params.targets;
    if (!Array.isArray(list)) throw new Error("Choose worker machines");
    const targets: Array<{ target: Target; key: string }> = [];
    for (const raw of list) {
      const target = asTarget(raw as Record<string, unknown>);
      if (target.limit < 1 || target.limit > 32) throw new Error("Choose a chat limit between 1 and 32");
      if (targets.some((item) => item.target.machine === target.machine)) {
        throw new Error("Select each machine once");
      }
      if (
        (target.maxCpu != null && (target.maxCpu < 1 || target.maxCpu > 100)) ||
        target.minFreeMiB > 16_777_216
      ) {
        throw new Error("Invalid worker resource limits");
      }
      targets.push({ target, key: this.hub.key(target.machine) });
    }
    const pool = this.pools.get(parent) ?? { revision: "", targets: [], jobs: new Map(), reserved: new Map() };
    for (const [job, value] of [...pool.jobs]) {
      const keep = targets.some(
        ({ target, key }) =>
          value.machine === target.machine &&
          value.key === key &&
          pool.targets.some(
            (old) =>
              old.target.machine === target.machine &&
              old.target.projectId === target.projectId &&
              old.target.agent === target.agent &&
              old.target.model === target.model,
          ),
      );
      if (!keep) pool.jobs.delete(job);
    }
    pool.revision = id();
    pool.targets = targets;
    this.pools.set(parent, pool);
    return true;
  }

  private manage(
    method: string,
    pool: Pool | undefined,
    params: Record<string, unknown>,
    base: string | null,
  ): unknown {
    const parent = String(params.parent ?? "");
    const revision = pool?.revision ?? "";
    if (method === "workers.queue" || method === "workers.pending") {
      const owner = method === "workers.queue";
      const rows = this.db
        .prepare(
          `select job, created, machine, state, session, prompt, revision, scope, base_commit
           from worker_queue where parent=? and state!='direct' and (? or revision=?)
           order by created, rowid`,
        )
        .all(parent, owner ? 1 : 0, revision) as Array<{
        job: string;
        created: number;
        machine: string | null;
        state: string;
        session: string | null;
        prompt: string;
        revision: string;
        scope: string;
        base_commit: string | null;
      }>;
      return rows.map((row) => {
        let state = row.state;
        if (state === "pending" && row.revision !== revision) state = "paused";
        const item: Record<string, unknown> = {
          base: row.base_commit,
          job: row.job,
          created: row.created,
          machine: row.machine,
          state,
          session: row.session,
        };
        if (owner) {
          item.prompt = row.prompt;
          if (state === "paused") {
            const saved = JSON.parse(row.scope || "{}") as Record<string, [string, string, string, string]>;
            item.previous = Object.entries(saved).map(([machine, [, project, agent, model]]) => ({
              machine,
              projectId: project,
              agent,
              model,
            }));
          }
        }
        return item;
      });
    }
    if (method === "workers.enqueue") {
      const prompt = String(params.prompt ?? "");
      if (!prompt.trim() || prompt.length > 65536) throw new Error("Provide a brief up to 64 KiB");
      const scope = this.scope(pool ?? this.missing(), typeof params.machine === "string" ? params.machine : null);
      const job = id();
      const pending = this.db
        .prepare("select count(*) as n from worker_queue where parent=? and state='pending'")
        .get(parent) as { n: number };
      if (pending.n >= 100) throw new Error("Queue full (100 pending jobs per chat)");
      this.db
        .prepare(
          `insert into worker_queue(job,parent,created,revision,prompt,machine,state,scope,base_commit)
           values (?,?,?,?,?,?, 'pending', ?, ?)`,
        )
        .run(
          job,
          parent,
          Date.now(),
          revision,
          prompt,
          typeof params.machine === "string" ? params.machine : null,
          scope,
          typeof base === "string" ? base : null,
        );
      return { job, base };
    }
    if (method === "workers.dismiss" || method === "workers.cancel") {
      const dismiss = method === "workers.dismiss";
      const changed = this.db
        .prepare(
          `delete from worker_queue where job=? and parent=? and ((? and state in ('check','launched','direct')) or (not ? and state='pending'))`,
        )
        .run(String(params.job ?? ""), parent, dismiss ? 1 : 0, dismiss ? 1 : 0);
      if (changed.changes !== 1) throw new Error("Job missing or already launching");
      return true;
    }
    if (method === "workers.resume") {
      const row = this.db
        .prepare("select machine, scope from worker_queue where job=? and parent=? and state='pending'")
        .get(String(params.job ?? ""), parent) as { machine: string | null; scope: string } | undefined;
      if (!row) throw new Error("Job missing or already launching");
      if (!pool) throw new Error("Save worker access first");
      const current = this.scope(pool, row.machine);
      if (current !== row.scope) {
        throw new Error("Restore the original machines, projects, agents and models before resuming");
      }
      this.db
        .prepare("update worker_queue set revision=? where job=? and parent=? and state='pending'")
        .run(revision, String(params.job ?? ""), parent);
      return true;
    }
    throw new Error("Unknown queue action");
  }

  private missing(): Pool {
    throw new Error("No worker access");
  }

  private scope(pool: Pool, machine: string | null): string {
    const targets: Record<string, [string, string, string, string]> = {};
    for (const { target, key } of pool.targets) {
      if (machine && machine !== target.machine) continue;
      if (this.hub.key(target.machine) !== key) {
        throw new Error("Machine identity changed. Review access first.");
      }
      targets[target.machine] = [key, target.projectId, target.agent, target.model];
    }
    if (!Object.keys(targets).length) throw new Error("No matching approved workers");
    return JSON.stringify(targets);
  }

  private async send(parent: string, pool: Pool, params: Record<string, unknown>): Promise<boolean> {
    const job = String(params.job ?? "");
    const text = String(params.prompt ?? "");
    if (!text.trim() || text.length > 65536) throw new Error("Write a follow-up of at most 64 KiB");
    const revision = pool.revision;
    await this.withLaunch(async () => {
      const grant = this.pools.get(parent);
      if (!grant || grant.revision !== revision) throw new Error("Worker access changed");
      const found = grant.jobs.get(job);
      if (!found) throw new Error("Unknown worker job");
      const target = grant.targets.find(
        (item) => item.target.machine === found.machine && item.key === found.key && item.target.followups,
      );
      if (!target) throw new Error("Follow-ups disabled for this worker");
      const client = this.hub.worker(found.machine, found.key);
      await Promise.race([
        (client as unknown as { call(method: string, params: unknown): Promise<unknown> }).call(
          "workers.receive",
          { id: found.session, target: target.target, text },
        ),
        Bun.sleep(10_000).then(() => {
          throw new Error("Delivery uncertain. Check the session before retrying.");
        }),
      ]);
    });
    return true;
  }

  private async result(parent: string, pool: Pool, params: Record<string, unknown>) {
    const job = String(params.job ?? "");
    const found = pool.jobs.get(job);
    if (!found) throw new Error("Unknown worker job");
    if (!pool.targets.some((item) => item.target.machine === found.machine && item.key === found.key)) {
      throw new Error("Worker access revoked");
    }
    const client = this.hub.worker(found.machine, found.key);
    const wait = Math.min(Number(params.wait ?? 0) || 0, 60);
    const task = (await (
      client as unknown as { call(method: string, params: unknown): Promise<Task> }
    ).call("tasks.get", { id: found.session, wait, checkout: true })) as Task & {
      checkout?: { commit: string; dirty: boolean };
    };
    const guard = this.pools.get(parent)?.jobs.get(job);
    if (!guard || guard.key !== found.key || guard.session !== found.session) {
      throw new Error("Access revoked while waiting");
    }
    return { machine: found.machine, job, task };
  }

  private async withLaunch<T>(fn: () => Promise<T>): Promise<T> {
    let release: () => void = () => {};
    const previous = this.launching;
    this.launching = new Promise<void>((resolve) => {
      release = resolve;
    });
    await previous;
    try {
      return await fn();
    } finally {
      release();
    }
  }

  private async launchJob(
    parent: string,
    machine: string | null,
    revision: string,
    prompt: string,
    base: string | null,
    wait: number,
    queued: string | null,
  ): Promise<unknown> {
    if (base && !/^[0-9a-f]{40}([0-9a-f]{24})?$/.test(base)) throw new Error("Invalid Git commit");
    const deadline = Date.now() + wait * 1000;
    return this.withLaunch(async () => {
      let selected: { load: Capacity; assigned: number; target: Target; key: string } | undefined;
      for (;;) {
        const pool = this.pools.get(parent);
        if (!pool || pool.revision !== revision) {
          throw new Error(wait ? "Worker access changed while waiting" : "Worker access changed");
        }
        const probes = await Promise.all(
          pool.targets
            .filter(({ target }) => !machine || machine === target.machine)
            .map(async ({ target, key }) => {
              try {
                const client = this.hub.worker(target.machine, key);
                const load = (await Promise.race([
                  (
                    client as unknown as { call(method: string, params: unknown): Promise<Capacity> }
                  ).call("workers.capacity", { base, projectId: target.projectId }),
                  Bun.sleep(3000).then(() => null),
                ])) as Capacity | null;
                if (!load) return null;
                const assigned =
                  [...pool.jobs.values()].filter((job) => job.machine === target.machine).length +
                  (pool.reserved.get(target.machine) ?? 0);
                return { load, assigned, target, key };
              } catch {
                return null;
              }
            }),
        );
        const online = probes.filter((item): item is NonNullable<typeof item> => !!item);
        if (!online.length) throw new Error("No approved worker is online");
        const matching = online.filter((item) => !base || item.load.available === true);
        if (!matching.length) {
          throw new Error("No online worker has the requested commit. Sync the repositories first.");
        }
        const ready = matching
          .filter((item) => accepts(item.load, item.target))
          .sort((a, b) => {
            const util = a.load.active * b.target.limit - b.load.active * a.target.limit;
            if (util) return util;
            const press = pressure(a.load) - pressure(b.load);
            if (press) return press;
            return a.assigned * b.target.limit - b.assigned * a.target.limit;
          });
        if (ready[0]) {
          if (wait && Date.now() > deadline) throw new Error("Timed out waiting for worker capacity");
          const pick = ready[0];
          pool.reserved.set(pick.target.machine, (pool.reserved.get(pick.target.machine) ?? 0) + 1);
          selected = pick;
          break;
        }
        if (Date.now() >= deadline) {
          throw new Error(
            "All selected workers are at capacity. Wait for a job to finish before starting another.",
          );
        }
        await Bun.sleep(Math.min(500, Math.max(0, deadline - Date.now())));
      }
    if (!selected) throw new Error("No approved worker is online");
    const pool = this.pools.get(parent);
    if (!pool || pool.revision !== revision) {
      throw new Error("Worker access changed during selection");
    }
    const release = () => {
      const current = pool.reserved.get(selected.target.machine) ?? 0;
      if (current <= 1) pool.reserved.delete(selected.target.machine);
      else pool.reserved.set(selected.target.machine, current - 1);
    };
    const client = this.hub.worker(selected.target.machine, selected.key);
    const job = queued ?? this.claimDirect(parent, pool, selected.target.machine, base);
    if (queued) this.claim(parent, queued, pool, selected.target.machine);
    let session: Session;
    try {
      session = (await Promise.race([
        (client as unknown as { call(method: string, params: unknown): Promise<Session> }).call(
          "compose.start",
          {
            projectId: selected.target.projectId,
            agent: selected.target.agent,
            model: selected.target.model,
            prompt,
            view: "chat",
            access: "ask",
            worktree: true,
            base,
          },
        ),
        Bun.sleep(90_000).then(() => {
          throw new Error(`Launch uncertain. Check ${selected.target.machine} before retrying.`);
        }),
      ])) as Session;
    } catch (error) {
      release();
      this.finish(job, null, !queued);
      throw new Error(
        `${error instanceof Error ? error.message : String(error)}. Inspect worker job ${job} before retrying.`,
      );
    }
    this.finish(job, session.id, !queued);
    release();
    const current = this.pools.get(parent);
    if (!current || current.revision !== revision) {
      throw new Error("Access changed during launch. Check the remote session before retrying.");
    }
    current.jobs.set(job, {
      machine: selected.target.machine,
      key: selected.key,
      session: session.id,
    });
    return {
      job,
      machine: selected.target.machine,
      session: session.id,
      branch: session.branch,
      base,
    };
    });
  }

  private claim(parent: string, job: string, pool: Pool, machine: string): void {
    const target = this.scope(pool, machine);
    const changed = this.db
      .prepare(
        `update worker_queue set state='launching', machine=?, prompt='', scope=?
         where parent=? and job=? and state='pending' and revision=?`,
      )
      .run(machine, target, parent, job, pool.revision);
    if (changed.changes !== 1) throw new Error("Job no longer pending");
  }

  private claimDirect(parent: string, pool: Pool, machine: string, base: string | null): string {
    const dispatch = id();
    const target = this.scope(pool, machine);
    this.db
      .prepare(
        `insert into worker_queue(job,parent,created,revision,prompt,machine,state,scope,base_commit)
         values (?,?,?,?, '', ?, 'launching', ?, ?)`,
      )
      .run(dispatch, parent, Date.now(), pool.revision, machine, target, base);
    return dispatch;
  }

  private finish(job: string, session: string | null, direct: boolean): void {
    this.db
      .prepare("update worker_queue set state=?, session=? where job=? and state='launching'")
      .run(session ? (direct ? "direct" : "launched") : "check", session, job);
  }

  private async pump(): Promise<void> {
    if (this.closed) return;
    for (const [parent, pool] of this.pools) {
      if (!pool.targets.length) continue;
      try {
        const session = this.catalog.session(parent);
        if (session.archived || session.parentId || session.view !== "chat") continue;
      } catch {
        continue;
      }
      const rows = this.db
        .prepare(
          `select rowid, job, machine, prompt, base_commit from worker_queue
           where parent=? and revision=? and state='pending' order by rowid`,
        )
        .all(parent, pool.revision) as Array<{
        job: string;
        machine: string | null;
        prompt: string;
        base_commit: string | null;
      }>;
      const blocked = new Set<string>();
      for (const row of rows) {
        const stamp = `${row.machine ?? ""}:${row.base_commit ?? ""}`;
        if (blocked.has(stamp)) continue;
        try {
          await this.launchJob(
            parent,
            row.machine,
            pool.revision,
            row.prompt,
            row.base_commit,
            0,
            row.job,
          );
        } catch {
          blocked.add(stamp);
        }
      }
    }
  }
}

export type { QueueRow };
export type { ChatStatus };
