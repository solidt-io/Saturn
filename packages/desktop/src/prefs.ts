import { themePreset, type ThemePreset } from "./palettes.ts";
import { batch, createSignal } from "solid-js";
import type { AppConfig, SessionView, SyncPart } from "@saturn/protocol";

export type Appearance = "system" | "light" | "dark";
export type { ThemePreset };
export type PageFrame = "inset" | "flat";
export type NavPosition = "bottom" | "rail";
export type UiFont = "dm-sans" | "system" | "inter" | "custom";
export type MonoFont = "geist-mono" | "jetbrains" | "system";
export type StepMarks = "squares" | "icons";
export type SendKey = "enter" | "mod-enter";
export type WhileBusy = "queue" | "steer";
export type Fold = "collapsed" | "expanded" | "hidden";
export type Cards = "shown" | "hidden";
export type ChatWidth = "narrow" | "comfortable" | "wide" | "full";
export type NewSession = "last" | "fixed";
export type SnapAfter = "attach" | "keep";
export type PenWidth = "thin" | "medium" | "thick";
export type LinkTarget = "local" | "all" | "system";
export type SearchEngine = "duckduckgo" | "google" | "kagi" | "startpage";
export type SidebarOrder = "project" | "status";

/** The app's settings with their defaults. They live under [app] in this machine's config.toml, so they follow the
 * config file and Environments can copy them to other machines. A setting equal to its default is left out of the file. */
export const DEFAULTS = {
  appearance: "dark" as Appearance,
  theme_preset: "saturn-mono" as ThemePreset,
  page_frame: "inset" as PageFrame,
  nav_position: "bottom" as NavPosition,
  ui_font: "dm-sans" as UiFont,
  ui_font_custom: "",
  mono_font: "geist-mono" as MonoFont,
  dithering: false,
  step_marks: "squares" as StepMarks,
  one_answer: true,
  machine_icons: {} as Record<string, string>,
  send_key: "enter" as SendKey,
  while_busy: "queue" as WhileBusy,
  tool_calls: "collapsed" as Fold,
  reasoning: "collapsed" as Fold,
  agent_cards: "shown" as Cards,
  chat_width: "comfortable" as ChatWidth,
  new_session: "last" as NewSession,
  default_agent: "",
  default_model: "",
  default_view: "chat" as SessionView,
  confirm_archive: true,
  sidebar_order: "status" as SidebarOrder,
  sidebar_pin_active: true,
  sidebar_github: false,
  sidebar_collapsed: false,
  sound_input: false,
  sound_done: false,
  sync_parts: ["app", "keys", "plugins"] as SyncPart[],
  sync_to: [] as string[],
  sync_auto: false,
  snap_after: "attach" as SnapAfter,
  snap_delay: 0,
  snap_fps: 30,
  speech_language: "auto" as "auto" | "da" | "en",
  voice_host: "",
  snap_limit: 5,
  snap_pen: "medium" as PenWidth,
  snap_color: "#ff3b30",
  browser_links: "local" as LinkTarget,
  browser_home: "",
  browser_search: "duckduckgo" as SearchEngine,
  browser_zoom: 100,
  device_sdk: "",
};

export type Prefs = typeof DEFAULTS;

const ONE_OF: { [K in keyof Prefs]?: readonly string[] } = {
  appearance: ["system", "light", "dark"],
  page_frame: ["inset", "flat"],
  nav_position: ["bottom", "rail"],
  ui_font: ["dm-sans", "system", "inter", "custom"],
  mono_font: ["geist-mono", "jetbrains", "system"],
  step_marks: ["squares", "icons"],
  send_key: ["enter", "mod-enter"],
  while_busy: ["queue", "steer"],
  tool_calls: ["collapsed", "expanded", "hidden"],
  reasoning: ["collapsed", "expanded", "hidden"],
  agent_cards: ["shown", "hidden"],
  chat_width: ["narrow", "comfortable", "wide", "full"],
  new_session: ["last", "fixed"],
  default_view: ["chat", "terminal"],
  sidebar_order: ["project", "status"],
  snap_after: ["attach", "keep"],
  speech_language: ["auto", "da", "en"],
  snap_pen: ["thin", "medium", "thick"],
  browser_links: ["local", "all", "system"],
  browser_search: ["duckduckgo", "google", "kagi", "startpage"],
};

