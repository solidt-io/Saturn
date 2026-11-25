import type { Subprocess } from "bun";
import { existsSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { inheritedEnv } from "./env.ts";

const MAX_SCROLLBACK = 2_000_000;

export class Scrollback {
  private chunks: string[] = [];
  private size = 0;
  private max: number;

  constructor(max = MAX_SCROLLBACK) {
    this.max = max;
  }

  push(data: string): void {
    this.chunks.push(data);
    this.size += data.length;
    if (this.size <= this.max * 1.25) return;
    let text = this.chunks.join("");
    text = text.slice(text.length - this.max);
    const nl = text.indexOf("\n");
    if (nl > 0 && nl < 4096) text = text.slice(nl + 1);
    this.chunks = [text];
    this.size = text.length;
  }

  text(): string {
    if (this.chunks.length > 1) this.chunks = [this.chunks.join("")];
    return this.chunks[0] ?? "";
  }
}

export interface SpawnOpts {
  id: string;
  argv: string[];
  cwd: string;
  env?: Record<string, string>;
  cols?: number;
  rows?: number;
}

interface Live {
  proc: Subprocess;
  cols: number;
  rows: number;
  scrollback: Scrollback;
  lastOutput: number;
  input: string;
  sawCommand: boolean;
  quietUntil: number;
}

export interface PtyEvents {
  data(id: string, data: string): void;
  exit(id: string, code: number | null): void;
  activity(id: string, busy: boolean): void;
  firstCommand(id: string, line: string): void;
}

export class PtyManager {
  private live = new Map<string, Live>();
  private dead = new Map<string, Scrollback>();
  private busy = new Set<string>();
  private timer: ReturnType<typeof setInterval>;
  private dir: string;
  private ev: PtyEvents;

  constructor(dir: string, ev: PtyEvents) {
    this.dir = dir;
    this.ev = ev;
    this.timer = setInterval(() => this.tick(), 1000);
    this.timer.unref();
  }

  has(id: string): boolean {
    return this.live.has(id);
  }

  ids(): string[] {
    return [...this.live.keys()];
  }

  pid(id: string): number | null {
    return this.live.get(id)?.proc.pid ?? null;
  }

  spawn(o: SpawnOpts): void {
    if (this.live.has(o.id)) throw new Error(`session ${o.id} is already running`);
    const [file, ...args] = o.argv;
    const env = inheritedEnv();
    Object.assign(env, { TERM: "xterm-256color", COLORTERM: "truecolor", TERM_PROGRAM: "saturn" }, o.env ?? {});
    const cols = o.cols ?? 120;
    const rows = o.rows ?? 32;
    const prev = this.dead.get(o.id) ?? this.loadSaved(o.id);
    this.dead.delete(o.id);
    const scrollback = prev ?? new Scrollback();
    if (prev) scrollback.push("\r\n\x1b[2m── restarted ──\x1b[0m\r\n");
    const utf8 = new TextDecoder();
    const proc = Bun.spawn([file, ...args], {
      cwd: o.cwd,
      env,
      terminal: { cols, rows, data: (_t, d) => this.output(o.id, l, utf8.decode(d, { stream: true })) },
    });
    const l: Live = { proc, scrollback, cols, rows, lastOutput: Date.now(), input: "", sawCommand: false, quietUntil: 0 };
    this.live.set(o.id, l);
    void l.proc.exited.then((code) => {
      this.live.delete(o.id);
      this.busy.delete(o.id);
      l.proc.terminal?.close();
      l.scrollback.push(`\r\n\x1b[2m── exited ${code} ──\x1b[0m\r\n`);
      this.dead.set(o.id, l.scrollback);
      this.save(o.id, l.scrollback);
      this.ev.exit(o.id, code);
    });
  }

  write(id: string, data: string): void {
    const l = this.live.get(id);
    if (!l) return;
    l.proc.terminal?.write(data);
    if (l.sawCommand) return;
    for (const ch of data) {
      if (ch === "\r") {
        const line = l.input.trim();
        l.input = "";
        if (line) {
          l.sawCommand = true;
          this.ev.firstCommand(id, line);
          break;
        }
      } else if (ch === "\x7f") l.input = l.input.slice(0, -1);
      else if (ch === "\x03" || ch === "\x15") l.input = "";
      else if (ch >= " " && !data.startsWith("\x1b")) l.input += ch;
    }
  }

  resize(id: string, cols: number, rows: number): void {
    const l = this.live.get(id);
    if (!l || cols <= 1 || rows <= 1) return;
    const [c, r] = [Math.floor(cols), Math.floor(rows)];
    if (l.cols === c && l.rows === r) return;
    l.quietUntil = Date.now() + 400;
    [l.cols, l.rows] = [c, r];
    l.proc.terminal?.resize(c, r);
  }

  scrollback(id: string): string {
    const l = this.live.get(id);
    if (l) return l.scrollback.text();
    const d = this.dead.get(id) ?? this.loadSaved(id);
    if (d) this.dead.set(id, d);
    return d?.text() ?? "";
  }

  kill(id: string): void {
    this.live.get(id)?.proc.kill("SIGHUP");
  }

  forget(id: string): void {
    this.dead.delete(id);
    rmSync(this.file(id), { force: true });
  }

  shutdown(): void {
    clearInterval(this.timer);
    for (const [id, l] of this.live) {
      this.save(id, l.scrollback);
      l.proc.kill("SIGHUP");
    }
  }

  private output(id: string, l: Live, d: string): void {
    if (!d) return;
    l.scrollback.push(d);
    const now = Date.now();
    if (now >= l.quietUntil) {
      l.lastOutput = now;
      if (!this.busy.has(id)) {
        this.busy.add(id);
        this.ev.activity(id, true);
      }
    }
    this.ev.data(id, d);
  }

  private tick(): void {
    const now = Date.now();
    for (const id of this.busy) {
      const l = this.live.get(id);
      if (!l || now - l.lastOutput > 2500) {
        this.busy.delete(id);
        if (l) this.ev.activity(id, false);
      }
    }
  }

  private file(id: string): string {
    return join(this.dir, `${id}.log`);
  }

  private save(id: string, sb: Scrollback): void {
    try {
      writeFileSync(this.file(id), sb.text());
    } catch {}
  }

  private loadSaved(id: string): Scrollback | null {
    const f = this.file(id);
    if (!existsSync(f)) return null;
    const sb = new Scrollback();
    sb.push(readFileSync(f, "utf8"));
    return sb;
  }
}
