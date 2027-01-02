import { drawTools } from "./drawTools.ts";
import { setReview } from "./browser.ts";
import { createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import type { Snapshot } from "@saturn/protocol";
import { prefs } from "./prefs.ts";
import { type CaptureCheck, type CaptureFile, type CaptureWindow, type DrawTool, callOn, machineOf, st, toast } from "./state.ts";

/** One piece of a recording per request, well under saturnd's message limit once it is base64. */
const CHUNK = 4 << 20;
const PEN = { thin: 2, medium: 4, thick: 8 };
import { colors as COLORS } from "./recording.ts";
import { setPref } from "./prefs.ts";
export { COLORS };

interface SnapState {
  /** The session the bar captures for; its snapshots go to that session's tmp folder. */
  sid: string | null;
  target: string | null;
  windows: CaptureWindow[];
  check: CaptureCheck | null;
  shortcuts: string | null;
  requesting: boolean;
  draw: boolean;
  tool: DrawTool;
  recording: number | null;
  starting: number;
  microphone: boolean;
  stopNotice: string | null;
  countdown: number;
  working: string | null;
  list: Snapshot[];
}

const [snap, setSnap] = createStore<SnapState>({
  sid: null,
  target: null,
  windows: [],
  check: null,
  shortcuts: null,
  requesting: false,
  draw: false,
  tool: "pen",
  recording: null,
  starting: 0,
  microphone: false,
  stopNotice: null,
  countdown: 0,
  working: null,
  list: [],
});
export { snap };

const [now, setNow] = createSignal(Date.now());
export const elapsed = (): number => (snap.recording ? Math.max(0, Math.floor((now() - snap.recording) / 1000)) : 0);

export function toggleMicrophone() {
  if (!snap.recording && !snap.working) setSnap("microphone", !snap.microphone);
}

export const dismissStopNotice = () => setSnap("stopNotice", null);

function notifyRecording(message: string) {
  // A system notification can reach someone drawing outside the Saturn window.
  try {
    if (typeof Notification !== "undefined" && Notification.permission === "granted") {
      new Notification("Saturn", { body: message, tag: "saturn-recording", silent: true });
    }
  } catch {
    // The in-app banner also works without a desktop notification service.
  }
}

function automaticStop(reason: string) {
  const message = "Recording stopped " + reason;
  setSnap("stopNotice", message);
  notifyRecording(message);
  void stopRecording(false, true);
}

/** Pictures taken in this window, so the bar can show them without asking saturnd again. */
const thumbs = new Map<string, string>();
export const thumbOf = (s: Snapshot): string | undefined => thumbs.get(`${snap.sid}:${s.name}`);

const host = () => window.saturnHost?.capture;
export const canCapture = (): boolean => !!host();

const fail = (e: unknown) => toast(e instanceof Error ? e.message : String(e), "error");

let unlisten: (() => void) | null = null;
let ticker: ReturnType<typeof setInterval> | undefined;

export async function refreshList(): Promise<void> {
  const sid = snap.sid;
  if (!sid) return;
  const list = await callOn(machineOf(sid), "snapshots.list", { session: sid });
  if (snap.sid === sid) setSnap("list", list);
}

export async function refreshWindows(): Promise<void> {
  const h = host();
  if (!h || !snap.check?.screenshot) return;
  try {
    const w = await h.windows();
    setSnap("windows", w);
    if (snap.target && !w.some((x) => x.id === snap.target)) setSnap({ target: null, draw: false });
  } catch (e) {
    fail(e);
  }
}

let shortcutRequest = 0;
export async function globalControls(enabled: boolean): Promise<void> {
  const h = host();
  if (!h) return;
  const request = ++shortcutRequest;
  setSnap({ requesting: enabled, shortcuts: null });
  try {
    const description = await h.globalControls(enabled);
    if (request === shortcutRequest) setSnap("shortcuts", description);
  } catch (e) {
    if (request === shortcutRequest) fail(e);
  } finally {
    if (request === shortcutRequest) setSnap("requesting", false);
  }
}

export async function openSnapshots(sid: string): Promise<void> {
  const h = host();
  if (!h) return toast("Snapshots work in the Saturn desktop app", "error");
  if (snap.recording || snap.working) return toast("Finish the current capture first");
  if (snap.sid && snap.sid !== sid) await closeSnapshots();
  setSnap({ sid, list: [] });
  unlisten ??= h.on((e) => {
    if (e.event === "shortcutsChanged" && snap.shortcuts) setSnap("shortcuts", e.description ?? null);
    if (e.event === "shortcutsClosed" && snap.shortcuts) {
      setSnap("shortcuts", null);
      toast("Global controls disconnected. Use the recording toolbar.");
    }
    if (e.event === "toggleDraw" && snap.shortcuts && snap.target && !snap.working) setDraw(!snap.draw);
    if (e.event === "toolbarError") toast("Recording toolbar unavailable. Use Snapshots to stop.", "error");
    if (e.event === "stop") void stopRecording();
    if (e.event === "unexpected" && snap.recording) automaticStop("because the recorder exited. Check Snapshots before sharing.");
    if (e.event === "record") void record();
    if (e.event === "mic") toggleMicrophone();
    if (e.event === "cancel") cancelStart();
    if (e.event.startsWith("color:") && COLORS.includes(e.event.slice(6))) void setPref({ snap_color: e.event.slice(6) }).catch(fail);
    if (e.event === "interact") setDraw(false);
    if (e.event === "undo" || e.event === "clear") overlayCommand(e.event);
    if (e.event === "closeToolbar" && !snap.recording && !snap.working) void closeSnapshots();
    for (const { id: tool } of drawTools) {
      if (e.event === "tool:" + tool) setTool(tool);
    }
    if (e.event === "escape") setDraw(false);
    if (e.event === "moved" && snap.recording) {
      automaticStop("because the window moved. Review the recording before sharing.");
    }
    if (e.event === "gone" || e.event === "closed") {
      if (snap.recording) automaticStop("because the capture target closed or disappeared.");
      setSnap({ target: null, draw: false });
      if (e.event === "gone") toast("The capture target is no longer available");
      void refreshWindows();
    }
  });
  try {
    setSnap("check", await h.check());
    await Promise.all([refreshWindows(), refreshList()]);
  } catch (e) {
    fail(e);
  }
}

export async function closeSnapshots(): Promise<void> {
  if (snap.shortcuts || snap.requesting) void globalControls(false);
  cancelStart();
  if (snap.recording) await stopRecording(false, true);
  setSnap({ sid: null, target: null, draw: false, microphone: false, list: [] });
  await host()
    ?.overlay(null)
    .catch(() => {});
}

export const toggleSnapshots = (sid: string | null | undefined): Promise<void> =>
  snap.recording ? Promise.resolve(toast("Stop or discard the current recording first")) : snap.sid && snap.sid === sid ? closeSnapshots() : sid ? openSnapshots(sid) : Promise.resolve();

const settings = () => ({ draw: snap.draw, tool: snap.tool, color: prefs().snap_color, width: PEN[prefs().snap_pen] });
export const pushDraw = (): Promise<void> => (snap.target ? (host()?.draw(settings()) ?? Promise.resolve()) : Promise.resolve());

export async function pickWindow(id: string | null): Promise<void> {
  const h = host();
  if (!h || id === snap.target) return;
  if (snap.recording) return toast("Stop the recording before you switch capture targets", "error");
  setSnap({ target: id, draw: false });
  setSnap("working", id ? "Placing the overlay…" : null);
  try {
    await h.overlay(id);
    if (id) await pushDraw();
  } catch (e) {
    setSnap("target", null);
    fail(e);
  } finally {
    setSnap("working", null);
  }
}

export function setDraw(on: boolean): void {
  if (!snap.target) return;
  setSnap("draw", on);
  void pushDraw().catch((error) => { setSnap("draw", false); fail(error); });
}

export function setTool(t: DrawTool): void {
  setSnap("tool", t);
  if (snap.target) setDraw(true);
}

export const overlayCommand = (cmd: "clear" | "undo"): void => void host()?.command(cmd).catch(fail);

function bytesOf(b64: string): Uint8Array<ArrayBuffer> {
  return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
}

/** Sends a capture from the desktop to the session's machine in pieces, then drops the desktop's copy. */
export async function upload(sid: string, f: CaptureFile, discard = true, marks?: number[]): Promise<Snapshot> {
  const h = host()!;
  const m = machineOf(sid);
  let made: Snapshot | null = null;
  const parts: Uint8Array<ArrayBuffer>[] = [];
  for (let offset = 0; ; offset += CHUNK) {
    const piece = await h.read(f.file, offset, CHUNK);
    const eof = piece.eof || offset + CHUNK >= f.size;
    made = await callOn(m, "snapshots.write", {
      session: sid, name: f.file, data: piece.data, offset, eof,
      ...(offset ? { append: true } : {}),
      ...(eof && marks?.length ? { marks } : {}),
    });
    if (f.kind === "image") parts.push(bytesOf(piece.data));
    if (eof) break;
  }
  for (const [index, drawing] of (f.drawings ?? []).entries()) {
    if (!drawing.file) continue;
    const piece = await h.read(drawing.file, 0, CHUNK);
    if (!piece.eof) continue; // use the MP4 timestamp for unusually large grabs
    try {
      await callOn(m, "snapshots.drawing", { session: sid, name: f.file, data: piece.data, drawingIndex: index });
    } catch (error) {
      // Older remote machines can still sample the MP4 using the timestamps.
      if (error instanceof Error && /unknown method.*snapshots\.drawing/i.test(error.message)) break;
      throw error;
    }
  }
  if (discard) await h.discard(f.file).catch(() => {});
  if (f.kind === "image") thumbs.set(`${sid}:${f.file}`, URL.createObjectURL(new Blob(parts, { type: "image/png" })));
  return made!;
}

type Delivery = { microphone: boolean; marks: number[]; send: boolean; keepOnly: boolean };
type PendingCapture = { file: CaptureFile; machine: string | null; delivery?: Delivery; expires: number; timer: ReturnType<typeof setTimeout> };
const [pending, setPending] = createSignal(new Map<string, PendingCapture>());
export const pendingCapture = () => snap.sid ? pending().get(snap.sid) : undefined;

function takePending(sid: string) {
  const item = pending().get(sid);
  if (item) {
    clearTimeout(item.timer);
    const next = new Map(pending());
    next.delete(sid);
    setPending(next);
  }
  return item;
}

export function discardPending(sid = snap.sid) {
  const item = sid && takePending(sid);
  if (item) void host()?.discard(item.file.file).catch(fail);
}

export async function retryCapture() {
  const sid = snap.sid;
  if (!sid || snap.working) return;
  const item = pending().get(sid);
  if (!item) return;
  if (!st.sessions[sid] || machineOf(sid) !== item.machine) return toast("Reconnect to the original session first", "error");
  takePending(sid);
  await keep(item.file, sid, item.delivery, item.machine, item.expires).catch(fail);
}

async function keep(f: CaptureFile, sid: string, delivery?: Delivery, machine = machineOf(sid), expires = Date.now() + 900000): Promise<void> {
  setSnap("working", f.kind === "video" ? "Saving the recording…" : "Saving…");
  try {
    let saved: Snapshot;
    try {
      if (!st.sessions[sid] || machine !== machineOf(sid)) throw new Error("Reconnect to the original session first");
      saved = await upload(sid, f, true, delivery?.marks);
    } catch (error) {
      // Only retry the upload. A lost reply to snapshots.send may mean the agent already received it.
      const timer = setTimeout(() => discardPending(sid), Math.max(0, expires - Date.now()));
      setPending(new Map(pending()).set(sid, { file: f, machine, delivery, expires, timer }));
      throw error;
    }
    if (snap.sid === sid) await refreshList().catch(fail);
    if (machine !== machineOf(sid)) return toast("Capture saved on the original machine. Reconnect before sending.", "error");
    if (delivery?.send && !delivery.keepOnly) await sendRecording(sid, saved.name, delivery.microphone, delivery.marks);
    else if (prefs().snap_after === "attach" && !delivery?.keepOnly) await attach(sid, saved);
  } finally {
    setSnap("working", null);
  }
}

export async function shoot(region = false): Promise<void> {
  const h = host();
  const target = region ? "region" : snap.target;
  const sid = snap.sid;
  if (!sid || pendingCapture() || snap.recording || !h || !target || snap.countdown || snap.working) return;
  try {
    for (let n = Math.max(0, Math.min(10, prefs().snap_delay)); n > 0; n--) {
      setSnap("countdown", n);
      await new Promise((r) => setTimeout(r, 1000));
    }
    setSnap("countdown", 0);
    setSnap("working", "Taking screenshot…");
    const file = await h.shoot(target);
    if (st.sessions[sid]?.view === "chat" && prefs().snap_after === "attach") {
      try {
        const parts = [];
        for (let offset = 0; ; offset += CHUNK) {
          const piece = await h.read(file.file, offset, CHUNK);
          parts.push(bytesOf(piece.data));
          if (piece.eof) break;
        }
        setReview({desktop:true, target:{sid,id:0,batch:true,machine:machineOf(sid)}, picks:[], screenshot:new Blob(parts,{type:"image/png"})});
      } finally { await h.discard(file.file); }
    } else await keep(file, sid);
  } catch (e) {
    setSnap("countdown", 0);
    fail(e);
  } finally { setSnap("working", null); }
}

let destination: { machine: string | null; sid: string; microphone: boolean; send: boolean } | null = null;

export async function sendRecording(sid: string, name: string, microphone: boolean, marks: number[] = []): Promise<void> {
  setSnap("working", "Preparing recording for agent…");
  try {
    const machine = machineOf(sid);
    await callOn(machine, "snapshots.send", { session: sid, name, microphone, marks, language: prefs().speech_language });
    toast("Frames sent to chat. Original saved in Snapshots.");
  } catch (e) {
    fail(e);
  } finally {
    setSnap("working", null);
  }
}

export function cancelStart() {
  setSnap("starting", 0);
}

export async function record(): Promise<void> {
  const h = host();
  const { target, sid, microphone } = snap;
  if (!sid || pendingCapture() || !h || !target || snap.recording || snap.countdown || snap.working) return;
  const send = st.sessions[sid]?.view === "chat";
  setSnap("working", "Starting recording…");
  try {
    const machine = machineOf(sid);
    for (let seconds = 3; seconds; seconds--) {
      setSnap("starting", seconds);
      await new Promise(resolve => setTimeout(resolve, 1000));
      if (!snap.starting || snap.sid !== sid || snap.target !== target) return;
    }
    setSnap("starting", 0);
    await h.record(target, prefs().snap_fps, microphone);
    if (snap.sid !== sid || snap.target !== target) {
      const file = await h.stop();
      await h.discard(file.file);
      return;
    }
    destination = { machine, sid, microphone, send };
    const start = Date.now();
    setNow(start);
    setSnap({ recording: start, stopNotice: null });
    ticker = setInterval(() => setNow(Date.now()), 500);
  } catch (e) {
    setSnap("draw", false);
    fail(e);
  } finally {
    setSnap("starting", 0);
    setSnap("working", null);
  }
}

export async function stopRecording(discard = false, keepOnly = false): Promise<void> {
  const h = host();
  const dest = destination;
  if (!dest || !h || !snap.recording) return;
  destination = null;
  setSnap("working", "Stopping recording…");
  clearInterval(ticker);
  setSnap({ recording: null, draw: false, microphone: false });
  try {
    const file = await h.stop();
    if (discard) {
      await h.discard(file.file);
      toast("Recording discarded");
    } else {
      await keep(file, dest.sid, { ...dest, keepOnly, marks: file.drawings?.map(d => d.ms) ?? [] }, dest.machine);
    }
  } catch (e) {
    fail(e);
  } finally {
    setSnap("working", null);
  }
}

const quote = (path: string): string => (/^[\w@%+=:,./-]+$/.test(path) ? path : `'${path.replaceAll("'", `'\\''`)}'`);

/** What the bar hands a chat's composer: pictures as images, recordings as their path. */
export const [handoff, setHandoff] = createSignal<{ sid: string; files: File[]; text: string } | null>(null);

/** A picture goes into a chat message as an image; anything else, or any snapshot for a terminal, goes as its path. */
export async function attach(sid: string, s: Snapshot, note?: { chat: string; line: string }): Promise<void> {
  const chat = st.sessions[sid]?.view === "chat";
  if (chat && s.kind === "image") {
    const img = await callOn(machineOf(sid), "snapshots.read", { session: sid, name: s.name });
    setHandoff({ sid, files: [new File([bytesOf(img.data)], s.name, { type: img.mediaType })], text: note?.chat ?? "" });
    return;
  }
  await pastePath(sid, s, note?.line);
}

/** A terminal gets one line, so the agent in it doesn't take a newline as Enter. */
export async function pastePath(sid: string, s: Snapshot, note?: string): Promise<void> {
  const lead = note ? `${note.replace(/\s+/g, " ").trim()} ` : "";
  if (st.sessions[sid]?.view === "chat") setHandoff({ sid, files: [], text: `${lead}${s.path}` });
  else await callOn(machineOf(sid), "pty.input", { id: sid, data: `${lead}${quote(s.path)} ` });
}

export async function removeSnapshot(s: Snapshot): Promise<void> {
  const sid = snap.sid;
  if (!sid) return;
  try {
    await callOn(machineOf(sid), "snapshots.remove", { session: sid, name: s.name });
    const key = `${sid}:${s.name}`;
    const url = thumbs.get(key);
    if (url) URL.revokeObjectURL(url);
    thumbs.delete(key);
    await refreshList();
  } catch (e) {
    fail(e);
  }
}

/** An earlier picture of this session, fetched to show it large. */
export async function imageUrl(s: Snapshot): Promise<string> {
  const have = thumbOf(s);
  if (have) return have;
  const sid = snap.sid!;
  const img = await callOn(machineOf(sid), "snapshots.read", { session: sid, name: s.name });
  const url = URL.createObjectURL(new Blob([bytesOf(img.data)], { type: img.mediaType }));
  thumbs.set(`${sid}:${s.name}`, url);
  return url;
}
