import { expect, test } from "bun:test";
import { peakDb } from "../src/recording.ts";
import { visiblePrompt } from "../src/t3/composerPromptHistory.ts";

test("the microphone meter measures absolute PCM peak in dBFS", () => {
  expect(peakDb(new Int16Array(100))).toBe(-96);
  expect(peakDb(Int16Array.of(0, -16384, 450))).toBe(-6);
  expect(peakDb(Int16Array.of(-32768))).toBe(0);
});

test("only the generated skills prefix is hidden in echoed prompts", () => {
  const title = "Saturn skills available for this turn. Read the corresponding SKILL.md when requested or relevant:";
  const prefix = title + '\n["test","/test/SKILL.md"]\nRequested ["more","/more/SKILL.md"]\n\n';
  expect(visiblePrompt(prefix + "hello\n\nworld")).toBe("hello\n\nworld");
  expect(visiblePrompt("example: " + prefix)).toBe("example: " + prefix);
  expect(visiblePrompt(title + "\nnotes\n\nhello")).toBe(title + "\nnotes\n\nhello");
});
