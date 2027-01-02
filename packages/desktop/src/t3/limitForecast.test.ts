import { describe, expect, test } from "bun:test";
import { evenPaceUsedPercent, forecastLimits } from "./limitForecast.ts";

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

describe("limitForecast", () => {
  test("computes even pace marker halfway through a weekly window", () => {
    const now = 1_700_000_000_000;
    const resetsAt = now + 3.5 * DAY;
    const pace = evenPaceUsedPercent("week", resetsAt, now);
    expect(pace).not.toBeNull();
    expect(Math.round(pace!)).toBe(50);
  });

  test("forecasts when a limit runs out before reset under heavy burn", () => {
    const now = 1_700_000_000_000;
    const forecast = forecastLimits({
      accounts: [
        {
          key: "claude:week",
          now: { at: now, remaining: 40, resetsAt: now + 5 * DAY },
          periodMs: 7 * DAY,
          samples: [
            { at: now - 12 * HOUR, remaining: 100, resetsAt: now + 5 * DAY },
            { at: now - 6 * HOUR, remaining: 70, resetsAt: now + 5 * DAY },
          ],
        },
      ],
      usage: [],
      now,
      since: now - 24 * HOUR,
      until: now + 5 * DAY,
      burnHours: 12,
    });
    expect(forecast.burnPerHour).toBeCloseTo(5, 1);
    expect(forecast.emptyAt).not.toBeNull();
    expect(forecast.emptyAt!).toBeGreaterThan(now);
    expect(forecast.emptyAt!).toBeLessThan(now + 5 * DAY);
  });
});
