import type { PlanUsage, UsageWindow } from "@saturn/protocol";
import { readLimitSamples, recordLimitSample, windowPeriodMs, type LimitSample } from "./t3/limitForecast.ts";

const HOUR = 3600000;

export function quotaKey(plan: PlanUsage, machine: string | null, label: string) {
  return JSON.stringify([plan.provider, plan.accountKey || [machine, plan.label], label]);
}

export function recordPlans(plans: PlanUsage[], machine: string | null) {
  for (const plan of plans) {
    if (plan.error || !Number.isFinite(plan.fetchedAt)) continue;
    for (const w of plan.windows) {
      if (!Number.isFinite(w.used) || (w.resetsAt != null && w.resetsAt <= plan.fetchedAt)) continue;
      recordLimitSample(quotaKey(plan, machine, w.label), {
        at: plan.fetchedAt, remaining: Math.max(0, Math.min(100, 100 - w.used)), resetsAt: w.resetsAt,
      });
    }
  }
}

export function predictWindow(w: UsageWindow, at: number, now: number, samples: LimitSample[]) {
  const remaining = Math.max(0, Math.min(100, 100 - w.used));
  const period = windowPeriodMs(w.label);
  const reset = w.resetsAt;
  const start = reset && period ? reset - period : -Infinity;
  // Only compare readings from the current allowance. A top-up also starts a new baseline.
  const history: LimitSample[] = [];
  for (const point of [...samples, { at, remaining, resetsAt: reset }]) {
    if (point.at < start || point.at > at || point.resetsAt !== reset) continue;
    if (history.length && point.remaining > history.at(-1)!.remaining) history.length = 0;
    if (point.at === history.at(-1)?.at) history.pop();
    history.push(point);
  }
  const lookback = period && period <= 24 * HOUR ? 4 * HOUR : 24 * HOUR;
  const first = history.find(p => p.at >= at - lookback);
  const hours = first ? (at - first.at) / HOUR : 0;
  const stale = now - at > HOUR / 2 || (reset != null && reset <= now);
  const rate = !stale && first && hours >= 0.25 ? (first.remaining - remaining) / hours : null;
  const empty = rate && rate > 0 ? at + remaining / rate * HOUR : null;
  const emptyAt = empty && (reset == null || empty < reset) ? empty : null;
  const sustainable = !stale && reset && reset > at ? remaining * HOUR / (reset - at) : null;
  const atReset = reset && rate != null ? Math.max(0, remaining - rate * (reset - at) / HOUR) : null;
  const status = stale ? "Outdated" : remaining === 0 ? "Limit reached" : rate == null ? "Collecting data" :
    emptyAt ? (emptyAt <= now ? "Check usage" : reset ? "At risk" : "No reset time") :
    rate === 0 ? "No recent use" : "On track";
  return { label:w.label, remaining, reset, history, at, hours, rate, sustainable, emptyAt, atReset, status, stale };
}

export function planForecast(plan: PlanUsage, machine: string | null, now: number) {
  return plan.windows.map(w => {
    const key = quotaKey(plan, machine, w.label);
    return { key, plan, ...predictWindow(w, plan.fetchedAt, now, readLimitSamples(key)) };
  });
}
export type Prediction = ReturnType<typeof planForecast>[number];
