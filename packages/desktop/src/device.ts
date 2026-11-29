import { createStore } from "solid-js/store";
import type { DeviceApps, DeviceList, Emulator, Snapshot } from "@saturn/protocol";
import { callOn, listen, machineOf, st, toast } from "./state.ts";
import { attach, refreshList, setHandoff, snap } from "./snapshots.ts";

interface DeviceStore {
  open: boolean;
  /** The machine whose emulators the pane shows: the one the session in front of you runs on. */
  machine: string | null;
  list: DeviceList | null;
  serial: string | null;
  /** The AVD being started. */
  starting: string | null;
  /** The screen as a data URL, and how it is turned. */
  frame: string | null;
  seq: number;
  width: number;
  height: number;
  rotation: number;
  error: string | null;
}

const [device, setDevice] = createStore<DeviceStore>({
  open: false,
  machine: null,
  list: null,
  serial: null,
  starting: null,
  frame: null,
  seq: 0,
  width: 0,
  height: 0,
  rotation: 0,
  error: null,
});
export { device };

const fail = (e: unknown) => toast(e instanceof Error ? e.message : String(e), "error");
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export const current = (): Emulator | null => device.list?.running.find((e) => e.serial === device.serial) ?? null;

/** The session that gets marked screenshots: the one in front of you. */
const target = (): string | null => (st.active && st.sessions[st.active] && !st.sessions[st.active]!.archived ? st.active : null);

let unlisten: (() => void) | null = null;
let ticker: ReturnType<typeof setInterval> | undefined;

export function openDevice(): void {
  setDevice({ open: true, machine: machineOf(st.active) });
  unlisten ??= listen("device.changed", () => void refresh());
  clearInterval(ticker);
  ticker = setInterval(() => void refresh(), 5000);
  void refresh();
}

export function closeDevice(): void {
  clearInterval(ticker);
  unlisten?.();
  unlisten = null;
  setDevice({ open: false, serial: null, frame: null, seq: 0, error: null });
}

export const toggleDevice = (): void => (device.open ? closeDevice() : openDevice());

/** Follows the session in front of you to its machine. */
export function follow(machine: string | null): void {
  if (machine === device.machine) return;
  setDevice({ machine, list: null, serial: null, frame: null, seq: 0, error: null });
  void refresh();
}

export async function refresh(): Promise<void> {
  const m = device.machine;
  try {
    const list = await callOn(m, "device.list", {});
    if (device.machine !== m || !device.open) return;
    const keep = list.running.some((e) => e.serial === device.serial && e.viewable);
    const pick = keep ? device.serial : (list.running.find((e) => e.viewable)?.serial ?? null);
    setDevice({ list, ...(pick !== device.serial ? { serial: pick, frame: null, seq: 0, error: null } : {}) });
  } catch (e) {
    if (device.machine === m) setDevice("error", e instanceof Error ? e.message : String(e));
  }
}

export function choose(serial: string): void {
  if (serial !== device.serial) setDevice({ serial, frame: null, seq: 0, error: null });
}

export async function start(avd: string): Promise<void> {
  if (device.starting) return;
  setDevice({ starting: avd, error: null });
  try {
    const e = await callOn(device.machine, "device.start", { avd });
    await refresh();
    choose(e.serial);
  } catch (e) {
    fail(e);
  } finally {
    setDevice("starting", null);
  }
}

export async function stop(): Promise<void> {
  const serial = device.serial;
  if (!serial) return;
  setDevice({ serial: null, frame: null, seq: 0 });
  try {
    await callOn(device.machine, "device.stop", { serial });
  } catch (e) {
    fail(e);
  }
  await refresh();
}

/** An emulator someone started without gRPC, started again so the pane can show it. */
export async function restart(e: Emulator): Promise<void> {
  try {
    await callOn(device.machine, "device.stop", { serial: e.serial });
  } catch (err) {
    return fail(err);
  }
  await start(e.avd);
}

/**
 * Asks for pictures of the screen one at a time while the pane shows this emulator. Each request waits for the
 * screen to change, so a still screen costs nothing.
 */
export async function watch(serial: string, width: () => number, alive: () => boolean): Promise<void> {
  const m = device.machine;
  const on = () => alive() && device.open && device.serial === serial && device.machine === m;
  while (on()) {
    try {
      const f = await callOn(m, "device.frame", { serial, width: width(), after: device.seq });
      if (!on()) return;
      if (f) setDevice({ frame: `data:image/jpeg;base64,${f.data}`, seq: f.seq, width: f.width, height: f.height, rotation: f.rotation, error: null });
    } catch (e) {
      if (!on()) return;
      setDevice({ error: e instanceof Error ? e.message : String(e), seq: 0 });
      await sleep(1500);
      await refresh();
    }
  }
}

let chain: Promise<void> = Promise.resolve();
/** Input goes out in order, one request at a time. */
const queue = (f: () => Promise<unknown>): void => {
  chain = chain.then(f).then(
    () => {},
    (e: unknown) => fail(e),
  );
};

export function touch(x: number, y: number, down: boolean): void {
  const serial = device.serial;
  if (serial) queue(() => callOn(device.machine, "device.touch", { serial, x, y, down }));
}

