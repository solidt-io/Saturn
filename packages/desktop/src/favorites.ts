import { createSignal } from "solid-js";
import type { AgentDef } from "@saturn/protocol";
import { modelPickerModelKey } from "./t3/modelPickerKeys.ts";

const KEY = "saturn.favoriteModels";

function read(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(KEY) ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

const [stars, setStars] = createSignal(read());

export function isFavorite(agent: string, model: string): boolean {
  return stars().has(modelPickerModelKey(agent, model));
}

export function toggleFavorite(agent: string, model: string): void {
  const id = modelPickerModelKey(agent, model);
  const next = new Set(stars());
  if (!next.delete(id)) next.add(id);
  setStars(next);
  try {
    localStorage.setItem(KEY, JSON.stringify([...next]));
  } catch {}
}

/** The model an agent starts with when none is chosen: the first starred one, else the first listed. */
export function defaultModel(agent: Pick<AgentDef, "name" | "models"> | undefined): string {
  if (!agent) return "";
  return agent.models.find((m) => isFavorite(agent.name, m)) ?? agent.models[0] ?? "";
}
