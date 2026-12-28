import { MARK_CLOSE, MARK_OPEN } from "./index.ts";
import type { WorkSummary } from "./index.ts";

export function ago(ms: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 45) return "now";
  if (s < 3600) return `${Math.round(s / 60)}m`;
  if (s < 86400) return `${Math.round(s / 3600)}h`;
  return `${Math.round(s / 86400)}d`;
}

export function agoText(ms: number, now = Date.now()): string {
  const a = ago(ms, now);
  return a === "now" ? "just now" : `${a} ago`;
}

export function until(ms: number, now = Date.now()): string {
  const m = Math.max(0, Math.round((ms - now) / 60000));
  if (m >= 1440) return `${Math.floor(m / 1440)}d ${Math.floor((m % 1440) / 60)}h`;
  if (m >= 60) return `${Math.floor(m / 60)}h ${m % 60}m`;
  return `${m}m`;
}

export function gb(bytes: number): string {
  return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

export function duration(ms: number): string {
  return ms < 1000 ? `${ms}ms` : ms < 60_000 ? `${(ms / 1000).toFixed(1)}s` : `${Math.floor(ms / 60000)}m ${Math.round((ms % 60000) / 1000)}s`;
}

/** The line a batch of finished work folds to, e.g. "Worked for 6m 39s" and "14 steps". */
export function workLabel(w: WorkSummary): { title: string; steps: string } {
  const s = Math.max(1, Math.round((w.ms ?? 0) / 1000));
  const time = s < 60 ? `${s}s` : s < 3600 ? `${Math.floor(s / 60)}m ${s % 60}s` : `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  return { title: w.ms === null ? "Worked" : `Worked for ${time}`, steps: `${w.steps} ${w.steps === 1 ? "step" : "steps"}` };
}

export function shortPath(p: string, home: string | undefined): string {
  return home && (p === home || p.startsWith(home + "/")) ? "~" + p.slice(home.length) : p;
}

export function marked(snippet: string): { text: string; hit: boolean }[] {
  const out: { text: string; hit: boolean }[] = [];
  for (const part of snippet.split(MARK_OPEN)) {
    const close = part.indexOf(MARK_CLOSE);
    if (close < 0) {
      if (part) out.push({ text: part, hit: false });
      continue;
    }
    out.push({ text: part.slice(0, close), hit: true });
    if (close + 1 < part.length) out.push({ text: part.slice(close + 1), hit: false });
  }
  return out;
}

export function slugify(text: string, max = 40): string {
  const s = text
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return s.slice(0, max).replace(/-+$/, "");
}
