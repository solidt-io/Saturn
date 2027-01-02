import {
  closeSync,
  existsSync,
  openSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  readSync,
  statSync,
} from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import type { Access, ChatDriver } from "@saturn/protocol";

export type Proc = { pid: number; ppid: number; comm: string; ticks: number };

export type FoundAgent = {
  driver: ChatDriver;
  ref: string;
  access: Access;
  /** The Codex home the CLI runs with, which tells its login. */
  home: string | null;
};

export type Rollout = { id: string; cwd: string };
export type RolloutFile = { file: string; mtime: number };

const TICK_MS = 10;
const FULL = new Set([
  "--dangerously-skip-permissions",
  "--dangerously-bypass-approvals-and-sandbox",
  "--yolo",
]);
const CODEX_NAME = /^\.?codex(-wrapped)?$/;
const METAS = new Map<string, Rollout | null>();

function envDir(name: string, fallback: string): string {
  const value = process.env[name];
  return value ? value : join(homedir(), fallback);
}

export function claudeHome(): string {
  return envDir("CLAUDE_CONFIG_DIR", ".claude");
}

export function codexHome(): string {
  return envDir("CODEX_HOME", ".codex");
}

export function accessOf(args: string[]): Access {
  if (args.some((arg) => FULL.has(arg) || arg === "--permission-mode=bypassPermissions")) {
    return "full";
  }
  const modes: string[] = [];
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--permission-mode" && args[i + 1]) modes.push(args[i + 1]!);
    else if (args[i]?.startsWith("--permission-mode=")) {
      modes.push(args[i]!.slice("--permission-mode=".length));
    }
  }
  if (modes.includes("bypassPermissions")) return "full";
  if (modes.includes("auto") || args.includes("--approve-for-me")) return "auto";
  return "ask";
}

/** The comm field is in parentheses and may itself contain spaces and parentheses, so split after the last one. */
export function parseStat(pid: number, stat: string): Proc | null {
  const end = stat.lastIndexOf(")");
  const start = stat.indexOf("(");
  if (start < 0 || end < 0) return null;
  const fields = stat.slice(end + 2).split(" ");
  const ppid = Number(fields[1]);
  const ticks = Number(fields[19]);
  if (!Number.isInteger(ppid) || !Number.isFinite(ticks)) return null;
  return { pid, ppid, comm: stat.slice(start + 1, end), ticks };
}

/** Follow only session descendants. Unrelated processes on a busy host must not slow detection. */
export function sessionProcs(roots: Iterable<number>): Map<number, Proc> {
  const pending = [...roots];
  const all = new Map<number, Proc>();
  let budget = 8192;
  while (pending.length) {
    const pid = pending.shift()!;
    if (all.has(pid) || pid <= 0) continue;
    let stat = "";
    try {
      stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    } catch {
      continue;
    }
    const proc = parseStat(pid, stat);
    if (!proc) continue;
    all.set(pid, proc);
    if (budget === 0) continue;
    let tasks: string[] = [];
    try {
      tasks = readdirSync(`/proc/${pid}/task`);
    } catch {
      continue;
    }
    for (const task of tasks.slice(0, budget)) {
      budget -= 1;
      let children = "";
      try {
        children = readFileSync(`/proc/${pid}/task/${task}/children`, "utf8");
      } catch {
        continue;
      }
      const room = Math.max(0, 8192 - all.size - pending.length);
      for (const part of children.split(/\s+/).slice(0, room)) {
        const child = Number(part);
        if (Number.isInteger(child)) pending.push(child);
      }
    }
  }
  return all;
}

export function procs(): Map<number, Proc> {
  const all = new Map<number, Proc>();
  let names: string[] = [];
  try {
    names = readdirSync("/proc");
  } catch {
    return all;
  }
  for (const name of names) {
    if (!/^\d+$/.test(name)) continue;
    const pid = Number(name);
    try {
      const proc = parseStat(pid, readFileSync(`/proc/${pid}/stat`, "utf8"));
      if (proc) all.set(proc.pid, proc);
    } catch {
      // The process exited.
    }
  }
  return all;
}

