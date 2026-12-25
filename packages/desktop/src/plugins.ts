import { createEffect, createRoot, createSignal } from "solid-js";
import type { EventName, Events, Method, Params, PluginCode, PluginState, Result } from "@saturn/protocol";
import { call, listen, openSession, setSt, st, toast, type State, type View } from "./state.ts";
import { bumpTheme } from "./theme.ts";
import type { IconName } from "./ui/Icon.tsx";
import { ICONS } from "./ui/icons.ts";

export type Dispose = () => void;
export type Mount = (el: HTMLElement) => void | Dispose;
export type SlotName = "sidebar.top" | "sidebar.bottom" | "titlebar" | "statusbar";

export interface Layout {
  sidebar?: "left" | "right" | "hidden";
  inspector?: "right" | "left";
  tabs?: "bottom" | "top";
}

export interface PluginView {
  owner: string;
  id: string;
  title: string;
  icon: IconName;
  mount: Mount;
}

export interface PluginPane {
  key: string;
  owner: string;
  title: string;
  mount(el: HTMLElement, sessionId: string): void | Dispose;
}

export interface PluginCommand {
  owner: string;
  id: string;
  title: string;
  run(): void;
}

interface SlotEntry {
  owner: string;
  name: SlotName;
  mount: Mount;
}

/** What a plugin's main.js gets: `export default function activate(saturn) { ... }`. Everything it registers is undone
 * when the plugin is turned off or reloaded, and so is a function activate returns. */
export interface SaturnApi {
  readonly id: string;
  /** The app's live state. Read it inside effect() to follow changes. */
  readonly state: State;
  css(text: string): Dispose;
  layout(patch: Layout): Dispose;
  slot(name: SlotName, mount: Mount): Dispose;
  view(v: { id: string; title: string; icon?: IconName; mount: Mount }): Dispose;
  pane(p: { id: string; title: string; mount: PluginPane["mount"] }): Dispose;
  command(c: { id: string; title: string; run(): void }): Dispose;
  /** Runs fn now and again whenever the state it read changes. */
  effect(fn: () => void): Dispose;
  on<E extends EventName>(event: E, fn: (data: Events[E]) => void): Dispose;
  call<M extends Method>(method: M, params: Params<M>): Promise<Result<M>>;
  open(target: { view: string } | { session: string }): void;
  toast(text: string, kind?: "info" | "error"): void;
}

const [views, setViews] = createSignal<PluginView[]>([]);
const [pluginPanes, setPluginPanes] = createSignal<PluginPane[]>([]);
const [commands, setCommands] = createSignal<PluginCommand[]>([]);
const [slots, setSlots] = createSignal<SlotEntry[]>([]);
const [layouts, setLayouts] = createSignal<{ owner: string; patch: Layout }[]>([]);
const [errors, setErrors] = createSignal<Record<string, string>>({});

export { pluginPanes, views as pluginViews, commands as pluginCommands, errors as pluginErrors };

export const viewKey = (v: { owner: string; id: string }): View => `plugin:${v.owner}/${v.id}`;

export function slotEntries(name: SlotName): SlotEntry[] {
  return slots().filter((x) => x.name === name);
}

export function layout(): Required<Layout> {
  const out: Required<Layout> = { sidebar: "left", inspector: "right", tabs: "bottom" };
  for (const l of layouts()) Object.assign(out, l.patch);
  return out;
}

export function report(owner: string, e: unknown): void {
  const msg = e instanceof Error ? e.message : String(e);
  setErrors((x) => ({ ...x, [owner]: msg }));
  console.error(`plugin ${owner}:`, e);
  toast(`Plugin ${owner}: ${msg}`, "error");
}

interface Loaded {
  code: PluginCode;
  disposers: Dispose[];
}

const loaded = new Map<string, Loaded>();

function remove<T>(set: (f: (xs: T[]) => T[]) => void, item: T): void {
  set((xs) => xs.filter((x) => x !== item));
}

function styleEl(owner: string, text: string): HTMLStyleElement {
  const el = document.createElement("style");
  el.dataset.plugin = owner;
  el.textContent = text;
  document.head.append(el);
  return el;
}

