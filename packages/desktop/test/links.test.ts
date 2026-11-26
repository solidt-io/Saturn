import { describe, expect, it } from "bun:test";
import { addressOf, isLocal } from "../src/links.ts";

describe("links", () => {
  it("knows local addresses from the rest", () => {
    for (const u of [
      "http://localhost:5173/",
      "http://app.localhost",
      "http://127.0.0.1:8080",
      "http://[::1]:3000",
      "http://192.168.1.20",
      "http://10.0.0.5",
      "http://172.20.1.1",
      "http://pi.local",
    ])
      expect(isLocal(u)).toBe(true);
    for (const u of ["https://example.com", "http://172.32.0.1", "https://localhost.example.com", "not a url"]) expect(isLocal(u)).toBe(false);
  });

  it("turns what you type into an address or a search", () => {
    expect(addressOf("localhost:3000/x", "duckduckgo")).toBe("http://localhost:3000/x");
    expect(addressOf("192.168.1.2:8000", "duckduckgo")).toBe("http://192.168.1.2:8000");
    expect(addressOf("example.com/docs", "duckduckgo")).toBe("https://example.com/docs");
    expect(addressOf("  https://a.b/c  ", "google")).toBe("https://a.b/c");
    expect(addressOf("solid js stores", "duckduckgo")).toBe("https://duckduckgo.com/?q=solid%20js%20stores");
    expect(addressOf("rust", "kagi")).toBe("https://kagi.com/search?q=rust");
  });
});
