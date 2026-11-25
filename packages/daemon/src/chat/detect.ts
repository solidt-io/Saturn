import { closeSync, existsSync, openSync, readdirSync, readFileSync, readlinkSync, readSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, join } from "node:path";
import type { Access, ChatDriver } from "@saturn/protocol";

export interface Proc {
  pid: number;
  ppid: number;
  comm: string;
  /** Start time in clock ticks since boot, as /proc reports it. */
  ticks: number;
}

export interface Found {
  driver: ChatDriver;
  ref: string;
  access: Access;
}

const TICK_MS = 10;
const FULL = ["--dangerously-skip-permissions", "--dangerously-bypass-approvals-and-sandbox", "--yolo"];

export function accessOf(args: string[]): Access {
  if (args.some((a) => FULL.includes(a) || a === "--permission-mode=bypassPermissions")) return "full";
  const mode = args.flatMap((a, i) => (a === "--permission-mode" ? [args[i + 1]] : a.startsWith("--permission-mode=") ? [a.slice(18)] : []));
  if (mode.includes("bypassPermissions")) return "full";
  return mode.includes("auto") || args.includes("--approve-for-me") ? "auto" : "ask";
}

export function claudeHome(): string {
  return process.env.CLAUDE_CONFIG_DIR || join(homedir(), ".claude");
}

export function codexHome(): string {
  return process.env.CODEX_HOME || join(homedir(), ".codex");
}

/** The comm field is in parentheses and may itself contain spaces and parentheses, so split after the last one. */
export function parseStat(pid: number, stat: string): Proc | null {
  const end = stat.lastIndexOf(")");
  if (end < 0) return null;
  const f = stat.slice(end + 2).split(" ");
  return { pid, ppid: Number(f[1]), comm: stat.slice(stat.indexOf("(") + 1, end), ticks: Number(f[19]) };
}

export function procs(): Map<number, Proc> {
  const all = new Map<number, Proc>();
  let names: string[] = [];
  try {
    names = readdirSync("/proc");
  } catch {
    return all;
  }
  for (const n of names) {
    if (!/^\d+$/.test(n)) continue;
    try {
      const p = parseStat(Number(n), readFileSync(`/proc/${n}/stat`, "utf8"));
      if (p) all.set(p.pid, p);
    } catch {}
  }
  return all;
}

/** The root and everything below it, newest first, so an agent started later in the same shell wins. */
export function descendants(all: Map<number, Proc>, root: number): Proc[] {
  const kids = new Map<number, Proc[]>();
  for (const p of all.values()) kids.set(p.ppid, [...(kids.get(p.ppid) ?? []), p]);
  const out: Proc[] = [];
  const queue = all.has(root) ? [all.get(root)!] : [];
  while (queue.length) {
    const p = queue.shift()!;
    out.push(p);
    queue.push(...(kids.get(p.pid) ?? []));
  }
  return out.sort((a, b) => b.ticks - a.ticks);
}

function argv(pid: number): string[] {
  try {
    return readFileSync(`/proc/${pid}/cmdline`, "utf8").split("\0").filter(Boolean);
  } catch {
    return [];
  }
}

function bootMs(): number {
  const m = /^btime (\d+)$/m.exec(readFileSync("/proc/stat", "utf8"));
  return m ? Number(m[1]) * 1000 : 0;
}

/** Claude Code registers each running CLI in sessions/<pid>.json with the session it is on, which changes on /clear and /resume. */
export function claudeSessionOf(p: Proc, home = claudeHome()): string | null {
  const f = join(home, "sessions", `${p.pid}.json`);
  if (!existsSync(f)) return null;
  try {
    const j = JSON.parse(readFileSync(f, "utf8")) as { sessionId?: unknown; procStart?: unknown };
    if (j.procStart !== undefined && String(j.procStart) !== String(p.ticks)) return null;
    return typeof j.sessionId === "string" ? j.sessionId : null;
  } catch {
    return null;
  }
}

function isCodex(p: Proc, args: string[]): boolean {
  const names = [p.comm, basename(args[0] ?? "")];
  return names.some((n) => /^\.?codex(-wrapped)?$/.test(n)) && !args.includes("app-server");
}

interface Rollout {
  id: string;
  cwd: string;
}

