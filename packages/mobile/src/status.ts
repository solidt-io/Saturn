import type { Session } from "@saturn/protocol";
import type { Live } from "./store.ts";
import type { Colors } from "./theme.ts";

export type Tone = "waiting" | "working" | "background" | "idle" | "failed" | "ended";

export function toneOf(s: Session, live: Live | undefined): Tone {
  if (live?.approvals.length) return "waiting";
  if (live?.busy) return "working";
  if (s.status === "exited") return s.exitCode ? "failed" : "ended";
  if (live?.background) return "background";
  return "idle";
}

export const toneLabel: Record<Tone, string> = {
  waiting: "Waiting for you",
  working: "Working",
  background: "Running in the background",
  idle: "Idle",
  failed: "Exited with an error",
  ended: "Ended",
};

export function toneColor(t: Tone, c: Colors): string {
  return { waiting: c.orange, working: c.acc, background: c.acc, idle: c.ter, failed: c.red, ended: c.ter }[t];
}

/** What runs in the session, as "claude · Opus 5.5" or the shell's command. */
export function describe(s: Session): string {
  if (s.kind === "agent") return [s.agent, s.modelLabel ?? s.model].filter(Boolean).join(" · ");
  return s.command.join(" ") || s.kind;
}
