import type { ChatApproval, Session } from "@saturn/protocol";

/** Where a session is, as the sidebar, tabs and lists show it. */
export type Phase = "limited" | "approval" | "question" | "working" | "background" | "done" | "idle" | "failed" | "ended";

/** What a chat last reported over chat.status. */
export interface Live {
  busy: boolean;
  background?: number;
  approvals: ChatApproval[];
}

const DOT: Record<Phase, string> = {
  limited: "dot-wait",
  approval: "dot-wait",
  question: "dot-wait",
  working: "dot-busy",
  background: "dot-back",
  done: "dot-done",
  idle: "dot-idle",
  failed: "dot-bad",
  ended: "dot-off",
};

/** The phases that wait on you, most pressing first. */
export const NEEDS_YOU: Phase[] = ["approval", "question", "done"];

/**
 * An approval or question holds the agent up, so it wins over busy. Done is an agent that went quiet after
 * `seen`, the lastActivity it had when you last looked at it, so it stays marked until you open it.
 * What it left running in the background shows once you have seen the answer, since a dev server may run for days.
 */
export function phaseOf(s: Session, live: Live | undefined, seen: number | undefined): Phase {
  if (s.status === "exited") return s.exitCode ? "failed" : "ended";
  if (live?.approvals.length) return live.approvals.some((a) => a.questions?.length) ? "question" : "approval";
  if (live?.busy || s.status === "running") return "working";
  if (s.kind === "agent" && seen !== undefined && s.lastActivity > seen) return "done";
  if (live?.background) return "background";
  return "idle";
}

export function phaseDot(p: Phase): string {
  return DOT[p];
}

export function behind(live: Pick<Live, "background"> | undefined): string {
  return `${live?.background ?? 0} running in the background`;
}

/** A terminal agent that went quiet may be done or may be asking in its own UI; only a chat knows which. */
export function phaseLabel(p: Phase, s: Session, live?: Live): string {
  switch (p) {
    case "limited": return "Usage limit reached";
    case "approval":
      return live?.approvals[0] ? `Needs approval: ${live.approvals[0].title}` : "Needs approval";
    case "question":
      return "Has a question for you";
    case "working":
      return "Working";
    case "background":
      return behind(live);
    case "done":
      return s.view !== "chat" ? "Your turn" : live?.background ? `Done · ${behind(live)}` : "Done";
    case "idle":
      return "Idle";
    case "failed":
      return `Exited with code ${s.exitCode}`;
    case "ended":
      return "Stopped";
  }
}

/** The most pressing phase in a group, for a collapsed project. */
export function urgent(phases: Phase[]): Phase | null {
  for (const p of [...NEEDS_YOU, "limited", "working", "background"] as Phase[]) if (phases.includes(p)) return p;
  return null;
}

export type Sound = "input" | "done";

const ASKS: Phase[] = ["approval", "question"];

/** The sound for a session going from was to now: it started asking you, or an agent's turn ended. */
export function cue(was: Phase, now: Phase, agent: boolean): Sound | null {
  if (ASKS.includes(now) && !ASKS.includes(was)) return "input";
  if (agent && was === "working" && (now === "done" || now === "idle" || now === "background")) return "done";
  return null;
}
