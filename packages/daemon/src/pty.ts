import { spawn } from "node-pty";
import type { IPty } from "node-pty";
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
  pty: IPty;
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
    return this.live.get(id)?.pty.pid ?? null;
  }

  spawn(o: SpawnOpts): void {
    if (this.live.has(o.id)) throw new Error(`session ${o.id} is already running`);
    const [file, ...args] = o.argv;
    const env = inheritedEnv();
    Object.assign(env, { TERM: "xterm-256color", COLORTERM: "truecolor", TERM_PROGRAM: "saturn" }, o.env ?? {});
    const pty = spawn(file, args, { name: "xterm-256color", cols: o.cols ?? 120, rows: o.rows ?? 32, cwd: o.cwd, env });
    const prev = this.dead.get(o.id) ?? this.loadSaved(o.id);
    this.dead.delete(o.id);
    const scrollback = prev ?? new Scrollback();
    if (prev) scrollback.push("\r\n\x1b[2m── restarted ──\x1b[0m\r\n");
    const l: Live = { pty, scrollback, lastOutput: Date.now(), input: "", sawCommand: false, quietUntil: 0 };
    this.live.set(o.id, l);
    pty.onData((d) => {
      l.scrollback.push(d);
      const now = Date.now();
      if (now < l.quietUntil) {
        this.ev.data(o.id, d);
        return;
      }
      l.lastOutput = now;
      if (!this.busy.has(o.id)) {
        this.busy.add(o.id);
        this.ev.activity(o.id, true);
      }
      this.ev.data(o.id, d);
    });
    pty.onExit(({ exitCode }) => {
      this.live.delete(o.id);
      this.busy.delete(o.id);
      l.scrollback.push(`\r\n\x1b[2m── exited ${exitCode} ──\x1b[0m\r\n`);
      this.dead.set(o.id, l.scrollback);
      this.save(o.id, l.scrollback);
      this.ev.exit(o.id, exitCode);
    });
  }

  write(id: string, data: string): void {
    const l = this.live.get(id);
    if (!l) return;
    l.pty.write(data);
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
    if (l.pty.cols === Math.floor(cols) && l.pty.rows === Math.floor(rows)) return;
    l.quietUntil = Date.now() + 400;
    l.pty.resize(Math.floor(cols), Math.floor(rows));
  }

  scrollback(id: string): string {
    const l = this.live.get(id);
    if (l) return l.scrollback.text();
    const d = this.dead.get(id) ?? this.loadSaved(id);
    if (d) this.dead.set(id, d);
    return d?.text() ?? "";
  }

  kill(id: string): void {
    this.live.get(id)?.pty.kill();
  }

  forget(id: string): void {
    this.dead.delete(id);
    rmSync(this.file(id), { force: true });
  }

  shutdown(): void {
    clearInterval(this.timer);
    for (const [id, l] of this.live) {
      this.save(id, l.scrollback);
      l.pty.kill();
    }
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