/** The root and everything below it, newest first, so an agent started later in the same shell wins. */
export function descendants(all: Map<number, Proc>, root: number): Proc[] {
  const kids = new Map<number, Proc[]>();
  for (const proc of [...all.values()].sort((a, b) => a.pid - b.pid)) {
    const list = kids.get(proc.ppid) ?? [];
    list.push(proc);
    kids.set(proc.ppid, list);
  }
  const out: Proc[] = [];
  const queue: Proc[] = [];
  const start = all.get(root);
  if (start) queue.push(start);
  const seen = new Set<number>();
  while (queue.length) {
    const proc = queue.shift()!;
    if (seen.has(proc.pid)) continue;
    seen.add(proc.pid);
    out.push(proc);
    queue.push(...(kids.get(proc.pid) ?? []));
  }
  out.sort((a, b) => b.ticks - a.ticks);
  return out;
}

function argv(pid: number): string[] {
  try {
    return readFileSync(`/proc/${pid}/cmdline`)
      .toString("utf8")
      .split("\0")
      .filter(Boolean);
  } catch {
    return [];
  }
}

function envOf(pid: number, name: string): string | null {
  try {
    const raw = readFileSync(`/proc/${pid}/environ`).toString("utf8");
    for (const kv of raw.split("\0")) {
      if (kv.startsWith(`${name}=`)) {
        const value = kv.slice(name.length + 1);
        return value || null;
      }
    }
  } catch {
    return null;
  }
  return null;
}

function bootMs(): number {
  try {
    const match = /^btime (\d+)$/m.exec(readFileSync("/proc/stat", "utf8"));
    return match ? Number(match[1]) * 1000 : 0;
  } catch {
    return 0;
  }
}

/** Claude Code registers each running CLI in sessions/<pid>.json with the session it is on. */
export function claudeSessionOf(proc: Proc, home: string): string | null {
  const file = join(home, "sessions", `${proc.pid}.json`);
  if (!existsSync(file)) return null;
  try {
    const json = JSON.parse(readFileSync(file, "utf8")) as {
      sessionId?: string;
      procStart?: string | number;
    };
    if (json.procStart != null && String(json.procStart) !== String(proc.ticks)) {
      return null;
    }
    return json.sessionId ?? null;
  } catch {
    return null;
  }
}

function isCodex(proc: Proc, args: string[]): boolean {
  const base = args[0]?.split("/").pop() ?? "";
  return (
    (CODEX_NAME.test(proc.comm) || CODEX_NAME.test(base)) &&
    !args.includes("app-server")
  );
}

function firstLine(file: string): string {
  const fd = openSync(file, "r");
  try {
    const chunks: Buffer[] = [];
    let total = 0;
    const buf = Buffer.alloc(65536);
    while (total < 4 << 20) {
      const n = readSync(fd, buf, 0, buf.length, null);
      if (n === 0) break;
      const nl = buf.subarray(0, n).indexOf(0x0a);
      if (nl >= 0) {
        chunks.push(Buffer.from(buf.subarray(0, nl)));
        break;
      }
      chunks.push(Buffer.from(buf.subarray(0, n)));
      total += n;
    }
    return Buffer.concat(chunks).toString("utf8");
  } finally {
    closeSync(fd);
  }
}

export function rolloutMeta(file: string): Rollout | null {
  if (METAS.has(file)) return METAS.get(file) ?? null;
  let meta: Rollout | null = null;
  try {
    const parsed = JSON.parse(firstLine(file)) as {
      type?: string;
      payload?: { id?: string; cwd?: string };
    };
    if (
      parsed.type === "session_meta" &&
      parsed.payload?.id &&
      parsed.payload.cwd
    ) {
      meta = { id: parsed.payload.id, cwd: parsed.payload.cwd };
    }
  } catch {
    meta = null;
  }
  METAS.set(file, meta);
  return meta;
}

