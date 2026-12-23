// Run explicitly after scripts/android-release.sh. Only publishes to a temporary daemon.
import { mkdtempSync, rmSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createHash } from "node:crypto";
import assert from "node:assert/strict";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken, spawnDaemon } from "./saturnd.ts";
const home = mkdtempSync(join(tmpdir(), "saturn-android-"));
process.env.SATURN_HOME = home;
const d = await spawnDaemon();
const c = new SaturnClient("ws://127.0.0.1:" + d.port, readToken(home), false);
try {
  await c.connect();
  assert.equal(await c.call("android.latest", {}), null);
  const publish = () => Bun.spawnSync(["python3", "scripts/publish-android.py"], { env: { ...process.env, SATURN_HOME: home } });
  assert.equal(publish().exitCode, 0);
  assert.notEqual(publish().exitCode, 0);
  const release = await c.call("android.latest", {});
  assert.deepEqual(release, JSON.parse(readFileSync("target/android-release/latest.json", "utf8")));
  const hash = createHash("sha256");
  let offset = 0,
    chunks = 0;
  while (offset < release.size) {
    const piece = Buffer.from(await c.call("android.read", { sha256: release.sha256, offset }), "base64");
    assert.ok(piece.length > 0 && piece.length <= 524288);
    hash.update(piece);
    offset += piece.length;
    chunks++;
  }
  assert.equal(offset, release.size);
  assert.equal(hash.digest("hex"), release.sha256);
  console.log("Verified signed Android release", release.versionCode, offset, "bytes in", chunks, "chunks");
} finally {
  c.close();
  await d.close();
  rmSync(home, { recursive: true, force: true });
}
