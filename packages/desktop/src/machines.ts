import { createSignal } from "solid-js";
import { prefs, setPref } from "./prefs.ts";
import { toast } from "./state.ts";

const [defaults, setDefaults] = createSignal<Record<string, string>>({});

export const ICONS = ["🖥️", "💻", "🗄️", "🛰️", "☁️", "🏠", "🐧", "🍎", "🦀", "🚀", "🧪", "🔥", "🌙", "🪐", "⚡", "🐳"];

export const machineIcon = (name: string | undefined): string => (name && (prefs().machine_icons[name] || defaults()[name])) || "🖥️";

/** The icon from `[machines.<name>]` in config.toml, used until one is picked in the app. */
export function setDefaultIcon(name: string, icon: string): void {
  setDefaults((d) => ({ ...d, [name]: icon }));
}

export function setMachineIcon(name: string, icon: string): void {
  const next = { ...prefs().machine_icons };
  if (icon) next[name] = icon;
  else delete next[name];
  void setPref({ machine_icons: next }).catch((e: Error) => toast(e.message, "error"));
}
