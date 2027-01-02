import { describe, expect, it } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  attachFile,
  clearTmp,
  frameTimes,
  listSnapshots,
  readSnapshotImage,
  removeSnapshot,
  stageSnapshot,
  sweepTmp,
  tmpDir,
  writeSnapshot,
} from "../src/snapshots.ts";

describe("recording frames", () => {
  it("covers the recording with more frames for longer demos", () => {
    expect(frameTimes(4, [])).toEqual([1, 3]);
    expect(frameTimes(60, [])).toHaveLength(20);
    expect(frameTimes(300, [])).toHaveLength(36);
    const hour = frameTimes(3600, [1000, 1590000, 3599000]);
    expect(hour).toHaveLength(60);
    expect(hour).toContain(1.2);
    expect(hour).toContain(1590.2);
    expect(hour).toContain(3599.2);
    expect(hour).toEqual([...hour].sort((a, b) => a - b));
  });

  it("spreads dense drawings across the full timeline and ignores invalid timestamps", () => {
    const times = frameTimes(900, [NaN, -5, Infinity, ...Array.from({ length: 90 }, (_, i) => i * 10000)]);
    expect(times.length).toBe(60);
    expect(times[0]).toBe(0.2);
    expect(times).toContain(890.2);
    expect(new Set(times).size).toBe(times.length);
  });
});

describe("snapshots leftovers", () => {
  it("attaches files without clobbering", () => {
    const state = mkdtempSync(join(tmpdir(), "saturn-snap-"));
    try {
      const a = attachFile(state, "s1", "notes.txt", Buffer.from("a"));
      const b = attachFile(state, "s1", "../notes.txt", Buffer.from("b"));
      expect(a.endsWith("tmp/s1/files/notes.txt")).toBe(true);
      expect(b.endsWith("tmp/s1/files/notes-2.txt")).toBe(true);
      expect(readFileSync(b, "utf8")).toBe("b");
      expect(attachFile(state, "s1", ".env", Buffer.from("x")).endsWith("files/env")).toBe(true);
      expect(attachFile(state, "s1", "a/b:c?.md", Buffer.from("x")).endsWith("files/b_c_.md")).toBe(true);
      expect(() => attachFile(state, "..", "x", Buffer.from("x"))).toThrow();
    } finally {
      rmSync(state, { recursive: true, force: true });
    }
  });

  it("keeps an interrupted video invisible and lets a retry replace partial bytes", () => {
    const state = mkdtempSync(join(tmpdir(), "saturn-snap-"));
    try {
      stageSnapshot(state, "s1", "rec.mp4", Buffer.from("old"), 0, false);
      expect(listSnapshots(state, "s1")).toEqual([]);
      expect(() => stageSnapshot(state, "s1", "rec.mp4", Buffer.from("x"), 2, true)).toThrow();
      stageSnapshot(state, "s1", "rec.mp4", Buffer.from("ab"), 0, false);
      const file = stageSnapshot(state, "s1", "rec.mp4", Buffer.from("cd"), 2, true);
      expect(readFileSync(file.path, "utf8")).toBe("abcd");
      expect(listSnapshots(state, "s1")).toHaveLength(1);
    } finally {
      rmSync(state, { recursive: true, force: true });
    }
  });

  it("writes, appends, lists and clears", () => {
    const state = mkdtempSync(join(tmpdir(), "saturn-snap-"));
    try {
      writeSnapshot(state, "s1", "shot-1.png", Buffer.from("png"), false);
      writeSnapshot(state, "s1", "rec-1.mp4", Buffer.from("ab"), false);
      const video = writeSnapshot(state, "s1", "rec-1.mp4", Buffer.from("cd"), true);
      expect(video.size).toBe(4);
      expect(video.kind).toBe("video");
      expect(video.path.endsWith("tmp/s1/snapshots/rec-1.mp4")).toBe(true);
      expect(listSnapshots(state, "s1")).toHaveLength(2);
      expect(readSnapshotImage(state, "s1", "shot-1.png").toString()).toBe("png");
      expect(() => readSnapshotImage(state, "s1", "rec-1.mp4")).toThrow();
      removeSnapshot(state, "s1", "shot-1.png");
      expect(listSnapshots(state, "s1")).toHaveLength(1);
      clearTmp(state, "s1");
      expect(listSnapshots(state, "s1")).toEqual([]);
    } finally {
      rmSync(state, { recursive: true, force: true });
    }
  });

  it("refuses names that leave the folder", () => {
    const state = mkdtempSync(join(tmpdir(), "saturn-snap-"));
    try {
      for (const bad of ["../x.png", ".x.png", "a/b.png", "x.sh", "x"]) {
        expect(() => writeSnapshot(state, "s1", bad, Buffer.alloc(0), false)).toThrow();
      }
      expect(() => writeSnapshot(state, "../s", "x.png", Buffer.alloc(0), false)).toThrow();
      expect(() => tmpDir(state, "..")).toThrow();
    } finally {
      rmSync(state, { recursive: true, force: true });
    }
  });

  it("sweeps folders of gone sessions", () => {
    const state = mkdtempSync(join(tmpdir(), "saturn-snap-"));
    try {
      writeSnapshot(state, "live", "a.png", Buffer.alloc(0), false);
      writeSnapshot(state, "gone", "a.png", Buffer.alloc(0), false);
      sweepTmp(state, (id) => id === "live");
      expect(listSnapshots(state, "live")).toHaveLength(1);
      expect(listSnapshots(state, "gone")).toEqual([]);
    } finally {
      rmSync(state, { recursive: true, force: true });
    }
  });
});
