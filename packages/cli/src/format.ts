import type {
  Hello,
  ImportResult,
  Project,
  Session,
  SessionHit,
  TestRun,
  Usage,
  WikiStatus,
} from "@saturn/protocol";
import { MARK_CLOSE, MARK_OPEN } from "@saturn/protocol";

const JS_SPACE =
  /[\t\n\x0B\x0C\r \u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff]+/g;

export function padEnd(s: string, n: number): string {
  const len = [...s].length;
  return len >= n ? s : s + " ".repeat(n - len);
}

export function padStart(s: string, n: number): string {
  const len = [...s].length;
  return len >= n ? s : " ".repeat(n - len) + s;
}

/** Math.round: halves go up. */
export function jsRound(x: number): number {
  return Math.floor(x + 0.5);
}

export function toFixed(x: number, digits: number): string {
  return x.toFixed(digits);
}

export function ago(ms: number, now: number): string {
  const s = jsRound((now - ms) / 1000);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${jsRound(s / 60)}m`;
  if (s < 86400) return `${jsRound(s / 3600)}h`;
  return `${jsRound(s / 86400)}d`;
}

export function until(ms: number, now: number): string {
  const m = Math.max(0, jsRound((ms - now) / 60000));
  if (m >= 60 * 24) return `${Math.floor(m / 1440)}d ${Math.floor((m % 1440) / 60)}h`;
  if (m >= 60) return `${Math.floor(m / 60)}h ${m % 60}m`;
  return `${m}m`;
}

export function bar(pct: number, width: number): string {
  const value = Number.isNaN(pct) ? 0 : Math.min(100, Math.max(0, pct));
  const n = Math.min(width, Math.max(0, jsRound((value / 100) * width)));
  return "█".repeat(n) + "░".repeat(width - n);
}

export function gb(b: number): string {
  return `${toFixed(b / 1024 ** 3, 1)} GB`;
}

type WindowState = "current" | "expired" | "unavailable";

function windowState(w: { label: string; used: number; resetsAt: number | null }, now: number): WindowState {
  if (!w.label.trim() || !Number.isFinite(w.used) || w.used < 0) return "unavailable";
  if (w.resetsAt != null && w.resetsAt <= now) return "expired";
  return "current";
}

function billingNotice(p: Usage["plans"][number] & { overageEnabled?: boolean | null; providerSnapshot?: boolean }): string | null {
  if (p.overageEnabled === true) return "Pay-as-you-go on · Extra usage may be billed";
  if (p.overageEnabled === false) return "Pay-as-you-go off";
  if (p.overageEnabled == null && p.providerSnapshot && p.windows.length) return "Pay-as-you-go unknown";
  return null;
}

export function usageLines(u: Usage, now: number): string[] {
  const name = u.plans.reduce((n, p) => Math.max(n, [...p.label].length), 7);
  const span = u.plans.flatMap((p) => p.windows.map((w) => [...w.label].length)).reduce((n, l) => Math.max(n, l), 12);
  const out: string[] = [];
  if (!u.plans.length) out.push("No plan limits reported.");
  for (const p of u.plans) {
    if (p.error) out.push(`${padEnd(p.label, name)} ${p.error}`);
    else if (!p.windows.length) out.push(`${padEnd(p.label, name)} No usage reported.`);
    const billing = billingNotice(p);
    if (billing) out.push(`${padEnd(p.label, name)} ${billing}`);
    for (const w of p.windows) {
      const status = windowState(w, now);
      if (status !== "current") {
        const message = status === "expired" ? "window expired" : "usage unavailable";
        out.push(`${padEnd(p.label, name)} ${padEnd(w.label, span)} ${message}`);
        continue;
      }
      const reset = w.resetsAt ? `  resets in ${until(w.resetsAt, now)}` : "";
      out.push(
        `${padEnd(p.label, name)} ${padEnd(w.label, span)} ${bar(w.used, 20)} ${padStart(String(jsRound(w.used)), 3)}%${reset}`,
      );
    }
  }
  const m = u.machine;
  out.push(
    `${m.name}: cpu ${toFixed(m.cpu, 0)}% · ram ${gb(m.memUsed)} / ${gb(m.memTotal)} · load ${toFixed(m.load[0], 2)} · ${m.agents} agents, ${m.sessions} sessions`,
  );
  for (const g of m.gpus ?? []) {
    const watts = g.power != null ? ` · ${toFixed(g.power, 0)} W` : "";
    out.push(`${g.name}: ${toFixed(g.util, 0)}% · ${gb(g.memUsed)} / ${gb(g.memTotal)}${watts}`);
  }
  if (m.power != null) out.push(`power: ${toFixed(m.power, 0)} W`);
  return out;
}

export function wikiLines(w: WikiStatus, now: number): string[] {
  if (!w.path) return ["no wiki set up. Run: saturn wiki setup ~/wiki"];
  if (w.path === "") return ["no wiki set up. Run: saturn wiki setup ~/wiki"];
  const lastSync = w.sync.lastRun
    ? ` · last ${ago(w.sync.lastRun, now)} ago: ${w.sync.lastResult ?? "null"}`
    : "";
  const lastMaint = w.maintainer.lastRun ? ` · last ${ago(w.maintainer.lastRun, now)} ago` : "";
  const syncAt = w.sync.at ? `daily at ${w.sync.at}` : "manual";
  const maintAt = w.maintainer.at ? ` at ${w.maintainer.at}` : "";
  return [
    `wiki       ${w.path}${w.exists ? "" : " (missing)"}${w.isGit ? " · git" : ""}`,
    `remote     ${w.remote ?? "none"}`,
    `sync       ${syncAt}${lastSync}`,
    `maintainer ${w.maintainer.run ?? "none"}${maintAt}${lastMaint}`,
  ];
}

export function runLines(r: TestRun): string[] {
  const icon = r.status === "passed" ? "✓" : r.status === "running" ? "…" : "✗";
  const secs = r.endedAt ? ` in ${toFixed((r.endedAt - r.startedAt) / 1000, 1)}s` : "";
  const out = [`${icon} ${r.name}: ${r.passed} passed, ${r.failed} failed, ${r.skipped} skipped${secs}`];
  for (const f of r.failures) {
    const at = f.file ? `${f.file}:${f.line ?? 1}` : "?";
    out.push(`  ${at}  ${f.name}`);
    if (f.message) out.push(`    ${f.message}`);
  }
  return out;
}

export function projectLine(p: Project): string {
  return `${padEnd(p.name, 20)} ${p.id}  ${p.repos.map((r) => r.path).join(", ")}`;
}

function place(names: Map<string, string>, s: Session): string {
  const branch = s.branch ? `@${s.branch}` : "";
  const none = s.projectId === "orchestrator" ? "orchestrator" : "?";
  return `${names.get(s.projectId) ?? none}${branch}`;
}

export function sessionLine(names: Map<string, string>, s: Session): string {
  return `${s.id}  ${padEnd(s.status, 7)} ${padEnd(s.kind, 7)} ${padEnd(place(names, s), 28)} ${s.title}`;
}

export function hitLines(names: Map<string, string>, h: SessionHit): string[] {
  const s = h.session;
  const state = s.settledAt ? "settled" : s.archived ? "archived" : s.status;
  const out = [`${s.id}  ${padEnd(state, 8)} ${padEnd(place(names, s), 28)} ${s.title}`];
  if (h.snippet) {
    out.push(
      `          ${h.snippet.replace(JS_SPACE, " ").replaceAll(MARK_OPEN, "\x1b[1m").replaceAll(MARK_CLOSE, "\x1b[0m")}`,
    );
  }
  if (s.summaryPath) out.push(`          ${s.summaryPath}`);
  return out;
}

export function findProject(list: Project[], name: string | undefined, cwd: string): Project {
  if (name) {
    const found = list.find((x) => x.id === name || x.name === name);
    if (!found) throw new Error(`no project called ${name}`);
    return found;
  }
  const byCwd = list.find((p) => p.repos.some((r) => cwd === r.path || cwd.startsWith(`${r.path}/`)));
  if (byCwd) return byCwd;
  if (list.length === 1) return list[0]!;
  throw new Error("which project? pass -p <name>");
}

const TARGET = /^(.*?)(?::(\d+))?(?::\d+)?$/;

export function parseTarget(target: string): { file: string; line: number | null } {
  const m = TARGET.exec(target);
  if (!m) return { file: target, line: null };
  return { file: m[1] ?? "", line: m[2] ? Number(m[2]) : null };
}

export function importLines(r: ImportResult): string[] {
  const label = (value: string) => [...value].map((c) => (c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127 ? " " : c)).join("");
  const out = r.projects.map((p) => {
    const path = p.repos[0]?.path ?? "";
    return `project  ${label(p.name)}  ${label(path)}`;
  });
  for (const t of r.threads) {
    out.push(
      `${t.settled ? "settled" : "open   "}  ${label(t.project)}  ${label(t.agent)}  ${label(t.title)}${t.resumes ? "" : "  (text only)"}`,
    );
  }
  const open = r.threads.filter((t) => !t.settled).length;
  out.push(
    `${r.dryRun ? "would import" : "imported"} ${r.threads.length} ${r.threads.length === 1 ? "thread" : "threads"} (${open} open, ${r.threads.length - open} settled), ${r.existing} already here`,
  );
  if (!r.dryRun && open > 0) {
    out.push("Continue each open thread in one app only: both would write to the same conversation.");
  }
  return out;
}

export function statusLine(h: Hello): string {
  return `saturnd ${h.version} on ${h.machine} · editor: ${h.editor}`;
}

export function params(pairs: [string, unknown][]): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [k, v] of pairs) {
    if (v !== undefined) out[k] = v;
  }
  return out;
}
