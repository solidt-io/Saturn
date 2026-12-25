// Isolate the native module mocks and WebSocket counter from other Bun suites.
import { mock, expect } from "bun:test";
import { readToken } from "../../tests/saturnd.ts";

let change;
const pairing = { name: "home", token: readToken(process.env.SATURN_HOME), url: process.argv[2] };
mock.module("expo-secure-store", () => ({
  getItemAsync: async () => JSON.stringify([pairing]),
  setItemAsync: async (_, value) => expect(JSON.parse(value)).toEqual([]),
}));
mock.module("react-native", () => ({
  AppState: {
    addEventListener: (_, listener) => {
      change = listener;
    },
  },
}));
let connections = 0;
let socket;
globalThis.WebSocket = class extends WebSocket {
  constructor(url) {
    super(url);
    socket = this;
    connections++;
  }
};
const { getState, start, call, unpair } = await import("./src/store.ts");
const remote = "home › desk";
async function check(count) {
  for (let i = 0; i < 100 && !getState().machines[remote]?.hello; i++) await Bun.sleep(20);
  const m = getState().machines[remote];
  expect(m.hello).toBeTruthy();
  expect(m.pairing.token).toBe("");
  expect(await call(remote, "hello", {})).toEqual(m.hello);
  expect(connections).toBe(count);
}
await start();
await check(1);
// Drop just the upstream. The handset must never forward writes to a lost
// session or open a second socket while it waits for the Hub.
const route = (online) => socket.onmessage({ data: JSON.stringify({ event: "hub.connection", data: { name: "desk", online } }) });
route(false);
expect(getState().machines[remote].conn).toBe("closed");
await expect(call(remote, "chat.send", { id: "missing", text: "do not send" })).rejects.toThrow("offline");
expect(await call("home", "hub.history.list", { name: "desk" })).toEqual([]);
route(true);
await check(1);
const mobileBoard = await call("home", "hub.issues", {
  action: "save",
  issue: { id: 0, version: 0, title: "Phone ticket", body: "", stage: "ready", labels: ["mobile"], assignee: "", priority: "high" },
});
const ticket = mobileBoard.issues[0];
await call("home", "hub.issues", { action: "comment", issue: ticket.id, body: "Reviewed from mobile" });
const updatedBoard = await call("home", "hub.issues", { action: "save", issue: { ...ticket, stage: "doing" } });
expect(updatedBoard.issues[0].stage).toBe("doing");
expect(connections).toBe(1);
const projectId = getState().machines[remote].projects.find((p) => p.name === "Demo").id;
await call(remote, "design.save", {
  projectId,
  version: 0,
  strokes: [
    [
      [80, 50],
      [150, 70],
    ],
  ],
});
change("background");
expect(getState().machines[remote]).toBeUndefined();
change("active");
await check(2);
const afterResume = connections;
expect((await call("home", "hub.issues", { action: "thread", issue: ticket.id })).comments[0].body).toBe("Reviewed from mobile");
expect((await call(remote, "design.read", { projectId })).version).toBe(1);
const note = await call(remote, "design.save", { projectId, version: 1, purposes: { submit: "Save changes" } });
expect(note.strokes).toEqual([
  [
    [80, 50],
    [150, 70],
  ],
]);
expect(await call(remote, "design.read", { projectId, version: note.version })).toBeNull();
await expect(call(remote, "design.save", { projectId, version: 1, purposes: {} })).rejects.toThrow(/changed/);
expect((await call(remote, "design.read", { projectId })).purposes.submit).toBe("Save changes");
expect(await call(remote, "design.history", {projectId})).toEqual([1]);
expect((await call(remote, "design.read", {projectId,revision:1})).strokes).toEqual(note.strokes);
expect(Array.isArray(await call(remote, "usage.spend", {since:0}))).toBe(true);
expect(Array.isArray((await call(remote, "usage.get", {refresh:false})).plans)).toBe(true);
expect(connections).toBe(afterResume);
await unpair("home");
expect(getState().machines).toEqual({});