function desc(dir: string): string[] {
  try {
    return readdirSync(dir)
      .filter((name) => name.length > 0 && /^\d+$/.test(name))
      .sort()
      .reverse();
  } catch {
    return [];
  }
}

function mtimeMs(path: string): number | null {
  try {
    return statSync(path).mtimeMs;
  } catch {
    return null;
  }
}

/** Codex files threads under sessions/YYYY/MM/DD; only the last few days are searched. */
export function recentRollouts(home: string, days: number): RolloutFile[] {
  const root = join(home, "sessions");
  const out: RolloutFile[] = [];
  let seen = 0;
  for (const year of desc(root)) {
    for (const month of desc(join(root, year))) {
      for (const day of desc(join(root, year, month))) {
        if (seen >= days) return out;
        seen += 1;
        const dir = join(root, year, month, day);
        let names: string[] = [];
        try {
          names = readdirSync(dir);
        } catch {
          continue;
        }
        for (const name of names) {
          if (!name.endsWith(".jsonl")) continue;
          const file = join(dir, name);
          const mtime = mtimeMs(file);
          if (mtime != null) out.push({ file, mtime });
        }
      }
    }
  }
  return out;
}

/** Codex keeps no registry per process, so the thread is the newest matching rollout since the CLI started. */
export function codexThreadOf(cwd: string, since: number, home: string): string | null {
  let best: { id: string; mtime: number } | null = null;
  for (const rollout of recentRollouts(home, 14)) {
    if (rollout.mtime < since || (best && rollout.mtime <= best.mtime)) continue;
    const meta = rolloutMeta(rollout.file);
    if (meta?.cwd === cwd) best = { id: meta.id, mtime: rollout.mtime };
  }
  return best?.id ?? null;
}

/** Finds a Claude Code or Codex CLI running under a terminal and the agent session it is on. */
export function detectAgent(
  root: number,
  all: Map<number, Proc> = sessionProcs([root]),
): FoundAgent | null {
  let boot: number | null = null;
  const claude = claudeHome();
  for (const proc of descendants(all, root)) {
    const args = argv(proc.pid);
    const access = accessOf(args);
    const claudeRef = claudeSessionOf(proc, claude);
    if (claudeRef) {
      return { driver: "claude", ref: claudeRef, access, home: null };
    }
    if (!isCodex(proc, args)) continue;
    let cwd = "";
    try {
      cwd = readlinkSync(`/proc/${proc.pid}/cwd`);
    } catch {
      continue;
    }
    const home = envOf(proc.pid, "CODEX_HOME") ?? codexHome();
    boot ??= bootMs();
    const ref = codexThreadOf(cwd, boot + proc.ticks * TICK_MS - 2000, home);
    if (ref) return { driver: "codex", ref, access, home };
  }
  return null;
}

function localDay(ms: number): { year: string; month: string; day: string } {
  const date = new Date(ms);
  return {
    year: String(date.getFullYear()),
    month: String(date.getMonth() + 1).padStart(2, "0"),
    day: String(date.getDate()).padStart(2, "0"),
  };
}

/** A thread's rollout. Thread ids are UUIDv7, so the folder of the day it was made is tried first. */
export function codexRollout(ref: string, home: string): string | null {
  const suffix = `-${ref}.jsonl`;
  const hex = [...ref.replaceAll("-", "")]
    .slice(0, 12)
    .filter((c) => /[0-9a-fA-F]/.test(c))
    .join("");
  const ms = Number.parseInt(hex, 16);
  if (Number.isFinite(ms) && ms > 0) {
    for (const off of [0, -86_400_000, 86_400_000]) {
      const day = localDay(ms + off);
      const dir = join(home, "sessions", day.year, day.month, day.day);
      let names: string[] = [];
      try {
        names = readdirSync(dir).sort();
      } catch {
        continue;
      }
      const name = names.find((file) => file.endsWith(suffix));
      if (name) return join(dir, name);
    }
  }
  return recentRollouts(home, 60).find((rollout) => rollout.file.endsWith(suffix))
    ?.file ?? null;
}
