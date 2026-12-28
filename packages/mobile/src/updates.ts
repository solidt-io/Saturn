import { requireOptionalNativeModule } from "expo";
import * as SecureStore from "expo-secure-store";
import { Alert, AppState, Platform } from "react-native";
import { useSyncExternalStore } from "react";
import type { Result } from "@saturn/protocol";
import { githubRelease, repository } from "./githubUpdates.ts";
import { call, getState, subscribe } from "./store.ts";

type Release = NonNullable<Result<"android.latest">>;
interface Installer {
  installed(): number;
  signer(): string;
  downloadGithub(repo: string, version: number, size: number, offset: number): Promise<void>;
  allowAutomatic(): boolean;
  attempted(code: number): boolean;
  automatic(hash: string, code: number): Promise<void>;
  begin(hash: string, size: number): Promise<number>;
  clear(): Promise<void>;
  append(offset: number, data: string): Promise<number>;
  finish(hash: string, version: number): Promise<void>;
  install(hash: string, version: number): Promise<boolean>;
}
const native = Platform.OS === "android" ? requireOptionalNativeModule<Installer>("SaturnUpdates") : null;
export const installedBuild = native?.installed() ?? 0;
const key = "saturn.android.updates";
type Source = { github?: boolean; nightly?: boolean; name: string; url: string; automatic?: boolean };
type Status = { source?: Source; ready?: Release; busy: boolean; message: string };
let status: Status = { busy: false, message: "Off" };
const listeners = new Set<() => void>();
function patch(change: Partial<Status>) {
  status = { ...status, ...change };
  for (const f of listeners) f();
}
export const updateState = () => status;
export function useUpdates() {
  return useSyncExternalStore((f) => {
    listeners.add(f);
    return () => {
      listeners.delete(f);
    };
  }, updateState);
}
let next = 0;
let started = false;
export function connected(source: Source) {
  if (source.github) return true;
  const m = getState().machines[source.name];
  return m && !m.via && m.pairing.url === source.url && m.conn === "open";
}

export const canAutomate = Platform.OS === "android" && Number(Platform.Version) >= 31;
function autoPending(release: Release) {
  return canAutomate && status.source?.automatic && !native?.attempted(release.versionCode);
}
export async function setAutomatic(automatic: boolean) {
  if (!canAutomate || !native || !status.source || status.busy) return;
  if (automatic && !native.allowAutomatic()) {
    patch({ message: "Allow installation in Android settings, then enable automatic installation again." });
    return;
  }
  const source = { ...status.source, automatic };
  patch({ busy: true });
  try {
    await SecureStore.setItemAsync(key, JSON.stringify(source));
    patch({ source, message: automatic ? "Automatic installation enabled" : "Automatic installation off" });
  } catch (e) {
    patch({ message: String(e) });
  } finally {
    patch({ busy: false });
  }
}
async function installWhenAway() {
  const release = status.ready;
  if (!native || !release || status.busy || !autoPending(release) || AppState.currentState !== "background") return;
  patch({ busy: true, message: "Requesting automatic installation…" });
  try {
    await native.automatic(release.sha256, release.versionCode);
    patch({ message: "If Android did not install the update, tap Install." });
  } catch {
    patch({ message: "Automatic installation unavailable. Tap Install." });
  } finally {
    patch({ busy: false });
  }
}
export async function installUpdate() {
  const release = status.ready;
  if (!native || !release || status.busy) return;
  patch({ busy: true });
  try {
    const allowed = await native.install(release.sha256, release.versionCode);
    patch({ message: allowed ? "Android installer opened." : "Allow Saturn to install apps, then tap Install again." });
    if (!allowed) Alert.alert("Allow installation", "After allowing Saturn, return to Machines and tap Install again.");
  } catch (e) {
    patch({ ready: undefined, message: String(e) });
    next = 0;
  } finally {
    patch({ busy: false });
  }
}

