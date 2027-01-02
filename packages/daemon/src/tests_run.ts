import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, statSync, unlinkSync } from "node:fs";
import { dirname, isAbsolute, join, resolve } from "node:path";
import type { TestFailure, TestRun, TestStatus } from "@saturn/protocol";

const MAX_OUTPUT = 200_000;
const MAX_FAILURES = 50;
const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\r/g;
const EXT =
  "ts|tsx|mts|cts|js|jsx|mjs|cjs|vue|svelte|py|rs|go|php|lua|rb|java|kt|c|cc|cpp|h|hpp|cs|swift|ex|exs|nix|zig";
const LOC = new RegExp(
  `(?:file://)?((?:(?<!\\w)[A-Za-z]:)?[\\w.@~+/-]*?[\\w@+-]+\\.(?:${EXT})):(\\d+)(?::(\\d+))?`,
  "g",
);
const SAFE = /^[\w@%+=:,./-]+$/;
const NOISE = /^at |^\d+ \||^[|^~ ]+$/;
const FAIL = /(?:FAIL|✗|×|✕|---\s*FAIL:|FAILED)\s+(.+)/;
const ERRORISH = /Error|assert|expected/i;

export type Location = { file: string; line: number; col: number | null };
export type Parsed = { passed: number; failed: number; skipped: number; failures: TestFailure[] };

export function stripAnsi(text: string): string {
  return text.replace(ANSI, "");
}

export function quote(arg: string): string {
  if (!arg) return "''";
  if (SAFE.test(arg)) return arg;
  return `'${arg.replaceAll("'", "'\\''")}'`;
}

function relative(from: string, to: string): string {
  const a = resolve(from).split("/").filter(Boolean);
  const b = resolve(to).split("/").filter(Boolean);
  let common = 0;
  while (common < a.length && common < b.length && a[common] === b[common]) common += 1;
  return [...Array(a.length - common).fill(".."), ...b.slice(common)].join("/");
}

function normalize(file: string, cwd: string): string | null {
  let path = file.startsWith("file://") ? file.slice("file://".length) : file;
  if (path.startsWith("./")) path = path.slice(2);
  if (path.startsWith("/")) {
    const rel = relative(isAbsolute(cwd) ? cwd : resolve(cwd), path);
    if (rel.startsWith("..")) return null;
    path = rel;
  }
  if (path.includes("node_modules/") || path.startsWith("node:") || path.includes("/.pnpm/")) return null;
  return path;
}

function isFile(cwd: string, file: string): boolean {
  try {
    return statSync(join(cwd, file)).isFile();
  } catch {
    return false;
  }
}

