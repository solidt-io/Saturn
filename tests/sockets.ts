import { beforeAll, afterAll } from "bun:test";

// Bursts of concurrent chat events can make Bun 1.4's built-in client close
// with code 1002. The alias loads the npm ws implementation instead of Bun's
// built-in "ws" shim. Keep the override scoped to each integration suite.
export function useTestSockets() {
  let original: typeof WebSocket;
  beforeAll(() => {
    original = globalThis.WebSocket;
    const Socket = require("test-websocket");
    // Match browser event delivery with a microtask checkpoint between frames.
    globalThis.WebSocket = class extends Socket {
      constructor(url: string) {
        super(url, { allowSynchronousEvents: false });
      }
    } as unknown as typeof WebSocket;
  });
  afterAll(() => {
    globalThis.WebSocket = original;
  });
}