let moving: { x: number; y: number } | null = null;
/** A drag sends only the newest point while the last one is still on its way. */
export function drag(x: number, y: number): void {
  const queued = moving !== null;
  moving = { x, y };
  if (queued) return;
  const serial = device.serial;
  if (!serial) return;
  queue(() => {
    const p = moving!;
    moving = null;
    return callOn(device.machine, "device.touch", { serial, x: p.x, y: p.y, down: true });
  });
}

let scroll = 0;
let scrollAt = { x: 0.5, y: 0.5 };
export function wheel(x: number, y: number, dy: number): void {
  const queued = scroll !== 0;
  scroll += dy;
  scrollAt = { x, y };
  if (queued) return;
  const serial = device.serial;
  if (!serial) return;
  queue(() => {
    const d = scroll;
    scroll = 0;
    return d ? callOn(device.machine, "device.wheel", { serial, x: scrollAt.x, y: scrollAt.y, dy: d }) : Promise.resolve();
  });
}

let typed = "";
let typing: ReturnType<typeof setTimeout> | undefined;
function flush(): void {
  clearTimeout(typing);
  const text = typed;
  typed = "";
  const serial = device.serial;
  if (text && serial) queue(() => callOn(device.machine, "device.key", { serial, text }));
}

/** Letters wait a moment so a word goes as one request; adb takes a while per call. */
export function type(text: string): void {
  typed += text;
  clearTimeout(typing);
  typing = setTimeout(flush, 150);
}

export function key(name: string): void {
  flush();
  const serial = device.serial;
  if (serial) queue(() => callOn(device.machine, "device.key", { serial, key: name }));
}

export function rotate(): void {
  const serial = device.serial;
  if (serial) queue(() => callOn(device.machine, "device.rotate", { serial }));
}

export async function apps(): Promise<DeviceApps | null> {
  const serial = device.serial;
  if (!serial) return null;
  const session = target();
  return callOn(device.machine, "device.apps", { serial, ...(session && machineOf(session) === device.machine ? { session } : {}) });
}

export async function launch(pkg: string): Promise<void> {
  const serial = device.serial;
  if (!serial) return;
  try {
    await callOn(device.machine, "device.launch", { serial, package: pkg });
  } catch (e) {
    fail(e);
  }
}

export async function install(path: string, pkg?: string): Promise<void> {
  const serial = device.serial;
  if (!serial) return;
  toast(`Installing ${path.split("/").pop()}…`);
  try {
    await callOn(device.machine, "device.install", { serial, path, ...(pkg ? { package: pkg } : {}) });
    toast("Installed");
  } catch (e) {
    fail(e);
  }
}

/** The full-size screen as PNG, for marking up. */
export async function shot(): Promise<{ url: string; width: number; height: number } | null> {
  const serial = device.serial;
  if (!serial) return null;
  const s = await callOn(device.machine, "device.shot", { serial });
  return { url: `data:image/png;base64,${s.data}`, width: s.width, height: s.height };
}

const CHUNK = 3 << 20;

async function base64(blob: Blob): Promise<string[]> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  const out: string[] = [];
  for (let i = 0; i < bytes.length; i += CHUNK) {
    let bin = "";
    const part = bytes.subarray(i, i + CHUNK);
    for (let j = 0; j < part.length; j += 0x8000) bin += String.fromCharCode(...part.subarray(j, j + 0x8000));
    out.push(btoa(bin));
  }
  return out;
}

/** Where the emulator is and how the agent reaches it, so it can look again or act on it. */
function about(e: Emulator, note: string): { chat: string; line: string } {
  const t = note.trim();
  const n = t && !/[.!?:]$/.test(t) ? `${t}.` : t;
  const what = `Screenshot of the Android emulator ${e.title} (\`${e.serial}\`); reach it with \`adb -s ${e.serial}\`.`;
  const chat = `${n ? `${n}\n\n` : ""}${what}\n`;
  const line = `${n ? `${n} ` : ""}Screenshot of the Android emulator ${e.title} (adb -s ${e.serial}):`;
  return { chat, line };
}

/** Saves a marked-up screenshot with the session's snapshots and hands it to the session. */
export async function send(png: Blob, note: string): Promise<boolean> {
  const sid = target();
  const e = current();
  if (!sid) {
    toast("Open a session to hand it the screenshot", "error");
    return false;
  }
  if (!e) return false;
  try {
    const name = `emulator-${new Date().toISOString().replace(/[:.]/g, "-")}.png`;
    const parts = await base64(png);
    let made: Snapshot | null = null;
    for (const [i, data] of parts.entries())
      made = await callOn(machineOf(sid), "snapshots.write", { session: sid, name, data, ...(i ? { append: true } : {}) });
    if (snap.sid === sid) await refreshList();
    await attach(sid, made!, about(e, note));
    toast("Handed the screenshot to the session");
    return true;
  } catch (err) {
    fail(err);
    return false;
  }
}

/** Tells the session which emulator is open, so the agent works on the one you watch. */
export async function introduce(): Promise<void> {
  const sid = target();
  const e = current();
  if (!sid || !e) return toast("Open a session first", "error");
  const text = `The Android emulator ${e.title} is running as ${e.serial}; use \`adb -s ${e.serial}\` for it. I can see its screen.`;
  if (st.sessions[sid]?.view === "chat") setHandoff({ sid, files: [], text });
  else await callOn(machineOf(sid), "pty.input", { id: sid, data: `${text.replaceAll("`", "")} ` });
}
