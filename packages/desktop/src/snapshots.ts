import { createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import type { Snapshot } from "@saturn/protocol";
import { prefs } from "./prefs.ts";
import { type CaptureCheck, type CaptureFile, type CaptureWindow, type DrawTool, callOn, machineOf, st, toast } from "./state.ts";

/** One piece of a recording per request, well under saturnd's message limit once it is base64. */
const CHUNK = 4 << 20;
const PEN = { thin: 2, medium: 4, thick: 8 };
export const COLORS = ["#ff3b30", "#ffcc00", "#0a84ff", "#30d158"];

interface SnapState {
  /** The session the bar captures for; its snapshots go to that session's tmp folder. */
  sid: string | null;
  target: string | null;
  windows: CaptureWindow[];
  check: CaptureCheck | null;
  draw: boolean;
  tool: DrawTool;
  recording: number | null;
  countdown: number;
  working: string | null;
  list: Snapshot[];
}

const [snap, setSnap] = createStore<SnapState>({
  sid: null,
  target: null,
  windows: [],
  check: null,
  draw: false,
  tool: "pen",
  recording: null,
  countdown: 0,
  working: null,
  list: [],
});
export { snap };

const [now, setNow] = createSignal(Date.now());
export const elapsed = (): number => (snap.recording ? Math.max(0, Math.floor((now() - snap.recording) / 1000)) : 0);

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

export async function openSnapshots(sid: string): Promise<void> {
  const h = host();
  if (!h) return toast("Snapshots work in the Saturn desktop app", "error");
  if (snap.sid && snap.sid !== sid) await closeSnapshots();
  setSnap({ sid, list: [] });
  unlisten ??= h.on((e) => {
    if (e.event === "escape") setDraw(false);
    if (e.event === "gone" || e.event === "closed") {
      setSnap({ target: null, draw: false });
      if (e.event === "gone") toast("The window you were capturing closed");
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
  if (snap.recording) await stopRecording();
  setSnap({ sid: null, target: null, draw: false, list: [] });
  await host()
    ?.overlay(null)
    .catch(() => {});
}

export const toggleSnapshots = (sid: string | null | undefined): Promise<void> =>
  snap.sid && snap.sid === sid ? closeSnapshots() : sid ? openSnapshots(sid) : Promise.resolve();

const settings = () => ({ draw: snap.draw, tool: snap.tool, color: prefs().snap_color, width: PEN[prefs().snap_pen] });
export const pushDraw = (): Promise<void> => (snap.target ? (host()?.draw(settings()) ?? Promise.resolve()) : Promise.resolve());

export async function pickWindow(id: string | null): Promise<void> {
  const h = host();
  if (!h || id === snap.target) return;
  if (snap.recording) return toast("Stop the recording before you pick another window", "error");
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
  void pushDraw().catch(fail);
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
export async function upload(sid: string, f: CaptureFile): Promise<Snapshot> {
  const h = host()!;
  const m = machineOf(sid);
  let made: Snapshot | null = null;
  const parts: Uint8Array<ArrayBuffer>[] = [];
  for (let offset = 0; ; offset += CHUNK) {
    const piece = await h.read(f.file, offset, CHUNK);
    made = await callOn(m, "snapshots.write", { session: sid, name: f.file, data: piece.data, ...(offset ? { append: true } : {}) });
    if (f.kind === "image") parts.push(bytesOf(piece.data));
    if (piece.eof) break;
  }
  await h.discard(f.file).catch(() => {});
  if (f.kind === "image") thumbs.set(`${sid}:${f.file}`, URL.createObjectURL(new Blob(parts, { type: "image/png" })));
  return made!;
}

async function keep(f: CaptureFile): Promise<void> {
  const sid = snap.sid!;
  setSnap("working", f.kind === "video" ? "Saving the recording…" : "Saving…");
  try {
    const s = await upload(sid, f);
    await refreshList();
    if (prefs().snap_after === "attach") await attach(sid, s);
  } finally {
    setSnap("working", null);
  }
}

export async function shoot(): Promise<void> {
  const h = host();
  const target = snap.target;
  if (!h || !target || snap.countdown || snap.working) return;
  try {
    for (let n = Math.max(0, Math.min(10, prefs().snap_delay)); n > 0; n--) {
      setSnap("countdown", n);
      await new Promise((r) => setTimeout(r, 1000));
    }
    setSnap("countdown", 0);
    await keep(await h.shoot(target));
  } catch (e) {
    setSnap("countdown", 0);
    fail(e);
  }
}

export async function record(): Promise<void> {
  const h = host();
  const target = snap.target;
  if (!h || !target || snap.recording || snap.working) return;
  try {
    await h.record(target, prefs().snap_fps);
    setSnap("recording", Date.now());
    setNow(Date.now());
    const limit = Math.max(1, prefs().snap_limit) * 60;
    ticker = setInterval(() => {
      setNow(Date.now());
      if (elapsed() >= limit) void stopRecording();
    }, 500);
  } catch (e) {
    fail(e);
  }
}

export async function stopRecording(): Promise<void> {
  const h = host();
  if (!h || !snap.recording) return;
  clearInterval(ticker);
  setSnap("recording", null);
  try {
    await keep(await h.stop());
  } catch (e) {
    fail(e);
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
