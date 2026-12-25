import { expect, test } from "bun:test";
import { join } from "node:path";

test("Android checks a selected direct pairing and only offers verified upgrades", async () => {
  const child = Bun.spawn([process.execPath, join(import.meta.dirname, "../packages/mobile/testUpdates.mjs")], {
    stdout: "inherit", stderr: "inherit",
  });
  expect(await child.exited).toBe(0);
});