export function locations(text: string, cwd: string, mustExist: boolean): Location[] {
  const out: Location[] = [];
  const seen = new Set<string>();
  const clean = stripAnsi(text);
  for (const match of clean.matchAll(LOC)) {
    const file = normalize(match[1] ?? "", cwd);
    if (!file) continue;
    if (mustExist && !isFile(cwd, file)) continue;
    const line = Number(match[2]);
    const key = `${file}:${line}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({ file, line, col: match[3] ? Number(match[3]) : null });
  }
  return out;
}

type Node = {
  name: string;
  attrs: Record<string, string>;
  children: Node[];
  text: string;
};

const ENTITIES: Record<string, string> = {
  lt: "<",
  gt: ">",
  amp: "&",
  apos: "'",
  quot: '"',
  nbsp: "\u00a0",
  cent: "¢",
  pound: "£",
  yen: "¥",
  euro: "€",
  copy: "©",
  reg: "®",
  inr: "₹",
};

function unescape(raw: string): string {
  return raw.replace(/&([^&\s;]+);/g, (all, name: string) => {
    if (name.startsWith("#")) {
      const hex = name[1] === "x" || name[1] === "X";
      const code = Number.parseInt(hex ? name.slice(2) : name.slice(1), hex ? 16 : 10);
      return Number.isFinite(code) ? String.fromCodePoint(code) : all;
    }
    return ENTITIES[name] ?? all;
  });
}

function parseAttrs(raw: string): Record<string, string> {
  const attrs: Record<string, string> = {};
  const re = /([^\s=]+)\s*=\s*("([^"]*)"|'([^']*)')/g;
  for (const match of raw.matchAll(re)) {
    attrs[match[1]!] = unescape(match[3] ?? match[4] ?? "");
  }
  return attrs;
}

/** Lenient tree: stops at the first syntax error and keeps what it has. */
function parseXml(xml: string): Node {
  const root: Node = { name: "", attrs: {}, children: [], text: "" };
  const stack = [root];
  const re =
    /<!\[CDATA\[([\s\S]*?)\]\]>|<!--[\s\S]*?-->|<\/([^\s>]+)\s*>|<([^\s/>]+)([^>]*)\/>|<([^\s/>]+)([^>]*)>|([^<]+)/g;
  for (const match of xml.matchAll(re)) {
    const top = stack[stack.length - 1]!;
    if (match[1] != null) {
      top.text += match[1].replaceAll("&", "&amp;");
    } else if (match[2]) {
      if (stack.length > 1) stack.pop();
    } else if (match[3]) {
      top.children.push({ name: match[3], attrs: parseAttrs(match[4] ?? ""), children: [], text: "" });
    } else if (match[5]) {
      const node: Node = { name: match[5], attrs: parseAttrs(match[6] ?? ""), children: [], text: "" };
      top.children.push(node);
      stack.push(node);
    } else if (match[7]) {
      top.text += match[7];
    }
  }
  const finish = (node: Node) => {
    node.text = unescape(node.text.trim());
    for (const child of node.children) finish(child);
  };
  finish(root);
  return root;
}

function first(node: Node, name: string): Node | undefined {
  return node.children.find((child) => child.name === name);
}

function all(node: Node, name: string): Node[] {
  return node.children.filter((child) => child.name === name);
}

function textOf(node: Node): string {
  return [node.attrs.message ?? "", node.text].filter(Boolean).join("\n");
}

function walkSuites(node: Node, suites: Node[]): void {
  for (const suite of all(node, "testsuite")) {
    suites.push(suite);
    walkSuites(suite, suites);
  }
}

export function parseJunit(xml: string, cwd: string, mustExist: boolean): Parsed {
  const doc = parseXml(xml);
  const suites: Node[] = [];
  const wrapped = first(doc, "testsuites");
  if (wrapped) {
    suites.push(wrapped);
    walkSuites(wrapped, suites);
  }
  walkSuites(doc, suites);
  const parsed: Parsed = { passed: 0, failed: 0, skipped: 0, failures: [] };
  for (const suite of suites) {
    for (const test of all(suite, "testcase")) {
      const fail = first(test, "failure") ?? first(test, "error");
      if (fail) {
        parsed.failed += 1;
        if (parsed.failures.length >= MAX_FAILURES) continue;
        const msg = textOf(fail);
        const attrFile = test.attrs.file ? normalize(test.attrs.file, cwd) : null;
        const loc = locations(msg, cwd, mustExist)[0];
        const head = msg
          .split("\n")
          .map((line) => line.trim())
          .filter(Boolean)
          .slice(0, 2)
          .join("\n");
        const name = [test.attrs.classname, test.attrs.name].filter(Boolean).join(" › ");
        const attrLine = test.attrs.line ? Number(test.attrs.line.trim()) : null;
        parsed.failures.push({
          name,
          file: loc?.file ?? attrFile,
          line: loc?.line ?? (Number.isFinite(attrLine) ? attrLine : null),
          col: loc?.col ?? null,
          message: head.slice(0, 500),
        });
      } else if (first(test, "skipped")) {
        parsed.skipped += 1;
      } else {
        parsed.passed += 1;
      }
    }
  }
  return parsed;
}

function num(match: RegExpMatchArray, index: number): number {
  return Number(match[index] ?? 0) || 0;
}

const SUMMARIES: { re: RegExp; map: (match: RegExpMatchArray) => Partial<Parsed> }[] = [
  {
    re: /test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored/g,
    map: (m) => ({ passed: num(m, 1), failed: num(m, 2), skipped: num(m, 3) }),
  },
  {
    re: /Tests?\s+(?:(\d+) failed\s*\|\s*)?(?:(\d+) passed)?(?:\s*\|\s*(\d+) skipped)?\s*\(\d+\)/g,
    map: (m) => ({ failed: num(m, 1), passed: num(m, 2), skipped: num(m, 3) }),
  },
  {
    re: /Tests:\s+(?:(\d+) failed, )?(?:(\d+) skipped, )?(?:(\d+) passed, )?\d+ total/g,
    map: (m) => ({ failed: num(m, 1), skipped: num(m, 2), passed: num(m, 3) }),
  },
  {
    re: /=+ (?:(\d+) failed)?,? ?(?:(\d+) passed)?,? ?(?:(\d+) skipped)?.* in [\d.]+s/g,
    map: (m) => ({ failed: num(m, 1), passed: num(m, 2), skipped: num(m, 3) }),
  },
  {
    re: /^[ℹ#] tests \d+\n[ℹ#] suites \d+\n[ℹ#] pass (\d+)\n[ℹ#] fail (\d+)\n(?:[ℹ#] cancelled \d+\n)?[ℹ#] skipped (\d+)/gm,
    map: (m) => ({ passed: num(m, 1), failed: num(m, 2), skipped: num(m, 3) }),
  },
  {
    re: /^ {2}(\d+) (failed|flaky|skipped|passed)(?: \([\d.]+m?s\))?$/gm,
    map: (m) => {
      const value = num(m, 1);
      if (m[2] === "failed") return { failed: value };
      if (m[2] === "skipped") return { skipped: value };
      return { passed: value };
    },
  },
];

function nearestMessage(lines: string[], index: number): { name: string; message: string } {
  let name = "";
  const own = lines[index]!.trim();
  let message = own;
  for (let j = index; j >= Math.max(0, index - 15); j--) {
    const line = lines[j]!.trim();
    if (!message || NOISE.test(message)) message = line;
    const fail = FAIL.exec(line);
    if (fail) {
      name = fail[1]!.trim();
      break;
    }
    if (ERRORISH.test(line) && message === own) message = line;
  }
  return { name: name.slice(0, 200), message: message.slice(0, 500) };
}

export function parseOutput(output: string, cwd: string, mustExist: boolean): Parsed {
  const text = stripAnsi(output);
  const parsed: Parsed = { passed: 0, failed: 0, skipped: 0, failures: [] };
  for (const summary of SUMMARIES) {
    const matches = [...text.matchAll(summary.re)];
    if (!matches.length) continue;
    for (const match of matches) {
      const counts = summary.map(match);
      parsed.passed += counts.passed ?? 0;
      parsed.failed += counts.failed ?? 0;
      parsed.skipped += counts.skipped ?? 0;
    }
    break;
  }
  const lines = text.split("\n");
  const seen = new Set<string>();
  for (let i = 0; i < lines.length && parsed.failures.length < MAX_FAILURES; i++) {
    for (const loc of locations(lines[i]!, cwd, mustExist)) {
      const key = `${loc.file}:${loc.line}`;
      if (seen.has(key)) continue;
      seen.add(key);
      const near = nearestMessage(lines, i);
      parsed.failures.push({
        name: near.name,
        file: loc.file,
        line: loc.line,
        col: loc.col,
        message: near.message,
      });
    }
  }
  return parsed;
}

function reportPath(cwd: string, report: string): string {
  return report.startsWith("/") ? report : join(cwd, report);
}

function mtimeMs(path: string): number | null {
  try {
    return statSync(path).mtimeMs;
  } catch {
    return null;
  }
}

export function summarize(
  output: string,
  code: number | null,
  cwd: string,
  report: string | null,
  since: number,
): Parsed {
  let parsed: Parsed | null = null;
  if (report) {
    const file = reportPath(cwd, report);
    const mtime = mtimeMs(file);
    if (mtime != null && mtime >= since - 1000) {
      try {
        parsed = parseJunit(readFileSync(file, "utf8"), cwd, true);
      } catch {
        parsed = null;
      }
    }
  }
  let result =
    parsed && parsed.passed + parsed.failed + parsed.skipped > 0 ? parsed : parseOutput(output, cwd, true);
  if (code === 0 && result.failed === 0) result = { ...result, failures: [] };
  return result;
}

function tail(text: string, n: number): string {
  return text.length <= n ? text : text.slice(text.length - n);
}

function spawnError(shell: string, error: NodeJS.ErrnoException): string {
  if (error.code === "ENOENT") return `Error: spawn ${shell} ENOENT`;
  return `Error: spawn ${shell} ${error.message}`;
}

export type RunOpts = {
  run: TestRun;
  shell: string;
  report: string | null;
  env: Record<string, string>;
  update: (run: TestRun) => void;
};

/** Clears an old report before the run so a stale one is never read back. */
export function prepareReport(cwd: string, report: string | null): void {
  if (!report) return;
  const file = reportPath(cwd, report);
  try {
    unlinkSync(file);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  mkdirSync(dirname(file), { recursive: true });
}

export function runTest(opts: RunOpts): Promise<TestRun> {
  prepareReport(opts.run.cwd, opts.report);
  return new Promise((resolveRun) => {
    const run = { ...opts.run };
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      opts.update(run);
      resolveRun(run);
    };
    const child = spawn(opts.shell, ["-lc", run.command], {
      cwd: run.cwd,
      env: { ...process.env, ...opts.env, CI: "1", FORCE_COLOR: "0", NO_COLOR: "1" },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let output = "";
    const append = (chunk: Buffer | string) => {
      output += String(chunk);
      if (output.length > (MAX_OUTPUT * 3) / 2) output = tail(output, MAX_OUTPUT);
    };
    child.stdout?.on("data", append);
    child.stderr?.on("data", append);
    child.on("error", (error) => {
      run.status = "error";
      run.endedAt = Date.now();
      run.output = spawnError(opts.shell, error as NodeJS.ErrnoException);
      finish();
    });
    child.on("close", (code) => {
      if (done) return;
      const parsed = summarize(output, code, run.cwd, opts.report, run.startedAt);
      const failed = code !== 0 || parsed.failed > 0;
      run.status = (failed ? "failed" : "passed") as TestStatus;
      run.endedAt = Date.now();
      run.passed = parsed.passed;
      run.failed = failed ? Math.max(parsed.failed, 1) : 0;
      run.skipped = parsed.skipped;
      run.failures = parsed.failures;
      run.output = tail(output, MAX_OUTPUT);
      finish();
    });
  });
}

export function fillReport(value: string, report: string): string {
  return value.replaceAll("{report}", report);
}
