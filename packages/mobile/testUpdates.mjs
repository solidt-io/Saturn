import { mock, expect } from "bun:test";
let saved,
  check,
  installed = 0,
  alerts = 0,
  failed = false;
const calls = [];
const hub = { pairing: { name: "hub", url: "ws://hub", token: "not-a-setting" }, conn: "open" };
const machines = { hub, via: { ...hub, via: { hub: "hub", environment: "via" } } };
const release = { versionCode: 3, size: 524291, sha256: "a".repeat(64) };
let attempted = false,
  onState,
  automatic = 0;
const appState = {
  currentState: "active",
  addEventListener: (_, f) => {
    onState = f;
  },
};
let partial = 0, interrupt = true;
const native = {
  attempted: () => attempted,
  allowAutomatic: () => true,
  automatic: async () => {
    attempted = true;
    automatic++;
  },
  installed: () => 2,
  begin: async () => partial,
  clear: async () => { partial = 0; },
  append: async (offset, data) => (partial = offset + data.length),
  finish: async (hash, v) => {
    expect(hash).toBe(release.sha256);
    expect(v).toBe(3);
    if (failed) throw Error("Signature mismatch");
  },
  install: async () => {
    installed++;
    return true;
  },
};
mock.module("expo", () => ({ requireOptionalNativeModule: () => native }));
mock.module("react-native", () => ({ Platform: { OS: "android", Version: 35 }, AppState: appState, Alert: { alert: () => alerts++ } }));
mock.module("expo-secure-store", () => ({
  getItemAsync: async () => saved,
  setItemAsync: async (_, v) => {
    saved = v;
  },
  deleteItemAsync: async () => {
    saved = undefined;
  },
}));
mock.module("./src/store.ts", () => ({
  getState: () => ({ machines }),
  subscribe: (f) => {
    check = f;
  },
  call: async (name, method, p) => {
    expect(name).toBe("hub");
    calls.push(method);
    if (method === "android.latest") return { ...release };
    if (interrupt && p.offset) throw Error("offline");
    return "a".repeat(p.offset === 0 ? 524288 : 3);
  },
}));
const { setAutomatic, startUpdates, checkUpdates, chooseUpdates, installUpdate, updateState } = await import("./src/updates.ts");
await startUpdates();
await chooseUpdates("via");
expect(calls).toHaveLength(0);
hub.conn = "closed";
await chooseUpdates("hub");
expect(saved).not.toContain("not-a-setting");
hub.conn = "open";
check();
await Bun.sleep(10);
expect(calls).toEqual(["android.latest", "android.read", "android.read"]);
expect(partial).toBe(524288);
expect(updateState().ready).toBeUndefined();
interrupt = false;
await checkUpdates(true);
expect(calls.slice(3)).toEqual(["android.latest", "android.read"]);
expect(installed).toBe(0);
expect(alerts).toBe(1);
await installUpdate();
expect(installed).toBe(1);
release.versionCode = 2;
await checkUpdates(true);
expect(updateState().ready).toBeUndefined();
release.versionCode = 3;
failed = true;
await checkUpdates(true);
expect(updateState().message).toContain("Signature mismatch");
expect(partial).toBe(0);
await installUpdate();
expect(installed).toBe(1);
failed = false;
await setAutomatic(true);
await checkUpdates(true);
expect(automatic).toBe(0);
expect(alerts).toBe(1);
appState.currentState = "background";
onState("background");
await Bun.sleep(5);
expect(automatic).toBe(1);
onState("background");
await Bun.sleep(5);
expect(automatic).toBe(1);
await chooseUpdates();
expect(saved).toBeUndefined();
process.exit(0);
