import { createSignal } from "solid-js";

const KEY = "saturn.machineIcons";

function load(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "{}") as Record<string, string>;
  } catch {
    return {};
  }
}

const [icons, setIcons] = createSignal<Record<string, string>>(load());

export const machineIcon = (name: string | undefined): string => (name && icons()[name]) || "🖥️";

export function setMachineIcon(name: string, icon: string): void {
  const next = { ...icons(), [name]: icon };
  setIcons(next);
  try {
    localStorage.setItem(KEY, JSON.stringify(next));
  } catch {}
}
