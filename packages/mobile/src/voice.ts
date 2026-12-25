import type { ChatState } from "@saturn/protocol";
import { nextPart } from "./spoken.ts";

export type Phase = "paused" | "listening" | "sending" | "thinking" | "speaking";

export interface VoiceState {
  phase: Phase;
  /** What is being heard right now. */
  partial: string;
  /** The last thing the user said. */
  heard: string;
  error: string | null;
}

/** Listens for one utterance and reports exactly one of final, silence and error, unless stopped first. */
export interface Ears {
  listen(lang: string, on: { partial(text: string): void; final(text: string): void; silence(): void; error(message: string): void }): void;
  stop(): void;
}

/** Says one text and calls done once, also when it fails; not necessarily after a stop. */
export interface Mouth {
  say(text: string, lang: string, done: () => void): void;
  stop(): void;
}

export interface Line {
  send(text: string): Promise<void>;
  interrupt(): Promise<void>;
}

export type Talk = Pick<ChatState, "items" | "busy" | "approvals">;

/** The recognizer gives up after some seconds of silence, so this is about a minute or two without a word. */
const patience = 15;

/** A spoken conversation with one chat: listen, send, say the reply as it is written, listen again. */
export class Voice {
  state: VoiceState = { phase: "paused", partial: "", heard: "", error: null };
  private chat: Talk | null = null;
  private users = 0;
  /** How far each reply to the last user message has been said. */
  private said: number[] = [];
  private asked = new Set<string>();
  private saying = false;
  /** Sent, but the chat has not shown it is working on it yet. */
  private awaiting = false;
  private usersAtSend = 0;
  private skipping = false;
  private quiet = 0;
  /** Callbacks from an earlier listen or say are ignored. */
  private run = 0;

  private ears: Ears;
  private mouth: Mouth;
  private line: Line;
  private lang: string;
  private changed: (s: VoiceState) => void;

  constructor(ears: Ears, mouth: Mouth, line: Line, lang: string, changed: (s: VoiceState) => void) {
    this.ears = ears;
    this.mouth = mouth;
    this.line = line;
    this.lang = lang;
    this.changed = changed;
  }

  /** The chat as it is now. What was already there when the conversation began is not read aloud. */
  update(chat: Talk): void {
    const first = !this.chat;
    this.chat = chat;
    const users = chat.items.reduce((n, it) => n + (it.kind === "user" ? 1 : 0), 0);
    if (users !== this.users) {
      this.users = users;
      this.said = [];
    }
    if (first && !this.awaiting) this.markSaid();
    if (this.awaiting && (chat.busy || (users > this.usersAtSend && this.replies().length))) this.awaiting = false;
    this.pump();
  }

  start(): void {
    if (this.state.phase !== "paused") return;
    this.quiet = 0;
    this.set({ phase: "thinking", error: null });
    this.pump();
  }

  pause(): void {
    this.cancel();
    this.set({ phase: "paused", partial: "" });
  }

  /** The one big button: starts, pauses, or cuts the bot off to talk instead. */
  tap(): void {
    const { phase } = this.state;
    if (phase === "paused") return this.start();
    if (phase === "listening") return this.pause();
    if (phase === "sending") return;
    this.cancel();
    this.awaiting = false;
    this.skipping = true;
    if (this.chat?.busy) this.line.interrupt().catch((e: unknown) => this.fail(e));
    this.set({ phase: "thinking" });
    this.pump();
  }

  retry(): void {
    if (this.state.phase === "paused" && this.state.heard) void this.submit(this.state.heard);
  }

  setLang(lang: string): void {
    if (lang === this.lang) return;
    this.lang = lang;
    if (this.state.phase !== "listening") return;
    this.cancel();
    this.listen();
  }

  private set(change: Partial<VoiceState>): void {
    this.state = { ...this.state, ...change };
    this.changed(this.state);
  }

  private cancel(): void {
    this.run++;
    this.saying = false;
    this.ears.stop();
    this.mouth.stop();
  }

  /** The driver may not be looking, so a failure is also said. */
  private fail(e: unknown): void {
    const error = e instanceof Error ? e.message : String(e);
    this.cancel();
    this.set({ phase: "paused", partial: "", error });
    this.mouth.say(error, this.lang, () => {});
  }

  private replies(): string[] {
    const items = this.chat?.items ?? [];
    let i = items.length;
    while (i && items[i - 1].kind !== "user") i--;
    return items.slice(i).flatMap((it) => (it.kind === "assistant" || (it.kind === "notice" && it.tone === "error") ? [it.text] : []));
  }

  private markSaid(): void {
    this.said = this.replies().map((r) => r.length);
    for (const a of this.chat?.approvals ?? []) this.asked.add(a.id);
  }

  private listen(): void {
    const run = ++this.run;
    const current = () => run === this.run;
    this.set({ phase: "listening", partial: "" });
    this.ears.listen(this.lang, {
      partial: (partial) => current() && this.set({ partial }),
      final: (text) => {
        if (!current()) return;
        if (!text.trim()) return this.silence();
        this.quiet = 0;
        void this.submit(text.trim());
      },
      silence: () => current() && this.silence(),
      error: (message) => current() && this.fail(message),
    });
  }

  private silence(): void {
    if (++this.quiet < patience) this.listen();
    else this.pause();
  }

  private async submit(text: string): Promise<void> {
    this.run++;
    this.awaiting = true;
    this.skipping = false;
    this.usersAtSend = this.users;
    this.set({ phase: "sending", partial: "", heard: text, error: null });
    try {
      await this.line.send(text);
      if (this.state.phase !== "sending") return;
      this.set({ phase: "thinking" });
      this.pump();
    } catch (e) {
      this.awaiting = false;
      this.fail(e);
    }
  }

  private say(text: string, after: () => void): void {
    const run = ++this.run;
    this.saying = true;
    this.set({ phase: "speaking" });
    this.mouth.say(text, this.lang, () => {
      if (run !== this.run) return;
      this.saying = false;
      after();
      this.pump();
    });
  }

  private pump(): void {
    const { phase } = this.state;
    if (this.saying || (phase !== "thinking" && phase !== "speaking")) return;
    if (this.skipping) this.markSaid();
    const busy = this.chat?.busy ?? false;
    const replies = this.awaiting ? [] : this.replies();
    const said = this.said;
    for (const [i, text] of replies.entries()) {
      const { say, next } = nextPart(text, said[i] ?? 0, !busy || i < replies.length - 1);
      if (say) return this.say(say, () => (said[i] = next));
      said[i] = next;
    }
    const ask = this.chat?.approvals.find((a) => !this.asked.has(a.id));
    if (ask) return this.say(ask.questions?.map((q) => q.question).join("\n") || ask.title, () => this.asked.add(ask.id));
    if (!busy && !this.awaiting) {
      this.skipping = false;
      this.listen();
    } else if (phase !== "thinking") this.set({ phase: "thinking" });
  }
}
