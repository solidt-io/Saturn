import { useSyncExternalStore } from "react";
import { AppState, PermissionsAndroid, Platform } from "react-native";
import * as SecureStore from "expo-secure-store";
import type { Hello, PushDevice } from "@saturn/protocol";
import { SaturnPush } from "../modules/saturn-push/index.ts";
import type { Distributor, Endpoint } from "../modules/saturn-push/index.ts";
import { call, getState, subscribe, unpair } from "./store.ts";

/**
 * Notifications come through UnifiedPush: a distributor app on the phone (such as ntfy) holds one connection to a push
 * server, and each paired saturnd posts its messages there, encrypted for this phone.
 */
export interface PushSettings {
  on: boolean;
  previews: boolean;
  approvals: boolean;
  done: boolean;
  /** The endpoint each machine's saturnd was given, so it can be told to drop it when it changes or the phone stops. */
  sent: Record<string, string>;
}

export interface PushState {
  settings: PushSettings;
  endpoints: Record<string, Endpoint>;
  errors: Record<string, string>;
}

export const applePush = Platform.OS === "ios";
export const pushSupported = applePush || SaturnPush !== null;
let appleToken = "";
let appleError = "";
function rotateApple(token: string) {
  appleError = "";
  if (appleToken === token) return;
  appleToken = token;
  if (snap.settings.on) resync();
}

const KEY = "saturn.push";
let snap: PushState = { settings: { on: false, previews: false, approvals: true, done: true, sent: {} }, endpoints: {}, errors: {} };
const listeners = new Set<() => void>();
/** The hello each machine was last synced on; a new one means it connected again. */
const synced = new Map<string, Hello>();
/** What each saturnd was last sent, so the distributor repeating an endpoint sends nothing. */
const told = new Map<string, string>();

function set(next: Partial<PushState>): void {
  snap = { ...snap, ...next };
  for (const l of listeners) l();
}

function setError(name: string, e: string | null): void {
  const errors = { ...snap.errors };
  if (e) errors[name] = e;
  else delete errors[name];
  set({ errors });
}

async function save(next: Partial<PushSettings>): Promise<void> {
  const settings = { ...snap.settings, ...next };
  set({ settings });
  await SecureStore.setItemAsync(KEY, JSON.stringify(settings));
}

export function usePush(): PushState {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => snap,
  );
}

export async function startPush(): Promise<void> {
  const native = SaturnPush;
  if (!native && !applePush) return;
  try {
    const raw = await SecureStore.getItemAsync(KEY);
    if (raw) set({ settings: { ...snap.settings, ...(JSON.parse(raw) as Partial<PushSettings>) } });
  } catch {}
  if (applePush) {
    const apple = await import("./applePush.ts");
    apple.listenApple(rotateApple);
    subscribe(sync);
    if (snap.settings.on) {
      try {
        rotateApple(await apple.deviceToken(false));
      } catch (e) {
        appleError = (e as Error).message;
      }
    }
    sync();
    return;
  }
  if (!native) return;
  set({ endpoints: native.endpoints() });
  native.setPreviews(snap.settings.previews);
  native.setForeground(AppState.currentState !== "background");
  AppState.addEventListener("change", (s) => native.setForeground(s === "active"));
  // Only saturnd is told here: asking the distributor again would answer with another event.
  native.addListener("change", ({ instance }) => {
    set({ endpoints: native.endpoints() });
    void tell(instance);
  });
  subscribe(sync);
  sync();
}

function sync(): void {
  for (const [name, m] of Object.entries(getState().machines)) {
    if (m.via || m.conn !== "open" || !m.hello || synced.get(name) === m.hello) continue;
    synced.set(name, m.hello);
    told.delete(name);
    void connected(name);
  }
}

function resync(): void {
  synced.clear();
  told.clear();
  sync();
}

/** The distributor to use: the one picked, or the only one installed. */
export function distributor(): string | null {
  if (!SaturnPush) return null;
  const list = SaturnPush.distributors();
  const saved = SaturnPush.distributor();
  if (saved && list.some((d) => d.id === saved)) return saved;
  if (list.length !== 1) return null;
  SaturnPush.useDistributor(list[0].id);
  return list[0].id;
}

export function distributors(): Distributor[] {
  return SaturnPush?.distributors() ?? [];
}

/** Moves every machine to another distributor, dropping the endpoints the old one gave. */
export function pickDistributor(id: string): void {
  if (!SaturnPush || id === SaturnPush.distributor()) return;
  for (const name of Object.keys(snap.endpoints)) SaturnPush.unregister(name);
  SaturnPush.useDistributor(id);
  set({ endpoints: SaturnPush.endpoints() });
  resync();
}

