import { expect, test } from "bun:test";
import { join } from "node:path";

test("iOS notifications use only the paired Hub and resolve taps after reconnection", async () => {
  const apple = Bun.spawn([process.execPath, join(import.meta.dirname, "../packages/mobile/testApple.mjs")], {
    stdout: "inherit",
    stderr: "inherit",
  });
  expect(await apple.exited).toBe(0);
});
