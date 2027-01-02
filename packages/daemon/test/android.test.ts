import { afterEach, describe, expect, it } from "bun:test";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import { latestAndroid, readAndroid } from "../src/android.ts";
import {
  databasePath,
  openSaturnDatabase,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const CHUNK = 512 * 1024;
const homes: string[] = [];

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

function tempRoot(): string {
  const root = mkdtempSync(join(tmpdir(), "saturn-android-"));
  homes.push(root);
  return root;
}

describe("Android release files", () => {
  it("only reads bounded chunks of the current build", () => {
    const root = tempRoot();
    expect(latestAndroid(root)).toBeNull();
    const hash = "a".repeat(64);
    const release = { versionCode: 2, size: CHUNK + 3, sha256: hash };
    writeFileSync(join(root, "latest.json"), JSON.stringify(release));
    writeFileSync(join(root, `${hash}.apk`), Buffer.alloc(release.size, 1));
    expect(Buffer.from(readAndroid(root, hash, 0), "base64").length).toBe(CHUNK);
    expect(readAndroid(root, hash, CHUNK)).toBe("AQEB");
    expect(() => readAndroid(root, hash, release.size)).toThrow("invalid offset");
    expect(() => readAndroid(root, "../token", 0)).toThrow("release changed");
    writeFileSync(
      join(root, "latest.json"),
      JSON.stringify({ ...release, sha256: "b".repeat(64) }),
    );
    expect(() => readAndroid(root, hash, 0)).toThrow("release changed");
  });

  it("rejects an incomplete APK and an invalid manifest", () => {
    const root = tempRoot();
    const hash = "c".repeat(64);
    writeFileSync(
      join(root, "latest.json"),
      JSON.stringify({ versionCode: 3, size: 4, sha256: hash }),
    );
    writeFileSync(join(root, `${hash}.apk`), Buffer.from("ab"));
    expect(() => readAndroid(root, hash, 0)).toThrow("Incomplete Android release");
    writeFileSync(
      join(root, "latest.json"),
      JSON.stringify({ versionCode: 0, size: 4, sha256: hash }),
    );
    expect(() => latestAndroid(root)).toThrow("Invalid Android release");
  });
});

describe("Bun android RPCs", () => {
  it("serves android.latest and android.read from the daemon state dir", async () => {
    const home = tempRoot();
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "android-secret\n");
    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "android-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "android-secret",
      false,
    );
    try {
      await client.connect();
      expect(await client.call("android.latest", {})).toBeNull();
      const payload = Buffer.alloc(CHUNK + 9, 7);
      const sha256 = createHash("sha256").update(payload).digest("hex");
      const release = { versionCode: 4, sha256, size: payload.length };
      const android = join(paths.state, "android");
      mkdirSync(android, { recursive: true });
      writeFileSync(join(android, "latest.json"), JSON.stringify(release));
      writeFileSync(join(android, `${sha256}.apk`), payload);
      expect(await client.call("android.latest", {})).toEqual(release);
      const first = Buffer.from(
        await client.call("android.read", { sha256, offset: 0 }),
        "base64",
      );
      const rest = Buffer.from(
        await client.call("android.read", { sha256, offset: CHUNK }),
        "base64",
      );
      expect(first.length).toBe(CHUNK);
      expect(Buffer.concat([first, rest]).equals(payload)).toBe(true);
      await expect(
        client.call("android.read", { sha256, offset: payload.length }),
      ).rejects.toThrow("invalid offset");
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
