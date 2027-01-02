import { createSignal } from "solid-js";
import type { Bot } from "@saturn/protocol";

export type Pin = { host: string; id: string; name: string };
const key = "saturn.sidebar.bots";
function read(): Pin[] {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "[]");
    return saved.filter((v: Pin) => v && [v.host, v.id, v.name].every((x) => typeof x === "string"));
  } catch {
    return [];
  }
}
export const [pins, setPins] = createSignal(read());
export const [selectedBot, selectBot] = createSignal<Pin & {edit?:boolean}>();
export const [pinRevision, refreshPins] = createSignal(0);
export const pinned = (host: string, id: string) => pins().some((p) => p.host === host && p.id === id);
export function pinBot(host: string, bot: Pick<Bot, "id" | "name">, pin: boolean) {
  const next = pins().filter((p) => p.host !== host || p.id !== bot.id);
  if (pin) next.push({ host, id: bot.id, name: bot.name });
  setPins(next);
  try {
    localStorage.setItem(key, JSON.stringify(next));
  } catch {}
}
