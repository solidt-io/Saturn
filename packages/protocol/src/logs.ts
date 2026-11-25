export type Level = "error" | "warn" | "info" | "debug";

export interface LogEntry {
  id: number;
  time: number | null;
  level: Level | null;
  msg: string;
  fields: [string, string][];
  json: string | null;
  stack: string[];
  raw: string;
}

export interface Frame {
  file: string;
  line: number;
  col: number | null;
  fn: string | null;
  ours: boolean;
}

type J = Record<string, unknown>;

const TS = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})) (.*)$/;
const MSG_KEYS = ["msg", "message", "event", "text"];
const LEVEL_KEYS = ["level", "lvl", "severity", "levelname", "log.level"];
const TIME_KEYS = ["time", "ts", "timestamp", "@timestamp", "date"];
const STACK_KEYS = ["stack", "stacktrace", "stack_trace", "exc_info", "trace"];
const NOT_OURS = /node_modules|^node:|^internal\/|^<anonymous>$|site-packages|dist-packages|\/usr\/(local\/)?lib\/|\/vendor\/|\/go\/pkg\/mod\/|\/rustc\/|^runtime\/|\/\.cargo\/registry\//;

export function splitTimestamp(line: string): { time: number | null; text: string } {
  const m = TS.exec(line);
  if (!m) return { time: null, text: line };
  const t = Date.parse(m[1]);
  return { time: Number.isFinite(t) ? t : null, text: m[2] };
}

export function levelOf(v: unknown): Level | null {
  if (typeof v === "number") return v >= 50 ? "error" : v >= 40 ? "warn" : v >= 30 ? "info" : "debug";
  if (typeof v !== "string") return null;
  const s = v.toLowerCase();
  if (/^(fatal|panic|crit|critical|error|err|alert|emerg|emergency|severe)$/.test(s)) return "error";
  if (/^(warn|warning)$/.test(s)) return "warn";
  if (/^(info|notice|information)$/.test(s)) return "info";
  if (/^(debug|trace|verbose|fine)$/.test(s)) return "debug";
  return null;
}