/** Reads the first line of a rollout, which can be long because it carries the base instructions. */
function firstLine(file: string): string {
  const fd = openSync(file, "r");
  try {
    const parts: Buffer[] = [];
    const buf = Buffer.alloc(65536);
    for (let pos = 0; pos < 4 << 20; ) {
      const n = readSync(fd, buf, 0, buf.length, pos);
      if (!n) break;
      const nl = buf.subarray(0, n).indexOf(10);
      parts.push(Buffer.from(buf.subarray(0, nl < 0 ? n : nl)));
      if (nl >= 0) break;
      pos += n;
    }
    return Buffer.concat(parts).toString("utf8");
  } finally {
    closeSync(fd);
  }
}

const metas = new Map<string, Rollout | null>();

export function rolloutMeta(file: string): Rollout | null {
  if (metas.has(file)) return metas.get(file)!;
  let meta: Rollout | null = null;
  try {
    const m = JSON.parse(firstLine(file)) as { type?: string; payload?: { id?: unknown; cwd?: unknown } };
    if (m.type === "session_meta" && typeof m.payload?.id === "string" && typeof m.payload.cwd === "string") meta = { id: m.payload.id, cwd: m.payload.cwd };
  } catch {}
  metas.set(file, meta);
  return meta;
}

/** Codex files threads under sessions/YYYY/MM/DD; only the last few days are searched, which covers what a running CLI writes to. */
export function recentRollouts(home = codexHome(), days = 14): { file: string; mtime: number }[] {
  const root = join(home, "sessions");
  const out: { file: string; mtime: number }[] = [];
  const desc = (d: string): string[] => {
    try {
      return readdirSync(d)
        .filter((n) => /^\d+$/.test(n))
        .sort()
        .reverse();
    } catch {
      return [];
    }
  };
  let seen = 0;
  for (const y of desc(root))
    for (const m of desc(join(root, y)))
      for (const d of desc(join(root, y, m))) {
        if (seen++ >= days) return out;
        const dir = join(root, y, m, d);
        for (const n of readdirSync(dir)) {
          if (!n.endsWith(".jsonl")) continue;
          try {
            out.push({ file: join(dir, n), mtime: statSync(join(dir, n)).mtimeMs });
          } catch {}
        }
      }
  return out;
}

/**
 * Codex keeps no registry per process, so the thread is the rollout in the CLI's folder that was written to most recently
 * since the CLI started. Two Codex CLIs in the same folder at the same time can be told apart only by that.
 */
export function codexThreadOf(cwd: string, since: number, home = codexHome()): string | null {
  let best: { id: string; mtime: number } | null = null;
  for (const r of recentRollouts(home)) {
    if (r.mtime < since || (best && r.mtime <= best.mtime)) continue;
    const meta = rolloutMeta(r.file);
    if (meta?.cwd === cwd) best = { id: meta.id, mtime: r.mtime };
  }
  return best?.id ?? null;
}

/** Finds a Claude Code or Codex CLI running under a terminal and the agent session it is on. */
export function detectAgent(root: number, all: Map<number, Proc> = procs()): Found | null {
  let boot: number | null = null;
  for (const p of descendants(all, root)) {
    const args = argv(p.pid);
    const access = accessOf(args);
    const claude = claudeSessionOf(p);
    if (claude) return { driver: "claude", ref: claude, access };
    if (!isCodex(p, args)) continue;
    let cwd: string;
    try {
      cwd = readlinkSync(`/proc/${p.pid}/cwd`);
    } catch {
      continue;
    }
    boot ??= bootMs();
    const ref = codexThreadOf(cwd, boot + p.ticks * TICK_MS - 2000);
    if (ref) return { driver: "codex", ref, access };
  }
  return null;
}

/** A thread's rollout. Thread ids are UUIDv7, so the folder of the day it was made is tried before a wider search. */
export function codexRollout(ref: string, home = codexHome()): string | null {
  const suffix = `-${ref}.jsonl`;
  const ms = parseInt(ref.replace(/-/g, "").slice(0, 12), 16);
  if (Number.isFinite(ms) && ms > 0)
    for (const off of [0, -864e5, 864e5]) {
      const d = new Date(ms + off);
      const dir = join(home, "sessions", String(d.getFullYear()), String(d.getMonth() + 1).padStart(2, "0"), String(d.getDate()).padStart(2, "0"));
      try {
        const n = readdirSync(dir).find((f) => f.endsWith(suffix));
        if (n) return join(dir, n);
      } catch {}
    }
  return recentRollouts(home, 60).find((r) => r.file.endsWith(suffix))?.file ?? null;
}
