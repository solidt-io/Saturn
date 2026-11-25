import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { dirname, isAbsolute, join, relative } from "node:path";
import { XMLParser } from "fast-xml-parser";
import type { TestFailure, TestRun } from "@saturn/protocol";

const MAX_OUTPUT = 200_000;
const MAX_FAILURES = 50;

export function stripAnsi(s: string): string {
  return s.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\r/g, "");
}

const EXT = "ts|tsx|mts|cts|js|jsx|mjs|cjs|vue|svelte|py|rs|go|php|lua|rb|java|kt|c|cc|cpp|h|hpp|cs|swift|ex|exs|nix|zig";
const LOC = new RegExp(`(?:file://)?((?:(?<!\\w)[A-Za-z]:)?[\\w.@~+/-]*?[\\w@+-]+\\.(?:${EXT})):(\\d+)(?::(\\d+))?`, "g");

export interface Location {
  file: string;
  line: number;
  col: number | null;
}

function normalize(file: string, cwd: string): string | null {
  let f = file.replace(/^file:\/\//, "").replace(/^\.\//, "");
  if (isAbsolute(f)) {
    const rel = relative(cwd, f);
    if (rel.startsWith("..")) return null;
    f = rel;
  }
  if (f.includes("node_modules/") || f.startsWith("node:") || f.includes("/.pnpm/")) return null;
  return f;
}

export function locations(text: string, cwd: string, mustExist = true): Location[] {
  const out: Location[] = [];
  const seen = new Set<string>();
  for (const m of stripAnsi(text).matchAll(LOC)) {
    const f = normalize(m[1], cwd);
    if (!f) continue;
    if (mustExist) {
      try {
        if (!statSync(join(cwd, f)).isFile()) continue;
      } catch {
        continue;
      }
    }
    const key = `${f}:${m[2]}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({ file: f, line: Number(m[2]), col: m[3] ? Number(m[3]) : null });
  }
  return out;
}

type Node = Record<string, unknown>;

function arr(v: unknown): Node[] {
  if (v === undefined || v === null) return [];
  return (Array.isArray(v) ? v : [v]) as Node[];
}

function textOf(v: unknown): string {
  if (v === undefined || v === null) return "";
  if (typeof v === "string") return v;
  const n = v as Node;
  return [n["@_message"], n["#text"]].filter((x) => typeof x === "string" && x).join("\n");
}

export interface Parsed {
  passed: number;
  failed: number;
  skipped: number;
  failures: TestFailure[];
}

export function parseJUnit(xml: string, cwd: string, mustExist = true): Parsed {
  const p = new XMLParser({ ignoreAttributes: false, attributeNamePrefix: "@_", textNodeName: "#text", htmlEntities: true });
  const doc = p.parse(xml) as Node;
  const suites: Node[] = [];
  const walk = (n: Node): void => {
    for (const s of arr(n.testsuite)) {
      suites.push(s);
      walk(s);
    }
  };
  if (doc.testsuites) {
    suites.push(doc.testsuites as Node);
    walk(doc.testsuites as Node);
  }
  walk(doc);
  const r: Parsed = { passed: 0, failed: 0, skipped: 0, failures: [] };
  for (const s of suites) {
    for (const c of arr(s.testcase)) {
      const fail = arr(c.failure)[0] ?? arr(c.error)[0];
      if (fail !== undefined) {
        r.failed++;
        if (r.failures.length >= MAX_FAILURES) continue;
        const msg = textOf(fail);
        const attrFile = typeof c["@_file"] === "string" ? normalize(c["@_file"], cwd) : null;
        const loc = locations(msg, cwd, mustExist)[0];
        const head = msg
          .split("\n")
          .map((l) => l.trim())
          .filter(Boolean)
          .slice(0, 2)
          .join("\n");
        r.failures.push({
          name: [c["@_classname"], c["@_name"]].filter(Boolean).join(" › "),
          file: loc?.file ?? attrFile,
          line: loc?.line ?? (c["@_line"] !== undefined ? Number(c["@_line"]) : null),
          col: loc?.col ?? null,
          message: head.slice(0, 500),
        });
      } else if (c.skipped !== undefined) r.skipped++;
      else r.passed++;
    }
  }
  return r;
}

const SUMMARIES: { re: RegExp; map: (m: RegExpMatchArray) => Partial<Parsed> }[] = [
  { re: /test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored/g, map: (m) => ({ passed: +m[1], failed: +m[2], skipped: +m[3] }) },
  { re: /Tests?\s+(?:(\d+) failed\s*\|\s*)?(?:(\d+) passed)?(?:\s*\|\s*(\d+) skipped)?\s*\(\d+\)/g, map: (m) => ({ failed: +(m[1] ?? 0), passed: +(m[2] ?? 0), skipped: +(m[3] ?? 0) }) },
  { re: /Tests:\s+(?:(\d+) failed, )?(?:(\d+) skipped, )?(?:(\d+) passed, )?\d+ total/g, map: (m) => ({ failed: +(m[1] ?? 0), skipped: +(m[2] ?? 0), passed: +(m[3] ?? 0) }) },
  { re: /=+ (?:(\d+) failed)?,? ?(?:(\d+) passed)?,? ?(?:(\d+) skipped)?.* in [\d.]+s/g, map: (m) => ({ failed: +(m[1] ?? 0), passed: +(m[2] ?? 0), skipped: +(m[3] ?? 0) }) },
  { re: /^[ℹ#] tests \d+\n[ℹ#] suites \d+\n[ℹ#] pass (\d+)\n[ℹ#] fail (\d+)\n(?:[ℹ#] cancelled \d+\n)?[ℹ#] skipped (\d+)/gm, map: (m) => ({ passed: +m[1], failed: +m[2], skipped: +m[3] }) },
  { re: /^ {2}(\d+) (failed|flaky|skipped|passed)(?: \([\d.]+m?s\))?$/gm, map: (m) => ({ [m[2] === "flaky" ? "passed" : m[2]]: +m[1] }) },
];

export function parseOutput(output: string, cwd: string, mustExist = true): Parsed {
  const text = stripAnsi(output);
  const r: Parsed = { passed: 0, failed: 0, skipped: 0, failures: [] };
  for (const s of SUMMARIES) {
    const all = [...text.matchAll(s.re)];
    if (!all.length) continue;
    for (const m of all) {
      const v = s.map(m);
      r.passed += v.passed ?? 0;
      r.failed += v.failed ?? 0;
      r.skipped += v.skipped ?? 0;
    }
    break;
  }
  const lines = text.split("\n");
  const seen = new Set<string>();
  for (let i = 0; i < lines.length && r.failures.length < MAX_FAILURES; i++) {
    for (const loc of locations(lines[i], cwd, mustExist)) {
      const key = `${loc.file}:${loc.line}`;
      if (seen.has(key)) continue;
      seen.add(key);
      const msg = nearestMessage(lines, i);
      r.failures.push({ name: msg.name, file: loc.file, line: loc.line, col: loc.col, message: msg.message });
    }
  }
  return r;
}

function nearestMessage(lines: string[], i: number): { name: string; message: string } {
  let name = "";
  let message = lines[i].trim();
  for (let j = i; j >= Math.max(0, i - 15); j--) {
    const l = lines[j].trim();
    if (!message || /^at |^\d+ \||^[|^~ ]+$/.test(message)) message = l;
    const fail = /(?:FAIL|✗|×|✕|---\s*FAIL:|FAILED)\s+(.+)/.exec(l);
    if (fail) {
      name = fail[1].trim();
      break;
    }
    if (/Error|assert|expected/i.test(l) && message === lines[i].trim()) message = l;
  }
  return { name: name.slice(0, 200), message: message.slice(0, 500) };
}

export function summarize(output: string, code: number | null, cwd: string, report: string | null, since: number): Parsed {
  let parsed: Parsed | null = null;
  if (report) {
    const f = isAbsolute(report) ? report : join(cwd, report);
    try {
      if (existsSync(f) && statSync(f).mtimeMs >= since - 1000) parsed = parseJUnit(readFileSync(f, "utf8"), cwd);
    } catch {}
  }
  if (!parsed || parsed.passed + parsed.failed + parsed.skipped === 0) parsed = parseOutput(output, cwd);
  if (code === 0) parsed.failures = parsed.failed ? parsed.failures : [];
  return parsed;
}

export interface RunOpts {
  run: TestRun;
  shell: string;
  report: string | null;
  env?: Record<string, string>;
  update(run: TestRun): void;
}

export function runTest(o: RunOpts): Promise<TestRun> {
  const { run } = o;
  if (o.report) {
    const f = isAbsolute(o.report) ? o.report : join(run.cwd, o.report);
    rmSync(f, { force: true });
    mkdirSync(dirname(f), { recursive: true });
  }
  return new Promise((resolve) => {
    let out = "";
    const child = spawn(o.shell, ["-lc", run.command], {
      cwd: run.cwd,
      env: { ...process.env, ...o.env, CI: "1", FORCE_COLOR: "0", NO_COLOR: "1" },
      stdio: ["ignore", "pipe", "pipe"],
    });
    const add = (b: Buffer): void => {
      out += b.toString("utf8");
      if (out.length > MAX_OUTPUT * 1.5) out = out.slice(out.length - MAX_OUTPUT);
    };
    child.stdout.on("data", add);
    child.stderr.on("data", add);
    child.on("error", (e) => {
      Object.assign(run, { status: "error", endedAt: Date.now(), output: String(e) });
      o.update(run);
      resolve(run);
    });
    child.on("close", (code) => {
      const p = summarize(out, code, run.cwd, o.report, run.startedAt);
      const failed = code !== 0 || p.failed > 0;
      Object.assign(run, {
        status: failed ? "failed" : "passed",
        endedAt: Date.now(),
        passed: p.passed,
        failed: failed ? Math.max(p.failed, 1) : 0,
        skipped: p.skipped,
        failures: p.failures,
        output: out.slice(-MAX_OUTPUT),
      });
      o.update(run);
      resolve(run);
    });
  });
}
