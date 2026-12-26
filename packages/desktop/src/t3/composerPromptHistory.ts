// Adapted from T3 Code composerPromptHistory.ts, MIT. See LICENSE-T3.
import type { ChatItem } from "@saturn/protocol";

const planInstruction="Plan only. Inspect without editing files or running commands. Ask for clarification if needed. Return a proposed Markdown plan with a title, implementation steps and tests. Wait for explicit approval before implementing.\n\n";
export function visiblePrompt(text:string) {
  return text.startsWith(planInstruction)?text.slice(planInstruction.length):text;
}

interface ComposerPromptHistoryEntry {
  readonly id: string;
  readonly prompt: string;
}

export interface ComposerPromptHistoryPosition {
  readonly entryId: string;
  readonly recalled: string;
}

function findActive(
  entries: ReadonlyArray<ComposerPromptHistoryEntry>,
  position: ComposerPromptHistoryPosition,
): number {
  const byId = entries.findIndex((entry) => entry.id === position.entryId);
  if (byId >= 0) return byId;
  return entries.findLastIndex((entry) => entry.prompt === position.recalled);
}

interface ComposerPromptHistoryStep {
  readonly position: ComposerPromptHistoryPosition | null;
  readonly prompt: string;
}

export function buildComposerPromptHistoryEntries(
  messages: ReadonlyArray<ChatItem>,
): ComposerPromptHistoryEntry[] {
  const entries: ComposerPromptHistoryEntry[] = [];
  for (const message of messages) {
    if (message.kind !== "user") continue;
    const prompt = visiblePrompt(message.text);
    if (prompt.length === 0) continue;
    const entry = { id: message.id, prompt };
    const previous = entries[entries.length - 1];
    if (previous && previous.prompt === prompt) {
      entries[entries.length - 1] = entry;
      continue;
    }
    entries.push(entry);
  }
  return entries;
}

function recall(entry: ComposerPromptHistoryEntry): ComposerPromptHistoryStep {
  return {
    position: { entryId: entry.id, recalled: entry.prompt },
    prompt: entry.prompt,
  };
}

export function stepComposerPromptHistory(input: {
  readonly direction: "backward" | "forward";
  readonly entries: ReadonlyArray<ComposerPromptHistoryEntry>;
  readonly position: ComposerPromptHistoryPosition | null;
  readonly currentPrompt: string;
}): ComposerPromptHistoryStep | null {
  const { entries, position, currentPrompt } = input;
  const activeIndex =
    position && position.recalled === currentPrompt ? findActive(entries, position) : -1;

  if (input.direction === "backward") {
    if (activeIndex < 0 && currentPrompt.length > 0) return null;
    const entry = entries[activeIndex < 0 ? entries.length - 1 : activeIndex - 1];
    if (!entry) return null;
    return recall(entry);
  }

  if (activeIndex < 0) return null;
  const entry = entries[activeIndex + 1];
  if (!entry) return { position: null, prompt: "" };
  return recall(entry);
}
