import { describe, expect, it } from "bun:test";
import { mkdtempSync, mkdirSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  agyUsage,
  batteryPower,
  claudeLiveWindows,
  claudeWindows,
  codexAppWindows,
  codexWindows,
  cursorWindows,
  envValue,
  grokToken,
  grokWindows,
  machine,
  mistralWindows,
  opencodeWindows,
  parseNvidia,
  psuPower,
  sharedCodexHome,
  spanLabel,
} from "../src/usage.ts";

function ms(value: string): number {
  return Date.parse(value);
}

describe("usage parsers", () => {
  it("adds Claude per-model weekly limits once", () => {
    const windows = claudeWindows({
      five_hour: { utilization: 10, resets_at: "2026-11-25T03:00:00Z" },
      seven_day: { utilization: 30, resets_at: "2026-11-30T00:00:00Z" },
      seven_day_opus: { utilization: 5, resets_at: null },
      limits: [
        { kind: "session", percent: 10, resets_at: "2026-11-25T03:00:00Z" },
        { kind: "weekly_scoped", percent: 7, resets_at: null, scope: { model: { id: "x", display_name: "Opus" } } },
        { kind: "weekly_scoped", percent: 42, resets_at: "2026-11-30T00:00:00Z", scope: { model: { id: "y", display_name: "Fable" } } },
      ],
    });
    expect(windows.map((window) => [window.label, window.used])).toEqual([
      ["5h", 10],
      ["week", 30],
      ["week opus", 5],
      ["week fable", 42],
    ]);
  });

  it("reads Codex windows and span labels", () => {
    expect(
      codexWindows({
        rate_limit: {
          primary_window: { used_percent: 12, limit_window_seconds: 18000, reset_at: 1765600000 },
          secondary_window: { used_percent: 40, limit_window_seconds: 604800, reset_at: null },
        },
      }),
    ).toEqual([
      { label: "5h", used: 12, resetsAt: 1_765_600_000_000 },
      { label: "week", used: 40, resetsAt: null },
    ]);
    expect([spanLabel(2 * 86400), spanLabel(30 * 86400), spanLabel(3600)]).toEqual(["2d", "month", "1h"]);
  });

  it("reads Antigravity usage from agy", () => {
    const line = JSON.stringify({
      status: "SUCCESS",
      command: {
        name: "usage",
        data: {
          groups: [
            {
              name: "Gemini Models",
              buckets: [
                { id: "gemini-weekly", name: "Weekly Limit Remaining", window: "weekly", remaining_fraction: 0.25, reset_time: "2026-12-03T07:19:08Z" },
                { id: "gemini-5h", name: "Five Hour Limit Remaining", window: "5h", disabled: true, remaining_fraction: 1 },
              ],
            },
            {
              name: "Claude and GPT models",
              buckets: [
                { id: "3p-weekly", name: "Weekly Limit Remaining", window: "weekly", remaining_fraction: 0, reset_time: "2026-12-03T13:48:41Z" },
                { id: "3p-5h", name: "Five Hour Limit Remaining", window: "5h", remaining_fraction: 1.5 },
              ],
            },
          ],
        },
      },
    });
    expect(agyUsage(line)).toEqual([
      { label: "week Gemini", used: 75, resetsAt: ms("2026-12-03T07:19:08Z") },
      { label: "week Claude & GPT", used: 100, resetsAt: ms("2026-12-03T13:48:41Z") },
      { label: "5h Claude & GPT", used: 0, resetsAt: null },
    ]);
    expect(() => agyUsage('{"conversation_id":"","status":"ERROR","response":"","error":"authentication failed or timed out"}')).toThrow(
      /start agy once/,
    );
  });

  it("reads Grok, Cursor, OpenCode and Mistral windows", () => {
    expect(grokToken({ "https://accounts.x.ai/sign-in": { key: "k", auth_mode: "oauth" } })).toBe("k");
    expect(grokToken({ "https://accounts.x.ai/sign-in": { key: "k", auth_mode: "api_key" } })).toBeNull();
    expect(
      grokWindows({
        config: {
          creditUsagePercent: 12,
          currentPeriod: { type: "USAGE_PERIOD_TYPE_WEEKLY", start: "2026-11-24T00:00:00Z", end: "2026-12-01T00:00:00Z" },
        },
      }),
    ).toEqual([{ label: "week", used: 12, resetsAt: ms("2026-12-01T00:00:00Z") }]);
    expect(
      grokWindows({
        config: { currentPeriod: { type: "USAGE_PERIOD_TYPE_MONTHLY", start: "2026-11-01T00:00:00Z", end: "2026-12-01T00:00:00Z" } },
      }),
    ).toEqual([{ label: "month", used: 0, resetsAt: ms("2026-12-01T00:00:00Z") }]);
    expect(
      cursorWindows({
        billingCycleEnd: "1765600000000",
        planUsage: { totalPercentUsed: 33.3, autoPercentUsed: 10, apiPercentUsed: 120 },
      }),
    ).toEqual([
      { label: "month", used: 33.3, resetsAt: 1_765_600_000_000 },
      { label: "month cursor models", used: 10, resetsAt: 1_765_600_000_000 },
      { label: "month other models", used: 100, resetsAt: 1_765_600_000_000 },
    ]);
    expect(
      opencodeWindows({
        usage: { rolling: { percent: 4, resetsAt: "2026-11-25T12:00:00Z" }, weekly: { percent: 20 }, monthly: null },
      }),
    ).toEqual([
      { label: "5h", used: 4, resetsAt: ms("2026-11-25T12:00:00Z") },
      { label: "week", used: 20, resetsAt: null },
    ]);
    expect(
      mistralWindows({
        vibe_budget: { usage_percentage: 27.97, reset_at: "2026-12-01T00:00:00Z" },
        api_budget: { usage_percentage: 0, reset_at: "2026-12-01T00:00:00Z" },
      }),
    ).toEqual([
      { label: "month", used: 27.97, resetsAt: ms("2026-12-01T00:00:00Z") },
      { label: "month API", used: 0, resetsAt: ms("2026-12-01T00:00:00Z") },
    ]);
  });

  it("reads dotenv keys and live CLI windows", () => {
    expect(envValue("# x\nOTHER=1\nexport MISTRAL_API_KEY='abc'\n", "MISTRAL_API_KEY")).toBe("abc");
    expect(envValue("MISTRAL_API_KEY=\n", "MISTRAL_API_KEY")).toBeNull();
    expect(claudeLiveWindows({ unifiedWindows: { five_hour: { utilization: 0.12, resetsAt: 123 }, seven_day: { utilization: 0 } } })).toEqual([
      { label: "5h", used: 12, resetsAt: 123000 },
      { label: "week", used: 0, resetsAt: null },
    ]);
    expect(
      codexAppWindows({
        rateLimitsByLimitId: { codex: { primary: { usedPercent: 12, windowDurationMins: 300, resetsAt: 123 }, secondary: { usedPercent: 0, windowDurationMins: 10080 } } },
      }),
    ).toEqual([
      { label: "5h", used: 12, resetsAt: 123000 },
      { label: "week", used: 0, resetsAt: null },
    ]);
  });

  it("parses GPU and power sensors", () => {
    const gpus = parseNvidia("NVIDIA GeForce RTX 3090, 10, 2116, 24576, 124.08\nNVIDIA GeForce RTX 3090, 0, 2, 24576, [N/A]\n");
    expect(gpus).toHaveLength(2);
    expect(gpus[0]?.power).toBe(124.08);
    expect(gpus[1]?.power).toBeNull();
    const root = mkdtempSync(join(tmpdir(), "saturn-power-"));
    mkdirSync(join(root, "hwmon9"));
    writeFileSync(join(root, "hwmon9", "power1_label"), "power +12v\n");
    writeFileSync(join(root, "hwmon9", "power1_input"), "218000000\n");
    writeFileSync(join(root, "hwmon9", "power2_label"), "power total\n");
    writeFileSync(join(root, "hwmon9", "power2_input"), "266000000\n");
    expect(psuPower(root)).toBe(266);
    mkdirSync(join(root, "BAT0"));
    writeFileSync(join(root, "BAT0", "type"), "Battery\n");
    writeFileSync(join(root, "BAT0", "status"), "Charging\n");
    writeFileSync(join(root, "BAT0", "power_now"), "9500000\n");
    expect(batteryPower(root)).toBeNull();
    writeFileSync(join(root, "BAT0", "status"), "Discharging\n");
    expect(batteryPower(root)).toBe(9.5);
    const stats = machine("box", 2, 5);
    expect(stats.name).toBe("box");
    expect(stats.agents).toBe(2);
    expect(stats.sessions).toBe(5);
  });

  it("detects a Codex shadow home from a linked sessions directory", () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-codex-home-"));
    const main = join(root, "main");
    const shadow = join(root, "shadow");
    mkdirSync(join(main, "sessions"), { recursive: true });
    mkdirSync(shadow, { recursive: true });
    symlinkSync(join(main, "sessions"), join(shadow, "sessions"));
    expect(sharedCodexHome(shadow)).toBe(main);
    expect(sharedCodexHome(main)).toBeNull();
  });
});
