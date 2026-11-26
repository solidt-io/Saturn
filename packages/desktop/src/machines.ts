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
const [defaults, setDefaults] = createSignal<Record<string, string>>({});

export const ICONS = ["🖥️", "💻", "🗄️", "🛰️", "☁️", "🏠", "🐧", "🍎", "🦀", "🚀", "🧪", "🔥", "🌙", "🪐", "⚡", "🐳"];

export const machineIcon = (name: string | undefined): string => (name && (icons()[name] || defaults()[name])) || "🖥️";

/** The icon from `[machines.<name>]` in config.toml, used until one is picked in the app. */
export function setDefaultIcon(name: string, icon: string): void {
  setDefaults((d) => ({ ...d, [name]: icon }));
}

export function setMachineIcon(name: string, icon: string): void {
  const next = { ...icons() };
  if (icon) next[name] = icon;
  else delete next[name];
  setIcons(next);
  try {
    localStorage.setItem(KEY, JSON.stringify(next));
  } catch {}
}
