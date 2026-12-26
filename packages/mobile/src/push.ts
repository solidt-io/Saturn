import { useSyncExternalStore } from "react";
import { AppState, PermissionsAndroid, Platform } from "react-native";
import * as SecureStore from "expo-secure-store";
import type { Hello, PushDevice } from "@saturn/protocol";
import { SaturnPush } from "../modules/saturn-push/index.ts";
import type { Distributor, Endpoint } from "../modules/saturn-push/index.ts";
import { call, getState, subscribe, unpair } from "./store.ts";

/** Android defaults to a direct Hub. Existing UnifiedPush subscriptions keep their delivery method. */
export interface PushSettings {
  on: boolean;
  delivery: "hub" | "unified";
  hub: string;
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
  confirmed: Record<string, boolean>;
  blocked: string[];
  hubStatus: string;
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
let snap: PushState = {
  settings: { delivery: "hub", hub: "", on: false, previews: false, approvals: true, done: true, sent: {} },
  endpoints: {},
  errors: {},
  confirmed: {},
  blocked: [],
  hubStatus: "Off",
};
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

export const pushState = () => snap;

export function usesHub(settings: PushSettings): boolean {
  return !applePush && settings.delivery === "hub";
}

let activeHub: { pairing: object; options: string } | undefined;

function syncHub() {
  if (!SaturnPush || !getState().loaded) return;
  const s = snap.settings;
  const m = getState().machines[s.hub];
  if (!usesHub(s) || !s.on || !m || m.via) {
    if (activeHub || snap.hubStatus !== "Off") {
      activeHub = undefined;
      SaturnPush.stopHub();
      set({ hubStatus: "Off" });
    }
    return;
  }
  if (AppState.currentState !== "active") return;
  const options = JSON.stringify([s.approvals, s.done, s.previews]);
  if (activeHub?.pairing === m.pairing && activeHub.options === options) return;
  activeHub = { pairing: m.pairing, options };
  set({ hubStatus: "Connecting" });
  try {
    SaturnPush.startHub(s.hub, m.pairing.url, m.pairing.token, s.approvals, s.done, s.previews);
  } catch {
    set({ hubStatus: "Could not start. Retry while Saturn is open." });
  }
}

export function pushSummary(push: PushState): string {
  if (!push.settings.on) return "Off";
  if (push.blocked.length) return "Check setup";
  if (usesHub(push.settings)) return push.hubStatus;
  if (Object.keys(push.errors).length) return "Check setup";
  const direct = Object.values(getState().machines).filter((m) => !m.via);
  if (!direct.length) return "Pair a machine";
  return direct.every((m) => push.confirmed[m.pairing.name]) ? "On" : "Pending";
}

function checkAndroid() {
  if (!SaturnPush) return;
  const blocked = SaturnPush.blocked().filter((id) => id === "Saturn" || (id === "waiting" ? snap.settings.approvals : snap.settings.done));
  set({ blocked });
}

export async function localTest() {
  if (!SaturnPush) return;
  const granted = await allowed();
  checkAndroid();
  if (!granted || SaturnPush.blocked().some((id) => id === "Saturn" || id === "done"))
    throw new Error("Allow Saturn and the Finished category in Android settings.");
  SaturnPush.localTest();
}

export function usePush(): PushState {
  return useSyncExternalStore((l) => {
    listeners.add(l);
    return () => listeners.delete(l);
  }, pushState);
}

export async function startPush(): Promise<void> {
  const native = SaturnPush;
  if (!native && !applePush) return;
  try {
    const raw = await SecureStore.getItemAsync(KEY);
    if (raw) {
      const saved = JSON.parse(raw) as Partial<PushSettings>;
      set({ settings: { ...snap.settings, delivery: saved.on ? "unified" : "hub", ...saved } });
    }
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
  set({ endpoints: native.endpoints(), hubStatus: native.hubStatus() });
  native.addListener("hubStatus", () => set({ hubStatus: native.hubStatus() }));
  native.setPreviews(snap.settings.previews);
  native.setForeground(AppState.currentState !== "background");
  checkAndroid();
  AppState.addEventListener("change", (s) => {
    native.setForeground(s === "active");
    if (s !== "active") return;
    checkAndroid();
    if (usesHub(snap.settings)) {
      if (native.hubStatus() === "Off") activeHub = undefined;
      syncHub();
      return;
    }
    // Returning after installing a distributor may leave the socket unchanged.
    if (snap.settings.on && distributor() && Object.keys(snap.errors).length) resync();
  });
  // Only saturnd is told here: asking the distributor again would answer with another event.
  native.addListener("change", ({ instance }) => {
    set({ endpoints: native.endpoints() });
    void tell(instance);
  });
  subscribe(sync);
  sync();
}

function sync(): void {
  syncHub();
  for (const [name, m] of Object.entries(getState().machines)) {
    if (m.via || m.conn !== "open" || !m.hello || synced.get(name) === m.hello) continue;
    synced.set(name, m.hello);
    told.delete(name);
    set({ confirmed: { ...snap.confirmed, [name]: false } });
    setError(name, null);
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
    if (!snap.settings.on || usesHub(snap.settings)) {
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
    if (!SaturnPush || !distributor()) throw new Error("Choose a UnifiedPush distributor to register this phone.");
    const { key } = await call(name, "push.key", {});
    if (!snap.settings.on || usesHub(snap.settings) || getState().machines[name]?.conn !== "open") return;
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
  if (usesHub(snap.settings) || m?.via || !snap.settings.on || m?.conn !== "open") return;
  if (!e?.url || e.failed || (!applePush && (!e.pubKey || !e.auth))) {
    told.delete(name);
    set({ confirmed: { ...snap.confirmed, [name]: false } });
    if (e?.failed) return setError(name, `The distributor refused: ${e.failed.toLowerCase().replace(/_/g, " ")}`);
    if (e?.url) return setError(name, "Missing encryption keys. Retry registration or choose another distributor.");
    return;
  }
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
  set({ confirmed: { ...snap.confirmed, [name]: false } });
  try {
    const old = snap.settings.sent[name];
    if (old && old !== e.url) await call(name, "push.unregister", { endpoint: old }).catch(() => null);
    await call(name, "push.register", d);
    if (told.get(name) !== sig || !snap.settings.on) return;
    await save({ sent: { ...snap.settings.sent, [name]: e.url } });
    if (told.get(name) !== sig || !snap.settings.on) return;
    set({ confirmed: { ...snap.confirmed, [name]: true } });
    setError(name, null);
  } catch (err) {
    if (told.get(name) !== sig) return;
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

export async function setPush(
  next: Partial<Pick<PushSettings, "on" | "approvals" | "done" | "previews" | "delivery" | "hub">>,
): Promise<void> {
  const settings = { ...snap.settings, ...next };
  if (settings.on && usesHub(settings)) {
    const m = getState().machines[settings.hub];
    if (!m || m.via) throw new Error("Choose a paired Hub first.");
  }
  if (next.on && applePush) rotateApple(await (await import("./applePush.ts")).deviceToken(true));
  if (next.on && !(await allowed())) {
    checkAndroid();
    throw new Error("Android blocks notifications from Saturn. Allow them in the app's settings.");
  }
  const off = snap.settings.on && (!settings.on || settings.delivery !== snap.settings.delivery);
  if (next.previews !== undefined) SaturnPush?.setPreviews(next.previews);
  await save(next);
  checkAndroid();
  if (off) {
    told.clear();
    set({ confirmed: {} });
  }
  if (off && applePush) set({ endpoints: {}, errors: {} });
  if (off && SaturnPush) {
    for (const name of Object.keys(snap.endpoints)) SaturnPush.unregister(name);
    set({ endpoints: SaturnPush.endpoints(), errors: {} });
  }
  if ("on" in next || "delivery" in next || "hub" in next || usesHub(settings)) {
    activeHub = undefined;
    resync();
  } else for (const name of Object.keys(getState().machines)) void tell(name);
}

export async function sendTest(name: string): Promise<void> {
  if (SaturnPush?.blocked().some((id) => id === "Saturn" || id === "done"))
    throw new Error("Allow Saturn and the Finished category in Android settings.");
  if (usesHub(snap.settings)) {
    if (!snap.settings.on || name !== snap.settings.hub || !SaturnPush?.testHub()) throw new Error("Wait for the Hub connection.");
    return;
  }
  const url = snap.endpoints[name]?.url;
  if (!url) throw new Error("This phone has no endpoint for that machine yet.");
  if (!snap.settings.on || !snap.confirmed[name]) throw new Error("Wait for this machine to register the phone.");
  await call(name, "push.test", { endpoint: url });
}

/** Unpairs a machine, telling its saturnd to stop pushing first when it can be reached. */
export async function forget(name: string): Promise<void> {
  if (usesHub(snap.settings) && snap.settings.hub === name) await setPush({ on: false, hub: "" });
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
