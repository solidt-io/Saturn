import { createEffect, createRoot, createSignal } from "solid-js";
import { type Appearance, type MonoFont, type ThemePreset, type UiFont, prefs, setPref } from "./prefs.ts";
import { toast } from "./state.ts";
import planetUrl from "./assets/horizon-planet-smooth.webp";

export type { Appearance, ThemePreset };
export type Scheme = "light" | "dark";

export { THEME_PRESETS, type ThemePresetMeta } from "./palettes.ts";

const UI_FONTS: Record<Exclude<UiFont, "custom">, string> = {
  "dm-sans": '"DM Sans", system-ui, -apple-system, "Segoe UI", sans-serif',
  system: 'system-ui, -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", sans-serif',
  inter: '"Inter", system-ui, -apple-system, "Segoe UI", sans-serif',
};

const MONO_FONTS: Record<MonoFont, string> = {
  "geist-mono": '"Geist Mono", "JetBrains Mono", "Fira Code", ui-monospace, "SFMono-Regular", monospace',
  jetbrains: '"JetBrains Mono", "Fira Code", ui-monospace, "DejaVu Sans Mono", monospace',
  system: 'ui-monospace, "SFMono-Regular", Menlo, Consolas, "Liberation Mono", monospace',
};

const media = window.matchMedia("(prefers-color-scheme: dark)");

const resolve = (a: Appearance): Scheme => (a === "system" ? (media.matches ? "dark" : "light") : a);

const appearance = (): Appearance => prefs().appearance;

const setAppearance = (a: Appearance): void => void setPref({ appearance: a }).catch((e: Error) => toast(e.message, "error"));

const setThemePreset = (preset: ThemePreset): void =>
  void setPref({ theme_preset: preset }).catch((e: Error) => toast(e.message, "error"));

const [rev, setRev] = createSignal(0);

/** Called when plugin styles or preset change, so colours read from CSS are read again. */
export const bumpTheme = (): void => void setRev((n) => n + 1);

const scheme = createRoot(() => {
  const [scheme, setScheme] = createSignal<Scheme>(resolve(appearance()));
  const [tick, setTick] = createSignal(0);
  media.addEventListener("change", () => setTick(tick() + 1));
  createEffect(() => {
    tick();
    const p = prefs();
    const s = resolve(p.appearance);
    const el = document.documentElement;
    el.dataset.theme = s;
    el.dataset.themePreset = p.theme_preset;
    el.dataset.pageFrame = p.page_frame;
    el.dataset.navPosition = p.nav_position;
    el.dataset.dither = p.dithering ? "on" : "off";
    el.dataset.stepMarks = p.step_marks;
    const custom = p.ui_font_custom.trim().replace(/["'\\;]/g, "");
    const sans = p.ui_font === "custom" && custom ? `"${custom}", ${UI_FONTS.system}` : UI_FONTS[p.ui_font === "custom" ? "dm-sans" : p.ui_font];
    el.style.setProperty("--sans", sans);
    el.style.setProperty("--mono", MONO_FONTS[p.mono_font]);
    el.style.setProperty("--planet-bg", `url("${planetUrl}")`);
    setScheme(s);
    bumpTheme();
  });
  return scheme;
});

export { appearance, setAppearance, setThemePreset, scheme };

const DARK = {
  background: "#0C0D0F",
  foreground: "#F0F0F1",
  cursor: "#E1E2E4",
  cursorAccent: "#0C0D0F",
  selectionBackground: "#E1E2E433",
  black: "#27282A",
  red: "#E5726B",
  green: "#63DEB0",
  yellow: "#E8C46A",
  blue: "#86B9FF",
  magenta: "#C49BFF",
  cyan: "#70D7FF",
  white: "#D4D5D8",
  brightBlack: "#85878B",
  brightRed: "#F08A83",
  brightGreen: "#6DE58A",
  brightYellow: "#F5D686",
  brightBlue: "#9EC8FF",
  brightMagenta: "#D8BCFF",
  brightCyan: "#9AE4FF",
  brightWhite: "#FAFAFB",
};

const LIGHT = {
  background: "#FAFAFB",
  foreground: "#1B1C1F",
  cursor: "#1D1E21",
  cursorAccent: "#FAFAFB",
  selectionBackground: "#1D1E2122",
  black: "#1B1C1F",
  red: "#CF4038",
  green: "#248A3D",
  yellow: "#B07A10",
  blue: "#2266CC",
  magenta: "#7B4BBF",
  cyan: "#0071A4",
  white: "#88898D",
  brightBlack: "#66686D",
  brightRed: "#E0524A",
  brightGreen: "#28B446",
  brightYellow: "#C77C02",
  brightBlue: "#367EE8",
  brightMagenta: "#9462DB",
  brightCyan: "#0A84C2",
  brightWhite: "#C4C5C8",
};

const cssName = (k: string) => (k === "background" ? "--term" : `--term-${k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`)}`);

/** The terminal's colours: active scheme/preset, with any --term-* a theme sets on top. */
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