export async function checkUpdates(manual = false) {
  const source = status.source;
  if (!native || !source || status.busy || !connected(source) || (!manual && (AppState.currentState !== "active" || Date.now() < next)))
    return;
  next = Date.now() + 3600000;
  patch({ busy: true, message: "Checking for updates…" });
  try {
    const release = source.github ? await githubRelease(native.signer(), source.nightly) : await call(source.name, "android.latest", {});
    if (!release || release.versionCode <= installedBuild) {
      await native.clear();
      patch({
        ready: undefined,
        message: release ? "Up to date" : source.github ? "No Android release on GitHub yet." : "No build published on this server.",
      });
      return;
    }
    if (
      !Number.isInteger(release.versionCode) ||
      release.versionCode > 2100000000 ||
      !Number.isInteger(release.size) ||
      release.size < 1 ||
      release.size > 268435456 ||
      !/^[a-f0-9]{64}$/.test(release.sha256)
    )
      throw new Error("Invalid Android release");
    if (status.ready?.sha256 === release.sha256) {
      patch({ message: "Update ready" });
      return;
    }
    patch({ ready: undefined });
    let offset = await native.begin(release.sha256, release.size);
    if (source.github && offset < release.size) {
      patch({ message: "Downloading from GitHub · " + (release.size / 1048576).toFixed(1) + " MB" });
      await native.downloadGithub(repository, release.versionCode, release.size, offset);
    }
    while (!source.github && offset < release.size) {
      if (!connected(source)) throw new Error("Update server disconnected");
      patch({ message: "Downloading · " + Math.floor((100 * offset) / release.size) + "%" });
      const data = await call(source.name, "android.read", { sha256: release.sha256, offset });
      const written = await native.append(offset, data);
      if (written !== Math.min(offset + 524288, release.size)) throw new Error("Incomplete update");
      offset = written;
    }
    patch({ message: "Verifying installation package…" });
    try {
      await native.finish(release.sha256, release.versionCode);
    } catch (error) {
      await native.clear().catch(() => {});
      throw error;
    }
    patch({ ready: release, message: "Update ready" });
    if (autoPending(release)) patch({ message: "Will request installation when you leave Saturn." });
    else if (AppState.currentState === "active")
      Alert.alert(
        "Saturn update ready",
        "Install build " + release.versionCode + " from " + source.name + "? Android will restart Saturn.",
        [
          { text: "Later", style: "cancel" },
          { text: "Install", onPress: () => void installUpdate() },
        ],
      );
  } catch (e) {
    next = Date.now() + (source.github ? 3600000 : 60000);
    patch({ message: String(e) });
  } finally {
    patch({ busy: false });
  }
}

export async function chooseUpdates(name?: string, github = false, nightly = false) {
  if (!native || status.busy) return;
  const machine = name ? getState().machines[name] : undefined;
  if (name && (!machine || machine.via)) return;
  const source = github
    ? { name: nightly ? "GitHub · Nightly" : "GitHub · Stable", url: repository, github: true, nightly }
    : machine
      ? { name: machine.pairing.name, url: machine.pairing.url }
      : undefined;
  patch({ busy: true });
  try {
    if (source) await SecureStore.setItemAsync(key, JSON.stringify(source));
    else await SecureStore.deleteItemAsync(key);
    patch({ source, ready: undefined, message: source ? "Waiting for connection" : "Off" });
    await native.clear();
    next = 0;
  } catch (e) {
    patch({ message: String(e) });
  } finally {
    patch({ busy: false });
  }
  await checkUpdates(true);
}

export async function startUpdates() {
  if (!installedBuild || started) return;
  started = true;
  try {
    const source = JSON.parse((await SecureStore.getItemAsync(key)) ?? "null");
    if (typeof source?.name === "string" && typeof source.url === "string") patch({ source, message: "Waiting for connection" });
  } catch {
    patch({ message: "Could not load update settings" });
  }
  const sync = () => void checkUpdates();
  subscribe(sync);
  AppState.addEventListener("change", (state) => {
    if (state === "background") void installWhenAway();
    else sync();
  });
  setInterval(sync, 60000);
  sync();
}
