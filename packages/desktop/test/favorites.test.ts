import { expect, it } from "bun:test";
import { defaultModel, toggleFavorite } from "../src/favorites.ts";

it("starts an agent with its starred model", () => {
  const agy = { name: "antigravity", models: ["gemini-4-neon", "gemini-4-carbon"] };
  expect(defaultModel(agy)).toBe("gemini-4-neon");
  toggleFavorite("antigravity", "gemini-4-carbon");
  expect(defaultModel(agy)).toBe("gemini-4-carbon");
  expect(defaultModel({ ...agy, name: "agy-work" })).toBe("gemini-4-neon");
  toggleFavorite("antigravity", "gemini-4-carbon");
  expect(defaultModel(agy)).toBe("gemini-4-neon");
  expect(defaultModel({ name: "pi", models: [] })).toBe("");
  expect(defaultModel(undefined)).toBe("");
});