const CACHE = "saturn.app";
const LEGACY = { appearance: "saturn.appearance", icons: "saturn.machineIcons" };

const plain = (v: unknown): v is Record<string, string> =>
  !!v && typeof v === "object" && !Array.isArray(v) && Object.values(v).every((x) => typeof x === "string");

function clean(raw: AppConfig): Prefs {
  const out: Record<string, unknown> = { ...DEFAULTS };
  for (const k of Object.keys(DEFAULTS) as (keyof Prefs)[]) {
    const v = k === "theme_preset" ? themePreset(raw[k]) : raw[k];
    const d = DEFAULTS[k];
    if (
      Array.isArray(d)
        ? Array.isArray(v) && v.every((x) => typeof x === "string")
        : typeof d === "object"
          ? plain(v)
          : typeof v === typeof d && (!ONE_OF[k] || ONE_OF[k]!.includes(v as string))
    )
      out[k] = v;
  }
  return out as Prefs;
}

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function legacy(): AppConfig {
  const out: AppConfig = {};
  const a = read(LEGACY.appearance);
  if (a) out.appearance = a;
  try {
    const icons: unknown = JSON.parse(read(LEGACY.icons) ?? "null");
    if (plain(icons) && Object.keys(icons).length) out.machine_icons = icons;
  } catch {}
  return out;
}

function cached(): AppConfig {
  try {
    const v: unknown = JSON.parse(read(CACHE) ?? "null");
    if (v && typeof v === "object") return v as AppConfig;
  } catch {}
  return legacy();
}

let raw: AppConfig = cached();
const [prefs, setPrefs] = createSignal<Prefs>(clean(raw));
const [loaded, setLoaded] = createSignal(false);

/** prefs() is the cached copy until this machine's daemon has answered. */
export { prefs, loaded as prefsLoaded };

type Save = (patch: AppConfig) => Promise<AppConfig>;
let save: Save | null = null;
let pending = 0;

function keep(next: AppConfig): void {
  raw = next;
  setPrefs(clean(raw));
  try {
    localStorage.setItem(CACHE, JSON.stringify(raw));
  } catch {}
}

const same = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b);

/** Called with what the daemon has, first from app.get and then on every app.changed. The first time, settings this
 * machine kept in the browser before they moved to config.toml are handed over once. */
export function receivePrefs(next: AppConfig, saver?: Save): void {
  batch(() => take(next, saver));
}

function take(next: AppConfig, saver?: Save): void {
  if (saver) {
    save = saver;
    setLoaded(true);
    const old = legacy();
    const fresh = Object.keys(old).filter((k) => !(k in next));
    if (fresh.length) {
      keep({ ...next, ...old });
      void saver(Object.fromEntries(fresh.map((k) => [k, old[k]]))).then(() => {
        try {
          localStorage.removeItem(LEGACY.appearance);
          localStorage.removeItem(LEGACY.icons);
        } catch {}
      });
      return;
    }
  } else if (pending) return;
  keep(next);
}

export async function setPref(patch: Partial<Prefs>): Promise<void> {
  const wire: AppConfig = {};
  for (const [k, v] of Object.entries(patch)) {
    wire[k] = same(v, DEFAULTS[k as keyof Prefs]) ? null : v;
  }
  const next: AppConfig = { ...raw };
  for (const [k, v] of Object.entries(wire)) {
    if (v === null) delete next[k];
    else next[k] = v;
  }
  keep(next);
  if (!save) return;
  // While a save is out, its own app.changed and older replies would briefly undo newer choices; the last reply wins.
  pending++;
  try {
    const got = await save(wire);
    if (pending === 1) keep(got);
  } catch (e) {
    if (pending === 1) keep(await save({}).catch(() => raw));
    throw e;
  } finally {
    pending--;
  }
}