async function connected(name: string): Promise<void> {
  try {
    if (!snap.settings.on) {
      const old = snap.settings.sent[name];
      if (old) {
        await call(name, "push.unregister", { endpoint: old });
        const sent = { ...snap.settings.sent };
        delete sent[name];
        await save({ sent });
      }
      return;
    }
    if (applePush) {
      if (!appleToken) throw new Error(appleError || "Waiting for APNs. Toggle notifications to try again.");
      set({ endpoints: { ...snap.endpoints, [name]: { url: "apns:" + appleToken, pubKey: null, auth: null, failed: null } } });
      await tell(name);
      return;
    }
    if (!SaturnPush || !distributor()) return;
    const { key } = await call(name, "push.key", {});
    // Asked on every connect, as UnifiedPush wants, so a distributor that lost the registration gives it again.
    SaturnPush.register(name, key);
    await tell(name);
  } catch (e) {
    setError(name, (e as Error).message);
  }
}

function phoneName(): string {
  return (Platform.constants as { Model?: string }).Model ?? "Phone";
}

async function tell(name: string): Promise<void> {
  const m = getState().machines[name];
  const e = snap.endpoints[name];
  if (m?.via || !snap.settings.on || m?.conn !== "open") return;
  if (e?.failed) return setError(name, `The distributor refused: ${e.failed.toLowerCase().replace(/_/g, " ")}`);
  if (!e?.url || (!applePush && (!e.pubKey || !e.auth))) return;
  const d: PushDevice = {
    relay: true,
    previews: snap.settings.previews,
    endpoint: e.url,
    p256dh: e.pubKey ?? "",
    auth: e.auth ?? "",
    name: applePush ? "iOS" : phoneName(),
    approvals: snap.settings.approvals,
    done: snap.settings.done,
  };
  const sig = JSON.stringify(d);
  if (told.get(name) === sig) return;
  told.set(name, sig);
  try {
    const old = snap.settings.sent[name];
    if (old && old !== e.url) await call(name, "push.unregister", { endpoint: old }).catch(() => null);
    await call(name, "push.register", d);
    await save({ sent: { ...snap.settings.sent, [name]: e.url } });
    setError(name, null);
  } catch (err) {
    told.delete(name);
    setError(name, (err as Error).message);
  }
}

/** Android 13 and later ask before an app may show notifications. */
async function allowed(): Promise<boolean> {
  if (Platform.OS !== "android" || Number(Platform.Version) < 33) return true;
  const r = await PermissionsAndroid.request(PermissionsAndroid.PERMISSIONS.POST_NOTIFICATIONS);
  return r === PermissionsAndroid.RESULTS.GRANTED;
}

export async function setPush(next: Partial<Pick<PushSettings, "on" | "approvals" | "done" | "previews">>): Promise<void> {
  if (next.on && applePush) rotateApple(await (await import("./applePush.ts")).deviceToken(true));
  if (next.on && !(await allowed())) throw new Error("Android blocks notifications from Saturn. Allow them in the app's settings.");
  const off = next.on === false && snap.settings.on;
  if (next.previews !== undefined) SaturnPush?.setPreviews(next.previews);
  await save(next);
  if (off && applePush) set({ endpoints: {}, errors: {} });
  if (off && SaturnPush) {
    for (const name of Object.keys(snap.endpoints)) SaturnPush.unregister(name);
    set({ endpoints: SaturnPush.endpoints(), errors: {} });
  }
  if ("on" in next) resync();
  else for (const name of Object.keys(getState().machines)) void tell(name);
}

export async function sendTest(name: string): Promise<void> {
  const url = snap.endpoints[name]?.url;
  if (!url) throw new Error("This phone has no endpoint for that machine yet.");
  await call(name, "push.test", { endpoint: url });
}

/** Unpairs a machine, telling its saturnd to stop pushing first when it can be reached. */
export async function forget(name: string): Promise<void> {
  const old = snap.settings.sent[name];
  if (old) {
    const gone = call(name, "push.unregister", { endpoint: old }).catch(() => null);
    await Promise.race([gone, new Promise((r) => setTimeout(r, 3000))]);
    const sent = { ...snap.settings.sent };
    delete sent[name];
    await save({ sent });
  }
  SaturnPush?.unregister(name);
  synced.delete(name);
  told.delete(name);
  setError(name, null);
  if (SaturnPush) set({ endpoints: SaturnPush.endpoints() });
  await unpair(name);
}
