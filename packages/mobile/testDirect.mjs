import { mock, expect } from "bun:test";

const machines = {
  hub: { pairing: { name: "hub", url: "wss://private.example", token: "secret" }, hello: {}, conn: "open" },
  other: { pairing: { name: "other", url: "ws://lan", token: "another" }, hello: {}, conn: "open" },
  desk: { pairing: { name: "desk" }, via: { hub: "hub" }, conn: "open" },
};
let saved,
  permitted = false,
  change,
  update,
  status = "Off",
  notify;
const starts = [],
  calls = [];
const native = {
  blocked: () => (permitted ? [] : ["Saturn"]),
  endpoints: () => ({}),
  setForeground() {},
  setPreviews() {},
  unregister() {},
  startHub(...params) {
    starts.push(params);
    status = "Connected";
    notify();
  },
  stopHub() {
    status = "Off";
    notify();
  },
  testHub() {
    calls.push("testHub");
    return true;
  },
  hubStatus: () => status,
  addListener(event, callback) {
    if (event === "hubStatus") notify = callback;
  },
};
mock.module("expo", () => ({ requireOptionalNativeModule: () => native }));
const app = {
  currentState: "active",
  addEventListener(_, cb) {
    change = cb;
  },
};
mock.module("react-native", () => ({
  Platform: { OS: "android", Version: 35 },
  AppState: app,
  PermissionsAndroid: { PERMISSIONS: {}, RESULTS: { GRANTED: "ok" }, request: async () => (permitted ? "ok" : "denied") },
}));
mock.module("expo-secure-store", () => ({
  getItemAsync: async () => saved,
  setItemAsync: async (_, value) => {
    saved = value;
  },
}));
mock.module("./src/store.ts", () => ({
  getState: () => ({ loaded: true, machines }),
  subscribe: (cb) => {
    update = cb;
  },
  call: async (_, method) => calls.push(method),
  unpair: async (name) => {
    delete machines[name];
    update();
  },
}));
const { startPush, setPush, pushState, pushSummary, sendTest, forget } = await import("./src/push.ts");
await startPush();
await expect(setPush({ on: true, hub: "desk" })).rejects.toThrow("paired Hub");
await expect(setPush({ on: true, hub: "hub" })).rejects.toThrow("Android");
expect(starts).toHaveLength(0);
permitted = true;
await setPush({ on: true, hub: "hub" });
expect(starts).toEqual([["hub", "wss://private.example", "secret", true, true, false]]);
expect(saved).not.toContain("secret");
expect(pushSummary(pushState())).toBe("Connected");
app.currentState = "background";
change("background");
machines.hub.conn = "closed";
update();
expect(status).toBe("Connected");
app.currentState = "active";
change("active");
expect(starts).toHaveLength(1);
await sendTest("hub");
expect(calls).toEqual(["testHub"]);
await setPush({ hub: "other", approvals: false, previews: true });
expect(starts.at(-1)).toEqual(["other", "ws://lan", "another", false, true, true]);
await forget("other");
expect(status).toBe("Off");
expect(pushState().settings.on).toBe(false);
expect(calls).toEqual(["testHub"]);
