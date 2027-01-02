import type { Spend, Usage } from "@saturn/protocol";
import { referenceRates, tokenKinds } from "@saturn/protocol/usage";
import type { RpcClient } from "./rpc.ts";

type Totals = {
  tokens: [number, number, number, number];
  turns: number;
  cost: number;
  unpriced: number;
  savings: number;
  missing: number;
  reported: number;
  reportedRecords: number;
  estimated: [number, number, number, number];
  estimatedRecords: number;
};

function empty(): Totals {
  return {
    tokens: [0, 0, 0, 0],
    turns: 0,
    cost: 0,
    unpriced: 0,
    savings: 0,
    missing: 0,
    reported: 0,
    reportedRecords: 0,
    estimated: [0, 0, 0, 0],
    estimatedRecords: 0,
  };
}

function add(sum: Totals, row: Spend): void {
  const tokens: [number, number, number, number] = [row.input, row.output, row.cacheRead, row.cacheWrite];
  for (let i = 0; i < 4; i++) sum.tokens[i]! += tokens[i]!;
  const count = row.turns;
  sum.turns += count;
  const rates = referenceRates(row);
  if (rates) {
    sum.savings += (row.cacheRead * (rates.input - rates.cacheRead)) / 1_000_000;
  } else {
    sum.missing += row.cacheRead;
  }
  if (row.cost != null && Number.isFinite(row.cost) && row.cost >= 0) {
    const absent = Math.min(count, row.unpriced ?? 0);
    sum.unpriced += absent;
    sum.reportedRecords += count - absent;
    sum.reported += row.cost;
    sum.cost += row.cost;
  } else if (rates) {
    sum.estimatedRecords += count;
    let subtotal = 0;
    for (let i = 0; i < 4; i++) {
      const amount = (tokens[i]! * rates[tokenKinds[i]!]) / 1_000_000;
      sum.estimated[i]! += amount;
      subtotal += amount;
    }
    sum.cost += subtotal;
  } else {
    sum.unpriced += count;
  }
}

function processed(sum: Totals): number {
  return sum.tokens[0] + sum.tokens[1] + sum.tokens[2] + sum.tokens[3];
}

function hit(sum: Totals): number | null {
  const input = sum.tokens[0] + sum.tokens[2] + sum.tokens[3];
  return input > 0 ? sum.tokens[2] / input : null;
}

function value(sum: Totals, cost: boolean): Record<string, unknown> {
  const [input, output, cacheRead, cacheWrite] = sum.tokens;
  const result: Record<string, unknown> = {
    records: sum.turns,
    input,
    output,
    cacheRead,
    cacheWrite,
    processed: processed(sum),
    cacheHitRate: hit(sum),
  };
  if (cost) {
    result.unpricedRecords = sum.unpriced;
    result.costUsd = sum.reportedRecords > 0 || sum.estimatedRecords > 0 ? sum.cost : null;
    result.cacheSavingsUsd = sum.missing === 0 || sum.missing < sum.tokens[2] ? sum.savings : null;
    result.cacheReadWithoutRates = sum.missing;
    const [ei, eo, er, ew] = sum.estimated;
    result.costBreakdown = {
      reported: { records: sum.reportedRecords, usd: sum.reported },
      estimated: { records: sum.estimatedRecords, inputUsd: ei, outputUsd: eo, cacheReadUsd: er, cacheWriteUsd: ew },
    };
  }
  return result;
}

function windowState(w: { label: string; used: number; resetsAt: number | null }, now: number) {
  if (!w.label.trim() || !Number.isFinite(w.used) || w.used < 0) return "unavailable";
  if (w.resetsAt != null && w.resetsAt <= now) return "expired";
  return "available";
}

function planStatus(plan: Usage["plans"][number], now: number): string {
  const current = plan.windows.filter((w) => windowState(w, now) === "available").length;
  const problem = Boolean(plan.error?.trim());
  if (current > 0) return current < plan.windows.length || problem ? "partial" : "available";
  if (problem || plan.windows.some((w) => windowState(w, now) === "unavailable")) return "unavailable";
  if (!plan.windows.length) return "empty";
  return "expired";
}

function limits(usage: Usage, now: number): Record<string, unknown> {
  const plans = usage.plans.map((plan) => {
    const item: Record<string, unknown> = { ...plan, status: planStatus(plan, now) };
    item.windows = plan.windows.map((window) => {
      const status = windowState(window, now);
      return {
        ...window,
        status,
        remaining: status === "available" ? Math.max(0, 100 - window.used) : null,
      };
    });
    return item;
  });
  return { machine: usage.machine.name, plans };
}

function parseDate(s: string): string {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(s)) throw new Error("Expected YYYY-MM-DD");
  const d = new Date(`${s}T00:00:00Z`);
  if (Number.isNaN(d.getTime()) || d.toISOString().slice(0, 10) !== s) throw new Error("Expected YYYY-MM-DD");
  return s;
}

function range(args: string[], today: string): { start: string; end: string } {
  let since: string | undefined;
  let until: string | undefined;
  if (args.length % 2 !== 0) throw new Error("Expected YYYY-MM-DD");
  for (let i = 0; i < args.length; i += 2) {
    const flag = args[i]!;
    const date = args[i + 1];
    if (!date) throw new Error("Expected YYYY-MM-DD");
    if (flag === "--since") {
      if (since) throw new Error("Repeated --since");
      since = parseDate(date);
    } else if (flag === "--until") {
      if (until) throw new Error("Repeated --until");
      until = parseDate(date);
    } else {
      throw new Error(`Unknown usage option ${flag}`);
    }
  }
  const end = until ?? today;
  const start = since ?? end;
  if (start > end) throw new Error("--since must be on or before --until");
  return { start, end };
}

function utcDay(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}

function report(rows: Spend[], start: string, end: string, cost: boolean): Record<string, unknown> {
  const groups = new Map<string, Totals>();
  const totals = empty();
  for (const row of rows) {
    const day = utcDay(row.hour);
    if (day < start || day > end) continue;
    add(totals, row);
    const key = JSON.stringify([day, row.agent, row.model]);
    const group = groups.get(key) ?? empty();
    add(group, row);
    groups.set(key, group);
  }
  const daily = [...groups.entries()]
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([key, sum]) => {
      const [date, provider, model] = JSON.parse(key) as [string, string, string];
      return { ...value(sum, cost), date, provider, model };
    });
  return { since: start, until: end, timezone: "UTC", daily, total: value(totals, cost) };
}

export async function usageQuery(client: RpcClient, args: string[]): Promise<unknown> {
  const today = new Date().toISOString().slice(0, 10);
  if (args[0] === "limits") {
    if (args.length !== 1) throw new Error("usage limits reads the current cached limits");
    const usage = (await client.call("usage.get", { refresh: false })) as Usage;
    return limits(usage, Date.now());
  }
  if (args[0] === "tokens" || args[0] === "cost") {
    const { start, end } = range(args.slice(1), today);
    const since = Date.parse(`${start}T00:00:00Z`);
    const rows = (await client.call("usage.spend", { since })) as Spend[];
    return report(rows, start, end, args[0] === "cost");
  }
  throw new Error("Expected usage limits, tokens or cost");
}