function textLevel(text: string): Level | null {
  const kv = /(?:^|\s)(?:level|lvl|severity)=["']?(\w+)/i.exec(text);
  if (kv) return levelOf(kv[1]);
  const head = text.slice(0, 80);
  const word = /\b(FATAL|PANIC|CRITICAL|ERROR|ERR|WARNING|WARN|INFO|NOTICE|DEBUG|TRACE)\b/.exec(head) ?? /\[(fatal|error|warn|warning|info|debug|trace)\]/i.exec(head);
  if (word) return levelOf(word[1]);
  if (/^(Uncaught |Unhandled )?\w*(Error|Exception)\b:?/.test(text) || /^Traceback \(most recent call last\)/.test(text)) return "error";
  return null;
}

function flat(o: J, prefix = "", out: [string, string][] = []): [string, string][] {
  for (const [k, v] of Object.entries(o)) {
    const key = prefix ? `${prefix}.${k}` : k;
    if (v && typeof v === "object" && !Array.isArray(v) && prefix.split(".").length < 2) flat(v as J, key, out);
    else out.push([key, typeof v === "string" ? v : JSON.stringify(v)]);
  }
  return out;
}

function pick(o: J, keys: string[]): [string, unknown] | null {
  for (const k of keys) if (o[k] !== undefined && o[k] !== null && o[k] !== "") return [k, o[k]];
  return null;
}

function stackOf(o: J): { stack: string[]; msg: string | null; keys: string[] } | null {
  const holders: [string, J][] = [["", o]];
  for (const k of ["err", "error", "exception", "exc"]) {
    const v = o[k];
    if (v && typeof v === "object" && !Array.isArray(v)) holders.push([k, v as J]);
  }
  for (const [name, h] of holders) {
    const s = pick(h, STACK_KEYS);
    if (!s || typeof s[1] !== "string" || !s[1].includes("\n")) continue;
    const lines = s[1].split("\n").filter((l) => l.trim());
    const first = lines[0] && !isFrame(lines[0]) ? lines.shift()! : null;
    const m = pick(h, ["message", "msg"]);
    return { stack: lines, msg: typeof m?.[1] === "string" ? m[1] : first, keys: name ? [name] : [s[0]] };
  }
  return null;
}

export function parseLine(text: string): Omit<LogEntry, "id" | "stack" | "time"> & { time: number | null; stack: string[] } {
  const trimmed = text.trim();
  if (trimmed.startsWith("{") && trimmed.endsWith("}")) {
    try {
      const o = JSON.parse(trimmed) as unknown;
      if (o && typeof o === "object" && !Array.isArray(o)) {
        const j = o as J;
        const lv = pick(j, LEVEL_KEYS);
        const m = pick(j, MSG_KEYS);
        const t = pick(j, TIME_KEYS);
        const st = stackOf(j);
        const time = typeof t?.[1] === "number" ? (t[1] < 1e12 ? t[1] * 1000 : t[1]) : typeof t?.[1] === "string" ? Date.parse(t[1]) : NaN;
        const skip = new Set([lv?.[0], m?.[0], t?.[0], "pid", "hostname", "v", ...(st?.keys ?? [])]);
        const level = levelOf(lv?.[1]) ?? (st ? "error" : null);
        return {
          time: Number.isFinite(time) ? time : null,
          level,
          msg: typeof m?.[1] === "string" ? m[1] : (st?.msg ?? ""),
          fields: flat(Object.fromEntries(Object.entries(j).filter(([k]) => !skip.has(k)))),
          json: JSON.stringify(j, null, 2),
          stack: st?.stack ?? [],
          raw: text,
        };
      }
    } catch {}
  }
  return { time: null, level: textLevel(text), msg: text, fields: logfmt(text), json: null, stack: [], raw: text };
}

function logfmt(text: string): [string, string][] {
  const pairs = [...text.matchAll(/(?:^|\s)([\w.-]+)=("(?:[^"\\]|\\.)*"|\S+)/g)];
  if (pairs.length < 2) return [];
  return pairs
    .map(([, k, v]): [string, string] => [k, v.startsWith('"') ? v.slice(1, -1).replace(/\\"/g, '"') : v])
    .filter(([k]) => !/^(level|lvl|severity|time|ts|msg)$/i.test(k));
}

function isFrame(text: string): boolean {
  return (
    /^\s+at\s/.test(text) ||
    /^\s+File "/.test(text) ||
    /^#\d+ /.test(text) ||
    /^\s+\.\.\. \d+ (more|common frames)/.test(text) ||
    /^\s*Caused by:/.test(text) ||
    /^\t\S+\.go:\d+/.test(text) ||
    /^\s+\d+: \S/.test(text) ||
    /^goroutine \d+ \[/.test(text)
  );
}

export function groupLogs(lines: string[], startId = 0): LogEntry[] {
  // An entry's id is the position of its first line, so ids stay stable when the buffer is regrouped.
  const out: LogEntry[] = [];
  let traceback = false;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (!line.trim()) continue;
    const { time, text } = splitTimestamp(line);
    const prev = out[out.length - 1];
    if (prev && traceback) {
      if (/^\s/.test(text)) {
        prev.stack.push(text);
        prev.raw += "\n" + text;
        continue;
      }
      traceback = false;
      if (/^[\w.]+(Error|Exception|Exit|Interrupt|Warning)\b/.test(text)) {
        prev.msg = text;
        prev.raw += "\n" + text;
        continue;
      }
    }
    if (prev && isFrame(text)) {
      prev.stack.push(text);
      prev.raw += "\n" + text;
      if (!prev.level || prev.level === "info" || prev.level === "debug") prev.level = "error";
      continue;
    }
    const p = parseLine(text);
    const entry: LogEntry = { ...p, id: startId + i, time: p.time ?? time };
    if (/^Traceback \(most recent call last\)/.test(text)) traceback = true;
    out.push(entry);
  }
  return out;
}

export function frameOf(text: string): Frame | null {
  let m = /^\s*at\s+(?:(.+?)\s+\()?(?:file:\/\/)?(.+?):(\d+)(?::(\d+))?\)?\s*$/.exec(text);
  if (m) return frame(m[2], m[3], m[4], m[1]);
  m = /File "(.+?)", line (\d+)(?:, in (.+))?/.exec(text);
  if (m) return frame(m[1], m[2], null, m[3]);
  m = /^#\d+ (.+?)\((\d+)\): (.+)$/.exec(text);
  if (m) return frame(m[1], m[2], null, m[3]);
  m = /^\s*(?:at\s+)?(\S+\.(?:go|rs|php|rb|java|kt|ts|tsx|js|mjs|py|lua|c|cc|cpp|h)):(\d+)(?::(\d+))?/.exec(text);
  if (m) return frame(m[1], m[2], m[3], null);
  return null;
}

function frame(file: string, line: string, col: string | null | undefined, fn: string | null | undefined): Frame {
  return { file, line: Number(line), col: col ? Number(col) : null, fn: fn?.trim() || null, ours: !NOT_OURS.test(file) };
}

export function frames(stack: string[]): Frame[] {
  return stack.map(frameOf).filter((f): f is Frame => !!f);
}

export function countErrors(entries: LogEntry[]): number {
  return entries.filter((e) => e.level === "error").length;
}
