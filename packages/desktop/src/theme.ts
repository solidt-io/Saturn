import { createEffect, createRoot, createSignal } from "solid-js";
import { type Appearance, prefs, setPref } from "./prefs.ts";
import { toast } from "./state.ts";

export type { Appearance };
export type Scheme = "light" | "dark";

const media = window.matchMedia("(prefers-color-scheme: dark)");

const resolve = (a: Appearance): Scheme => (a === "system" ? (media.matches ? "dark" : "light") : a);

const appearance = (): Appearance => prefs().appearance;

const setAppearance = (a: Appearance): void => void setPref({ appearance: a }).catch((e: Error) => toast(e.message, "error"));

const scheme = createRoot(() => {
  const [scheme, setScheme] = createSignal<Scheme>(resolve(appearance()));
  const [tick, setTick] = createSignal(0);
  media.addEventListener("change", () => setTick(tick() + 1));
  createEffect(() => {
    tick();
    const s = resolve(appearance());
    document.documentElement.dataset.theme = s;
    setScheme(s);
  });
  return scheme;
});

export { appearance, setAppearance, scheme };

const DARK = {
  background: "#161618",
  foreground: "#F5F5F7",
  cursor: "#0A84FF",
  cursorAccent: "#161618",
  selectionBackground: "#0A84FF55",
  black: "#2C2C2F",
  red: "#FF6961",
  green: "#32D74B",
  yellow: "#FFD60A",
  blue: "#409CFF",
  magenta: "#DA8FFF",
  cyan: "#70D7FF",
  white: "#D1D1D6",
  brightBlack: "#6E6E73",
  brightRed: "#FF8A84",
  brightGreen: "#6DE58A",
  brightYellow: "#FFE45C",
  brightBlue: "#7ABAFF",
  brightMagenta: "#E5B0FF",
  brightCyan: "#9AE4FF",
  brightWhite: "#F5F5F7",
};

const LIGHT = {
  background: "#FDFDFD",
  foreground: "#1D1D1F",
  cursor: "#007AFF",
  cursorAccent: "#FDFDFD",
  selectionBackground: "#007AFF33",
  black: "#1D1D1F",
  red: "#D70015",
  green: "#248A3D",
  yellow: "#A05A00",
  blue: "#0040DD",
  magenta: "#8944AB",
  cyan: "#0071A4",
  white: "#8E8E93",
  brightBlack: "#636366",
  brightRed: "#FF3B30",
  brightGreen: "#28B446",
  brightYellow: "#C77C02",
  brightBlue: "#007AFF",
  brightMagenta: "#AF52DE",
  brightCyan: "#0A84C2",
  brightWhite: "#AEAEB2",
};

const [rev, setRev] = createSignal(0);

/** Called when plugin styles change, so colours read from CSS are read again. */
export const bumpTheme = (): void => void setRev((n) => n + 1);

const cssName = (k: string) => (k === "background" ? "--term" : `--term-${k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`)}`);

/** The terminal's colours: Saturn's own for the scheme, with any --term-* a theme sets on top (--term-red, --term-bright-blue, …). */
export const termTheme = (): typeof DARK => {
  rev();
  const out = { ...(scheme() === "dark" ? DARK : LIGHT) };
  const cs = getComputedStyle(document.documentElement);
  for (const k of Object.keys(out) as (keyof typeof DARK)[]) {
    const v = cs.getPropertyValue(cssName(k)).trim();
    if (v) out[k] = v;
  }
  return out;
};
