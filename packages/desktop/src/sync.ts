import { createEffect, createRoot, createSignal } from "solid-js";
import type { SyncPart, SyncResult } from "@saturn/protocol";
import { prefs, prefsLoaded } from "./prefs.ts";
import { callOn, st } from "./state.ts";

export interface SyncStatus {
  at: number;
  ok: boolean;
  text: string;
}

export const PARTS: { id: SyncPart; label: string; hint: string }[] = [
  { id: "app", label: "Settings", hint: "Appearance, Thread and machine icons" },
  { id: "keys", label: "Shortcuts", hint: "keys.toml" },
  { id: "plugins", label: "Plugins and themes", hint: "The plugins folder and which are on" },
];

const [status, setStatus] = createSignal<Record<string, SyncStatus>>({});
const [running, setRunning] = createSignal(false);

export { status as syncStatus, running as syncing };

function done(r: SyncResult): string {
  const what = [r.app && "settings", r.keys && "shortcuts", r.plugins && (r.files ? `plugins (${r.files} ${r.files === 1 ? "file" : "files"})` : "plugins")];
  const list = what.filter(Boolean);
  return list.length ? `Copied ${list.join(", ")}` : "Already the same";
}

function failed(name: string, e: unknown): string {
  const msg = e instanceof Error ? e.message : String(e);
  return /unknown method/i.test(msg) ? `Saturn on ${name} is too old to sync. Update it there.` : msg;
}

/** Copies this machine's chosen parts to the named machines; each one writes only what differs. */
export async function syncTo(names: string[]): Promise<void> {
  const parts = prefs().sync_parts;
  if (!parts.length || !names.length) return;
  setRunning(true);
  try {
    const bundle = await callOn(null, "sync.export", { parts });
    await Promise.all(
      names.map(async (n) => {
        let s: SyncStatus;
        try {
          s = { at: Date.now(), ok: true, text: done(await callOn(n, "sync.import", { bundle })) };
        } catch (e) {
          s = { at: Date.now(), ok: false, text: failed(n, e) };
        }
        setStatus((x) => ({ ...x, [n]: s }));
      }),
    );
  } finally {
    setRunning(false);
  }
}

const online = (n: string) => st.machines[n]?.conn === "open";

export const syncNow = (): Promise<void> => syncTo(prefs().sync_to.filter(online));

/** With "Keep in sync" on, a change made here goes to the chosen machines a moment later, and one that was offline
 * gets it when it is back. Only changes are pushed: a machine that starts with older settings does not overwrite the
 * others. */
export function startSync(): void {
  const [missed, setMissed] = createSignal<string[]>([]);
  let last: string | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const push = () => {
    if (!prefs().sync_auto) return;
    const to = prefs().sync_to;
    const away = to.filter((n) => !online(n));
    setMissed((m) => [...new Set([...m, ...away])]);
    void syncTo(to.filter(online));
  };
  createRoot(() => {
    createEffect(() => {
      const ready = prefsLoaded() && st.keys && st.plugins;
      const now = JSON.stringify([prefs(), st.keys, st.plugins]);
      if (!ready) return;
      if (last !== null && now !== last) {
        clearTimeout(timer);
        timer = setTimeout(push, 800);
      }
      last = now;
    });
    createEffect(() => {
      const back = missed().filter((n) => online(n) && prefs().sync_to.includes(n));
      if (!back.length || !prefs().sync_auto) return;
      setMissed((m) => m.filter((n) => !back.includes(n)));
      void syncTo(back);
    });
  });
}
