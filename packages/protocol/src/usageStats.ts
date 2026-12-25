import codexRates from "../../../crates/saturn-base/src/codex_rates.json" with { type: "json" };
import type { Spend } from "./index.ts";

export const tokenKinds = ["input", "output", "cacheRead", "cacheWrite"] as const;
export type Rates = Record<(typeof tokenKinds)[number], number>;
export const rateLabels = { input: "Input", output: "Output", cacheRead: "Cache read", cacheWrite: "Cache write" };
export const modelKey = (s: Spend) => JSON.stringify([s.agent, s.model]);
export const processed = (s: Spend) => s.input + s.cacheRead + s.cacheWrite + s.output;
// Standard short-context reference rates, USD per million tokens, 2026-12-22.
// https://developers.openai.com/api/docs/pricing.md
// Hourly rows lack per-request context length, tier and cache TTL.
const standard = new Map(Object.entries(codexRates));
export function referenceRates(row: Pick<Spend, "agent" | "model">): Rates | undefined {
  const match = row.agent === "codex" && standard.get(row.model);
  if (!match) return;
  const [input, output, cacheRead, cacheWrite] = match;
  return { input, output, cacheRead, cacheWrite };
}

export function priced(row: Spend, rates?: Rates): Spend {
  if (!rates && row.cost === null) rates = referenceRates(row);
  if (!rates) return row;
  const cost = tokenKinds.reduce((sum, k) => sum + row[k] * rates[k], 0) / 1_000_000;
  return { ...row, cost, unpriced: 0 };
}

export function totals(rows: Spend[]) {
  const sums = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, turns: 0, cost: 0, unpriced: 0 };
  for (const row of rows) {
    for (const k of tokenKinds) sums[k] += row[k];
    sums.turns += row.turns;
    sums.cost += row.cost ?? 0;
    sums.unpriced += row.unpriced ?? (row.cost === null ? row.turns : 0);
  }
  const input = sums.input + sums.cacheRead + sums.cacheWrite;
  return { ...sums, processed: input + sums.output, hit: input ? sums.cacheRead / input : null };
}

/** A reported total alone cannot tell us how much cached reads saved. */
export function cacheSavings(rows: Spend[], prices: Record<string, Rates>) {
  let amount = 0,
    known = 0,
    missing = 0;
  for (const row of rows) {
    if (!row.cacheRead) continue;
    const rates = prices[modelKey(row)] ?? referenceRates(row);
    if (!rates) missing += row.cacheRead;
    else {
      known += row.cacheRead;
      amount += (row.cacheRead * (rates.input - rates.cacheRead)) / 1_000_000;
    }
  }
  return { amount: missing && !known ? null : amount, missing };
}

export type UsagePeriod = "today" | "24h" | "7" | "30" | "90";
export function periodStart(period: UsagePeriod, now: number): number {
  // The daemon returns whole UTC hour buckets. Include the current partial hour.
  if (period === "24h") return (Math.floor(now / 3600000) - 23) * 3600000;
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  return period === "today" ? start.getTime() : start.setDate(start.getDate() - Number(period) + 1);
}
