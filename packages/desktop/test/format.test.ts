import { describe, expect, it } from "bun:test";
import { ago, agoText, duration, shortPath, marked, slugify, until } from "../src/format.ts";

describe("format", () => {
  const now = 1_800_000_000_000;

  it("shows relative times", () => {
    expect(ago(now - 10_000, now)).toBe("now");
    expect(agoText(now - 10_000, now)).toBe("just now");
    expect(agoText(now - 5 * 60_000, now)).toBe("5m ago");
    expect(ago(now - 3 * 3600_000, now)).toBe("3h");
    expect(until(now + 90 * 60_000, now)).toBe("1h 30m");
    expect(until(now + 26 * 3600_000, now)).toBe("1d 2h");
  });

  it("slugifies issue titles for branch names", () => {
    expect(slugify("Crash on Ærø: café løb!")).toBe("crash-on-r-cafe-l-b");
    expect(slugify("Fix the very long title that goes on and on", 20)).toBe("fix-the-very-long-ti");
    expect(slugify("Fix a  b-", 6)).toBe("fix-a");
  });

  it("formats durations", () => {
    expect(duration(99)).toBe("99ms");
    expect(duration(1500)).toBe("1.5s");
    expect(duration(125_000)).toBe("2m 5s");
  });

  it("shortens home only on a path boundary", () => {
    expect(shortPath("/home/m/dev/x", "/home/m")).toBe("~/dev/x");
    expect(shortPath("/home/m", "/home/m")).toBe("~");
    expect(shortPath("/home/m2/x", "/home/m")).toBe("/home/m2/x");
  });
});

describe("marked", () => {
  it("splits a search snippet into plain and highlighted parts", () => {
    expect(marked("…fix the \u0001rate\u0002 \u0001limit\u0002er…")).toEqual([
      { text: "…fix the ", hit: false },
      { text: "rate", hit: true },
      { text: " ", hit: false },
      { text: "limit", hit: true },
      { text: "er…", hit: false },
    ]);
    expect(marked("plain")).toEqual([{ text: "plain", hit: false }]);
  });
});
