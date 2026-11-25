import { describe, expect, it } from "bun:test";
import {
  agyToken,
  antigravityWindows,
  claudeWindows,
  cursorWindows,
  decodeGoKeyring,
  envValue,
  grokToken,
  grokWindows,
  mistralWindows,
  opencodeWindows,
} from "../src/usage.ts";

const HOUR = 3600_000;

describe("usage parsers", () => {
  it("adds Claude's per-model weekly limits once", () => {
    const w = claudeWindows({
      five_hour: { utilization: 10, resets_at: "2026-11-25T03:00:00Z" },
      seven_day: { utilization: 30, resets_at: "2026-11-30T00:00:00Z" },
      seven_day_opus: { utilization: 5, resets_at: null },
      limits: [
        { kind: "session", percent: 10, resets_at: "2026-11-25T03:00:00Z" },
        { kind: "weekly_scoped", percent: 7, resets_at: null, scope: { model: { id: "x", display_name: "Opus" } } },
        { kind: "weekly_scoped", percent: 42, resets_at: "2026-11-30T00:00:00Z", scope: { model: { id: "y", display_name: "Fable" } } },
      ],
    });
    expect(w.map((x) => [x.label, x.used])).toEqual([
      ["5h", 10],
      ["week", 30],
      ["week opus", 5],
      ["week fable", 42],
    ]);
  });

  it("reads Antigravity quota groups", () => {
    const at = Date.parse("2026-11-25T10:00:00Z");
    const w = antigravityWindows(
      {
        groups: [
          {
            displayName: "Gemini models",
            buckets: [
              { bucketId: "gemini-pro-5h", window: "5h", remainingFraction: 0.75, resetTime: "2026-11-25T12:00:00Z" },
              { bucketId: "gemini-pro-weekly", window: "weekly", remainingFraction: 1, resetTime: new Date(at + 7 * 24 * HOUR).toISOString() },
            ],
          },
          {
            displayName: "Third party",
            buckets: [
              { bucketId: "3p-weekly", window: "weekly", remainingFraction: 0.1, resetTime: "2026-11-28T00:00:00Z" },
              { bucketId: "3p-off", window: "5h", remainingFraction: 0, disabled: true },
            ],
          },
        ],
      },
      at,
    );
    expect(w).toEqual([
      { label: "5h Gemini", used: 25, resetsAt: Date.parse("2026-11-25T12:00:00Z") },
      { label: "week Gemini", used: 0, resetsAt: null },
      { label: "week Claude & GPT", used: 90, resetsAt: Date.parse("2026-11-28T00:00:00Z") },
    ]);
  });

  it("reads flat Antigravity buckets and keeps group names for named families", () => {
    const w = antigravityWindows({ buckets: [{ bucketId: "gemini-argon-5h", window: "5h", remainingFraction: 1.5 }] }, 0);
    expect(w).toEqual([{ label: "5h Gemini Argon", used: 0, resetsAt: null }]);
  });

  it("parses agy tokens and go-keyring encodings", () => {
    const raw = JSON.stringify({ token: { access_token: "a", expiry: "2026-11-25T10:00:00Z" } });
    expect(agyToken(raw)).toEqual({ access: "a", expiry: Date.parse("2026-11-25T10:00:00Z") });
    expect(agyToken("{}")).toBeNull();
    expect(agyToken("not json")).toBeNull();
    expect(decodeGoKeyring("go-keyring-base64:" + Buffer.from(raw).toString("base64"))).toBe(raw);
    expect(decodeGoKeyring("go-keyring-encoded:" + Buffer.from(raw).toString("hex"))).toBe(raw);
    expect(decodeGoKeyring(raw)).toBe(raw);
  });

  it("reads Grok credentials and credit periods", () => {
    expect(grokToken({ "https://accounts.x.ai/sign-in": { key: "k", auth_mode: "oauth" } })).toBe("k");
    expect(grokToken({ "https://accounts.x.ai/sign-in": { key: "k", auth_mode: "api_key" } })).toBeNull();
    expect(grokToken({})).toBeNull();
    const end = "2026-12-01T00:00:00Z";
    expect(grokWindows({ config: { creditUsagePercent: 12, currentPeriod: { type: "USAGE_PERIOD_TYPE_WEEKLY", start: "2026-11-24T00:00:00Z", end } } })).toEqual([
      { label: "week", used: 12, resetsAt: Date.parse(end) },
    ]);
    expect(grokWindows({ config: { currentPeriod: { type: "USAGE_PERIOD_TYPE_MONTHLY", start: "2026-11-01T00:00:00Z", end } } })).toEqual([
      { label: "month", used: 0, resetsAt: Date.parse(end) },
    ]);
  });

  it("reads Cursor plan usage", () => {
    const w = cursorWindows({
      billingCycleStart: "1763000000000",
      billingCycleEnd: "1765600000000",
      planUsage: { totalPercentUsed: 33.3, autoPercentUsed: 10, apiPercentUsed: 120 },
    });
    expect(w).toEqual([
      { label: "month", used: 33.3, resetsAt: 1765600000000 },
      { label: "month cursor models", used: 10, resetsAt: 1765600000000 },
      { label: "month other models", used: 100, resetsAt: 1765600000000 },
    ]);
  });

  it("reads OpenCode Go windows", () => {
    const w = opencodeWindows({ usage: { rolling: { percent: 4, resetsAt: "2026-11-25T12:00:00Z" }, weekly: { percent: 20 }, monthly: null } });
    expect(w).toEqual([
      { label: "5h", used: 4, resetsAt: Date.parse("2026-11-25T12:00:00Z") },
      { label: "week", used: 20, resetsAt: null },
    ]);
  });

  it("reads Mistral budgets", () => {
    const w = mistralWindows({
      vibe_budget: { usage_percentage: 27.97, initial_budget: 127.5, reset_at: "2026-12-01T00:00:00Z" },
      api_budget: { usage_percentage: 0, reset_at: "2026-12-01T00:00:00Z" },
      usage_percentage: 27.97,
    });
    expect(w).toEqual([
      { label: "month", used: 27.97, resetsAt: Date.parse("2026-12-01T00:00:00Z") },
      { label: "month API", used: 0, resetsAt: Date.parse("2026-12-01T00:00:00Z") },
    ]);
  });

  it("reads keys from a dotenv file", () => {
    expect(envValue("# x\nOTHER=1\nexport MISTRAL_API_KEY='abc'\n", "MISTRAL_API_KEY")).toBe("abc");
    expect(envValue("MISTRAL_API_KEY=\n", "MISTRAL_API_KEY")).toBeNull();
  });
});
