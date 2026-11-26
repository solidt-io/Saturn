import type { ApprovalDecision, ChatApproval, ChatItem, ChatState, Session } from "@saturn/protocol";
import { AcpDriver } from "./acp.ts";
import { ClaudeDriver, claudeHistory, claudeResumeArgv, claudeTranscript } from "./claude.ts";
import { CodexDriver, codexHistory, codexResumeArgv } from "./codex.ts";
import { codexRollout } from "./detect.ts";
import { fillTemplate } from "../argv.ts";
import type { Driver, DriverOpts, Prompt } from "./driver.ts";
import type { ImageStore } from "../images.ts";
import { ChatLog } from "./log.ts";

const IDLE_STOP = 15 * 60_000;

export interface HubHost {
  reset(state: ChatState): void;
  item(sessionId: string, item: ChatItem): void;
  delta(sessionId: string, itemId: string, text: string): void;
  status(sessionId: string, busy: boolean, approvals: ChatApproval[]): void;
  /** The agent assigned its own session id. */
  ref(sessionId: string, ref: string): void;
  /** The agent reported the model and effort it runs. */
  model(sessionId: string, label: string): void;
  /** How to start the agent for a session: binary, env and so on. */
  opts(s: Session): Omit<DriverOpts, "ref" | "images">;
  images: ImageStore;
}

/** The CLI command that opens a session's conversation; ACP agents need a resume template from their config. */
export function resumeArgv(s: Session, bin: string, template?: string): string[] {
  if (!s.ref) throw new Error("this session has no agent session to resume yet");
  if (s.driver === "claude") return claudeResumeArgv(bin, s.ref, s.model, s.access);
  if (s.driver === "codex") return codexResumeArgv(bin, s.ref, s.model, s.access);
  if (s.driver === "acp" && template) return fillTemplate(template, { ref: s.ref, model: s.model });
  throw new Error(`${s.agent ?? "this agent"} has no command to open its conversation in a terminal; set resume for it in config.toml`);
}

/** Keeps one chat log per session and starts the agent's process only while it is needed. */
export class ChatHub {
  private host: HubHost;
  private logs = new Map<string, ChatLog>();
  private drivers = new Map<string, Driver>();
  private used = new Map<string, number>();
  private timer: ReturnType<typeof setInterval>;

  constructor(host: HubHost) {
    this.host = host;
    this.timer = setInterval(() => this.reap(), 60_000);
    this.timer.unref();
  }

  private log(sid: string): ChatLog {
    let log = this.logs.get(sid);
    if (!log) {
      const host = this.host;
      log = new ChatLog(sid, {
        reset: (state) => host.reset(state),
        item: (item) => host.item(sid, item),
        delta: (itemId, text) => host.delta(sid, itemId, text),
        status: (busy, approvals) => host.status(sid, busy, approvals),
      });
      this.logs.set(sid, log);
    }
    return log;
  }

  private start(s: Session): Driver {
    const cur = this.drivers.get(s.id);
    if (cur?.alive()) return cur;
    if (!s.driver) throw new Error("this agent has no chat view");
    const log = this.log(s.id);
    const opts: DriverOpts = { ...this.host.opts(s), images: this.host.images, ref: s.ref };
    const hooks = {
      log,
      ref: (id: string) => this.host.ref(s.id, id),
      model: (label: string) => this.host.model(s.id, label),
      exit: (error: string | null) => {
        if (this.drivers.get(s.id) === driver) this.drivers.delete(s.id);
        if (error) log.notice(error);
      },
    };
    const driver: Driver = s.driver === "claude" ? new ClaudeDriver(opts, hooks) : s.driver === "acp" ? new AcpDriver(opts, hooks) : new CodexDriver(opts, hooks);
    this.drivers.set(s.id, driver);
    this.used.set(s.id, Date.now());
    driver.ready.catch((e: Error) => {
      if (!log.ready) log.reset([]);
      log.notice(e.message);
      log.setBusy(false);
      driver.stop();
    });
    return driver;
  }

  /** The conversation so far. Claude's is read from its transcript; Codex and ACP agents have to be asked, so their process starts. */
  state(s: Session): ChatState {
    const log = this.log(s.id);
    if (!log.ready && !this.drivers.has(s.id)) {
      if ((s.driver === "codex" || s.driver === "acp") && s.ref) this.start(s);
      else {
        const file = s.driver === "claude" && s.ref ? claudeTranscript(s.ref) : null;
        log.reset(file ? claudeHistory(file, s.cwd, this.host.images) : []);
      }
    }
    return log.state();
  }

  notice(s: Session, text: string, tone: "info" | "error" = "error"): void {
    this.state(s);
    this.log(s.id).notice(text, tone);
  }

  send(s: Session, p: Prompt | string): void {
    const driver = this.start(s);
    this.used.set(s.id, Date.now());
    driver.send(typeof p === "string" ? { text: p, images: [] } : p);
  }

  approve(sid: string, approval: string, decision: ApprovalDecision): void {
    this.used.set(sid, Date.now());
    this.drivers.get(sid)?.approve(approval, decision);
  }

  interrupt(sid: string): void {
    this.drivers.get(sid)?.interrupt();
  }

  busy(sid: string): boolean {
    return this.logs.get(sid)?.busy ?? false;
  }

  /** Resolves once the agent's process is gone, or after a few seconds if it does not go. */
  stop(sid: string): Promise<void> {
    const d = this.drivers.get(sid);
    this.drivers.delete(sid);
    d?.stop();
    this.logs.get(sid)?.setBusy(false);
    return d ? Promise.race([d.done, new Promise<void>((r) => setTimeout(r, 3000))]) : Promise.resolve();
  }

  /** Stops the agent and drops the log, so the next look reloads it from the agent's own history. */
  forget(sid: string): void {
    void this.stop(sid);
    this.logs.delete(sid);
    this.used.delete(sid);
  }

  /** The conversation as text, from the loaded log or else from the agent's own files, so it works for terminal sessions too. */
  text(s: Session): string {
    const log = this.logs.get(s.id);
    if (log?.ready) return log.text();
    if (!s.ref) return "";
    const file = s.driver === "claude" ? claudeTranscript(s.ref) : s.driver === "codex" ? codexRollout(s.ref) : null;
    if (!file) return "";
    const tmp = new ChatLog(s.id, { reset() {}, item() {}, delta() {}, status() {} });
    tmp.reset(s.driver === "claude" ? claudeHistory(file, s.cwd, this.host.images) : codexHistory(file));
    return tmp.text();
  }

  private reap(): void {
    const now = Date.now();
    for (const [sid, d] of this.drivers) {
      if (this.busy(sid) || now - (this.used.get(sid) ?? 0) < IDLE_STOP) continue;
      this.drivers.delete(sid);
      d.stop();
    }
  }

  shutdown(): void {
    clearInterval(this.timer);
    for (const d of this.drivers.values()) d.stop();
    this.drivers.clear();
  }
}
