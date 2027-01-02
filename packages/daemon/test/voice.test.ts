import { describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import { saturnPaths } from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";
import { encodePcm16kMonoWav } from "../src/runtime.ts";

describe("voice.transcribe", () => {
  it("encodes 16 kHz mono s16le PCM as a valid WAV buffer", () => {
    const pcm = Buffer.alloc(32000);
    const wav = encodePcm16kMonoWav(pcm);
    expect(wav.length).toBe(44 + pcm.length);
    expect(wav.subarray(0, 4).toString("ascii")).toBe("RIFF");
    expect(wav.readUInt32LE(4)).toBe(36 + pcm.length);
    expect(wav.subarray(8, 12).toString("ascii")).toBe("WAVE");
    expect(wav.subarray(12, 16).toString("ascii")).toBe("fmt ");
    expect(wav.readUInt32LE(16)).toBe(16);
    expect(wav.readUInt16LE(20)).toBe(1);
    expect(wav.readUInt16LE(22)).toBe(1);
    expect(wav.readUInt32LE(24)).toBe(16000);
    expect(wav.readUInt32LE(28)).toBe(32000);
    expect(wav.readUInt16LE(32)).toBe(2);
    expect(wav.readUInt16LE(34)).toBe(16);
    expect(wav.subarray(36, 40).toString("ascii")).toBe("data");
    expect(wav.readUInt32LE(40)).toBe(pcm.length);
  });

  it("transcribes raw 16 kHz PCM without requiring ffmpeg", async () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-voice-test-"));
    const home = join(root, "home");
    const bin = join(root, "bin");
    const prevPath = process.env.PATH;
    const prevModel = process.env.SATURN_WHISPER_MODEL;
    try {
      mkdirSync(bin, { recursive: true });
      writeFileSync(
        join(bin, "whisper-cli"),
        '#!/bin/sh\ntest "$1" = "--no-timestamps" && test -s "$7" && { test "$5" = "da" && echo dansk && exit 0; true; } && echo "denne knap"\n',
        { mode: 0o755 },
      );
      process.env.PATH = `${bin}:/usr/bin:/bin`;
      const model = join(root, "test-model.bin");
      writeFileSync(model, "fixture");
      process.env.SATURN_WHISPER_MODEL = model;

      const paths = saturnPaths(home);
      mkdirSync(paths.state, { recursive: true });
      const daemon = startDesignServer({ hostname: "127.0.0.1", port: 0, token: "voice-test", paths });
      const client = new SaturnClient(`ws://127.0.0.1:${daemon.server.port}`, "voice-test", false);
      try {
        await client.connect();
        const data = Buffer.alloc(32000).toString("base64");
        expect(await client.call("voice.transcribe", { data })).toBe("denne knap");
        expect(await client.call("voice.transcribe", { data, language: "da" })).toBe("dansk");
      } finally {
        client.close();
        daemon.close();
      }
    } finally {
      process.env.PATH = prevPath;
      if (prevModel === undefined) delete process.env.SATURN_WHISPER_MODEL;
      else process.env.SATURN_WHISPER_MODEL = prevModel;
      rmSync(root, { recursive: true, force: true });
    }
  });
});