function api(owner: string, disposers: Dispose[]): SaturnApi {
  const keep = (d: Dispose): Dispose => {
    let done = false;
    const once = () => {
      if (done) return;
      done = true;
      d();
    };
    disposers.push(once);
    return once;
  };
  return {
    id: owner,
    state: st,
    css: (text) => {
      const el = styleEl(owner, text);
      bumpTheme();
      return keep(() => {
        el.remove();
        bumpTheme();
      });
    },
    layout: (patch) => {
      const l = { owner, patch: { ...patch } };
      setLayouts((xs) => [...xs, l]);
      return keep(() => remove(setLayouts, l));
    },
    slot: (name, mount) => {
      const e: SlotEntry = { owner, name, mount };
      setSlots((xs) => [...xs, e]);
      return keep(() => remove(setSlots, e));
    },
    view: (v) => {
      const pv: PluginView = { owner, id: v.id, title: v.title, icon: v.icon && v.icon in ICONS ? v.icon : "sparkle", mount: v.mount };
      setViews((xs) => [...xs, pv]);
      return keep(() => {
        remove(setViews, pv);
        if (st.view === viewKey(pv)) setSt("view", "terminal");
      });
    },
    pane: (p) => {
      const key = "plugin:" + encodeURIComponent(owner) + "/" + p.id;
      if (!/^[a-zA-Z0-9_-]+$/.test(p.id) || !p.title.trim() || typeof p.mount !== "function" || pluginPanes().some((x) => x.key === key))
        throw new Error("Invalid or duplicate session pane: " + p.id);
      const entry = { key, owner, title: p.title, mount: p.mount };
      setPluginPanes((xs) => [...xs, entry]);
      return keep(() => remove(setPluginPanes, entry));
    },
    command: (c) => {
      const pc: PluginCommand = { owner, id: c.id, title: c.title, run: c.run };
      setCommands((xs) => [...xs, pc]);
      return keep(() => remove(setCommands, pc));
    },
    effect: (fn) =>
      keep(
        createRoot((dispose) => {
          createEffect(() => {
            try {
              fn();
            } catch (e) {
              report(owner, e);
            }
          });
          return dispose;
        }),
      ),
    on: (event, fn) => keep(listen(event, fn)),
    call: (method, params) => call(method, params),
    open: (t) => {
      if ("session" in t) openSession(t.session);
      else setSt("view", t.view.includes("/") ? (`plugin:${t.view}` as View) : (t.view as View));
    },
    toast: (text, kind = "info") => toast(text, kind),
  };
}

async function activate(code: PluginCode): Promise<Loaded> {
  const l: Loaded = { code, disposers: [] };
  if (code.css) {
    const el = styleEl(code.id, code.css);
    l.disposers.push(() => el.remove());
  }
  if (code.js) {
    const url = URL.createObjectURL(new Blob([`${code.js}\n//# sourceURL=saturn-plugin/${code.id}/main.js`], { type: "text/javascript" }));
    try {
      const mod = (await import(/* @vite-ignore */ url)) as { default?: (s: SaturnApi) => unknown };
      if (typeof mod.default !== "function") throw new Error("main.js has no default export function");
      const r = await mod.default(api(code.id, l.disposers));
      if (typeof r === "function") l.disposers.push(r as Dispose);
    } catch (e) {
      report(code.id, e);
    } finally {
      URL.revokeObjectURL(url);
    }
  }
  return l;
}

function deactivate(l: Loaded): void {
  for (const d of l.disposers.splice(0).reverse()) {
    try {
      d();
    } catch (e) {
      console.error(`plugin ${l.code.id}: while turning off`, e);
    }
  }
}

const same = (a: PluginCode, b: PluginCode) => a.css === b.css && a.js === b.js;

let queue: Promise<void> = Promise.resolve();

/** Brings the running plugins in line with the daemon's list: stops what went away or changed, starts the rest, and
 * keeps their styles in order so the theme comes first and later plugins win. */
export function applyPlugins(s: PluginState): Promise<void> {
  queue = queue.then(async () => {
    const want = new Map(s.code.map((c) => [c.id, c]));
    for (const [id, l] of loaded)
      if (!want.has(id) || !same(want.get(id)!, l.code)) {
        deactivate(l);
        loaded.delete(id);
      }
    for (const c of s.code)
      if (!loaded.has(c.id)) {
        setErrors((x) => {
          const { [c.id]: _, ...rest } = x;
          return rest;
        });
        loaded.set(c.id, await activate(c));
      }
    for (const c of s.code) for (const el of document.head.querySelectorAll(`style[data-plugin="${CSS.escape(c.id)}"]`)) document.head.append(el);
    bumpTheme();
  });
  return queue;
}

export function startPlugins(): void {
  createRoot(() =>
    createEffect(() => {
      const p = st.plugins;
      if (p) void applyPlugins({ ...p, code: p.code.map((c) => ({ id: c.id, css: c.css, js: c.js })) });
    }),
  );
}
