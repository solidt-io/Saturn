import { expect, test } from "bun:test";
import { cacheSavings, modelKey, periodStart, priced, totals } from "@saturn/protocol/usage";
const row = { agent: "codex", model: "m", hour: 0, input: 100, output: 50, cacheRead: 800, cacheWrite: 100, cost: null, turns: 2 };
test("token totals include read and write once, cache hits use input only", () => {
  expect(totals([row])).toMatchObject({ processed: 1050, hit: 0.8, unpriced: 2 });
  expect(totals([]).hit).toBeNull();
});
test("custom API estimates replace the entire model price without changing reported data", () => {
  const updated = priced(row, { input: 2, output: 10, cacheRead: 0.5, cacheWrite: 3 });
  expect(updated.cost).toBeCloseTo(0.0014);
  expect(totals([updated, { ...row, unpriced: 1, cost: 0.2 }])).toMatchObject({ unpriced: 1, turns: 4 });
  expect(row.cost).toBeNull();
});
test("Codex estimates only known models with no reported price", () => {
  const sol = { ...row, model: "gpt-6.2-sol" };
  expect(priced(sol).cost).toBeCloseTo(0.00103, 8);
  expect(priced({ ...sol, cost: 0.003 }).cost).toBe(0.003);
  expect(priced({ ...sol, agent: "custom" }).cost).toBeNull();
  expect(priced(row).cost).toBeNull();
});

test("cache savings distinguish unavailable and partial rates from zero savings", () => {
  const unknown = { ...row, cost: 0.02 };
  expect(cacheSavings([unknown], {})).toEqual({ amount: null, missing: 800 });
  const other = { ...row, model: "custom" };
  const rates = { input: 10, output: 20, cacheRead: 2, cacheWrite: 10 };
  expect(cacheSavings([unknown, other], { [modelKey(other)]: rates })).toEqual({ amount: 0.0064, missing: 800 });
  expect(cacheSavings([other], { [modelKey(other)]: { ...rates, cacheRead: 10 } })).toEqual({ amount: 0, missing: 0 });
});
test("24 hourly buckets and 90 calendar days include the current bucket", () => {
  const now = new Date(2026, 11, 23, 12, 35).getTime();
  expect(periodStart("24h", now)).toBe((Math.floor(now / 3600000) - 23) * 3600000);
  expect(periodStart("90", now)).toBe(new Date(2026, 8, 25).getTime());
});
