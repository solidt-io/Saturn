import { createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import { prefs } from "./prefs.ts";
import { addressOf, isLocal } from "./links.ts";
import { type BrowserEvent, type BrowserOp, type BrowserPick, type CaptureFile, machineOf, focusedId, setSt, st, toast } from "./state.ts";
import { attach, refreshList, setHandoff, snap, upload } from "./snapshots.ts";
import { loadHandFontBase64, type AnnotationTool } from "./t3/annotationMarks.ts";

interface BrowserStore {
  open: boolean;
  /** Set once something is to be shown; until then the pane shows its own empty page and no native view. */
  started: boolean;
  /** The native view exists. */
  live: boolean;
  url: string;
  title: string;
  loading: boolean;
  progress: number;
  back: boolean;
  forward: boolean;
  picking: boolean;
  zoom: number;
  /** An address to load once the native view is in place. */
  want: string | null;
}

const EMPTY = { url: "", title: "", loading: false, progress: 0, back: false, forward: false, picking: false };

const [browser, setBrowser] = createStore<BrowserStore>({ open: false, started: false, live: false, zoom: 100, want: null, ...EMPTY });
export { browser };

export interface LiveAnnotateStore {
  active: boolean;
  tool: AnnotationTool;
  lastTool: AnnotationTool;
  color: string;
  sizeIdx: number;
  eraserIdx: number;
  marks: number;
  comments: number;
  canUndo: boolean;
  canRedo: boolean;
  includeMetadata: boolean;
}

const [liveAnnotate, setLiveAnnotate] = createStore<LiveAnnotateStore>({
  active: false,
  tool: "comment",
  lastTool: "comment",
  color: "#ef4444",
  sizeIdx: 1,
  eraserIdx: 2,
  marks: 0,
  comments: 0,
  canUndo: false,
  canRedo: false,
  includeMetadata: true,
});
export { liveAnnotate };

export async function setLiveAnnotateActive(active: boolean, preferredTool?: AnnotationTool): Promise<void> {
  if (!browser.live) return;
  const nextTool = preferredTool ?? liveAnnotate.lastTool ?? "comment";
  setLiveAnnotate({
    active,
    tool: nextTool,
    ...(preferredTool ? { lastTool: preferredTool } : {}),
  });
  const fontBase64 = active ? (await loadHandFontBase64()) ?? undefined : undefined;
  await send({
    op: "annotate",
    active,
    tool: nextTool,
    color: liveAnnotate.color,
    sizeIdx: liveAnnotate.sizeIdx,
    eraserIdx: liveAnnotate.eraserIdx,
    ...(fontBase64 ? { fontBase64 } : {}),
  });
}

export function updateLiveAnnotate(patch: Partial<Pick<LiveAnnotateStore, "tool" | "color" | "sizeIdx" | "eraserIdx" | "includeMetadata">>): void {
  setLiveAnnotate({
    ...patch,
    ...(patch.tool ? { lastTool: patch.tool } : {}),
  });
  if (!browser.live) return;
  void send({
    op: "annotate",
    ...(patch.tool ? { tool: patch.tool } : {}),
    ...(patch.color ? { color: patch.color } : {}),
    ...(patch.sizeIdx !== undefined ? { sizeIdx: patch.sizeIdx } : {}),
    ...(patch.eraserIdx !== undefined ? { eraserIdx: patch.eraserIdx } : {}),
  });
}

export function runLiveAnnotateAction(action: "undo" | "redo" | "clear" | "capture"): void {
  if (!browser.live) return;
  if (action === "capture") {
    const sid = focusedId();
    if (!sid || !st.sessions[sid] || st.sessions[sid].archived) {
      toast("Open a chat session first", "error");
      return;
    }
  }
  void send({ op: "annotateAction", action, includeMetadata: liveAnnotate.includeMetadata });
}

/** Bumped when the URL field should take the keyboard. */
export const [urlFocus, setUrlFocus] = createSignal(0);

const host = () => window.saturnHost?.browser;
export const canBrowse = (): boolean => !!host();

const fail = (e: unknown) => toast(e instanceof Error ? e.message : String(e), "error");

export const send = (op: BrowserOp): Promise<void> => host()?.send(op).catch(fail) ?? Promise.resolve();

/** What you typed in the address field, with Settings › Browser's search engine. */
export const toUrl = (input: string): string => addressOf(input, prefs().browser_search);

let unlisten: (() => void) | null = null;

function listen(): void {
  unlisten ??= host()?.on(onEvent) ?? null;
}

export function openBrowser(url?: string): void {
  if (!host()) {
    if (url) void window.saturnHost?.openExternal(url);
    return;
  }
  listen();
  if (st.view !== "terminal") setSt("view", "terminal");
  const go = url ?? (browser.open ? null : prefs().browser_home.trim() ? toUrl(prefs().browser_home) : null);
  setBrowser({ open: true, zoom: browser.open ? browser.zoom : prefs().browser_zoom });
  if (go) navigate(go);
}

export function closeBrowser(): void {
  if (!browser.open) return;
  resetPick();
  ++serial;
  setReview(undefined);
  const live = browser.live;
  setBrowser({ open: false, started: false, live: false, want: null, ...EMPTY });
  if (live) void send({ op: "close" });
}

export const toggleBrowser = (): void => (browser.open ? closeBrowser() : openBrowser());

/** Goes to an address, or searches for what you typed. Before the native view is in place it waits for the pane. */
export function navigate(input: string): void {
  const url = toUrl(input);
  if (!url) return;
  setPicking(false);
  setBrowser({ url, picking: false });
  if (!browser.live) setBrowser({ started: true, want: url });
  else void send({ op: "navigate", url });
}

/** Where a link from a chat, a terminal or Forge goes: Saturn's browser or the desktop's, as Settings › Browser says. */
export function openLink(url: string): void {
  const to = prefs().browser_links;
  if (canBrowse() && (to === "all" || (to === "local" && isLocal(url)))) openBrowser(url);
  else void window.saturnHost?.openExternal(url);
}

export function setZoom(level: number): void {
  const z = Math.min(300, Math.max(30, Math.round(level)));
  setBrowser("zoom", z);
  if (browser.live) void send({ op: "zoom", level: z / 100 });
}

type Target = { id: number; sid: string; machine: string | null; batch: boolean };
let serial = 0;
const [target, setTarget] = createSignal<Target>();
export const annotating = () => target()?.batch;
export const [review, setReview] = createSignal<{ desktop?: boolean; target: Target; picks: BrowserPick[]; screenshot: Blob }>();

export function currentTarget(t: Target) {
  const session = st.sessions[t.sid];
  return focusedId() === t.sid && session && !session.archived && machineOf(t.sid) === t.machine && (!t.batch || session.view === "chat");
}

function resetPick() {
  setBrowser("picking", false);
  setTarget(undefined);
}

export function setPicking(on: boolean, batch = false): void {
  if (!on) {
    const t = target();
    resetPick();
    if (t) void send({ op: "pick", on: false, id: t.id, batch: t.batch });
    return;
  }
  const sid = focusedId();
  if (!sid || !st.sessions[sid] || st.sessions[sid].archived) return toast("Open a session first", "error");
  if (batch && st.sessions[sid].view !== "chat") return toast("Open a chat to annotate the page", "error");
  const t = { sid, machine: machineOf(sid), id: ++serial, batch };
  setTarget(t);
  setBrowser("picking", true);
  void host()
    ?.send({ op: "pick", on, id: t.id, batch })
    .catch((e) => {
      if (target() === t) resetPick();
      fail(e);
    });
}

export function cancelStalePick() {
  const preview = review();
  if (preview && !currentTarget(preview.target)) setReview(undefined);
  const t = target();
  if (t && (!currentTarget(t) || st.view !== "terminal")) setPicking(false);
}

export function reviewSelection() {
  const t = target();
  if (t?.batch && currentTarget(t)) void send({ op: "review", id: t.id });
}

export function pageAddress(url: string) {
  try {
    const u = new URL(url);
    return ["http:", "https:"].includes(u.protocol) ? u.origin + u.pathname : u.protocol;
  } catch {
    return "page";
  }
}

const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n)}…` : s);

/** What the agent reads with the picture: where the element is and what it is made of. */
export function describe(p: BrowserPick): { chat: string; line: string } {
  const address = pageAddress(p.url);
  const where = p.title ? `${clip(p.title, 160)} (${address})` : address;
  const css = Object.entries(p.css ?? {})
    .slice(0, 20)
    .map(([name, value]) => `${name}: ${value};`)
    .join(" ");
  const chat = [
    `The element \`${clip(p.selector, 360)}\` on ${where}:`,
    "```html",
    clip(p.html, 1200),
    "```",
    ...(css ? ["Computed CSS", "```css", clip(css, 1200), "```"] : []),
    "",
  ].join("\n");
  const line = `The element \`${p.selector}\` on ${address}, picture:`;
  return { chat, line };
}

function validPick(p: BrowserPick) {
  return (
    p &&
    [p.url, p.selector, p.tag, p.html, p.title].every((x) => typeof x === "string") &&
    Array.isArray(p.rect) &&
    p.rect.length === 4 &&
    p.rect.every(Number.isFinite) &&
    Array.isArray(p.size) &&
    p.size.length === 2 &&
    p.size.every((n) => Number.isFinite(n) && n > 0) &&
    (!p.css || Object.entries(p.css).every(([k, v]) => /^[a-z-]+$/.test(k) && typeof v === "string"))
  );
}

async function deliver(t: Target, picks: BrowserPick[], file: CaptureFile): Promise<void> {
  const capture = window.saturnHost!.capture!;
  try {
    if (!currentTarget(t) || picks.length > 12 || !picks.every(validPick)) throw Error("The selection changed. Pick again.");
    if (t.batch) {
      // Keep the entire viewport local until the user has reviewed it.
      const parts: Uint8Array<ArrayBuffer>[] = [];
      for (let offset = 0; ; offset += 4 << 20) {
        if (offset >= 32 << 20) throw Error("Page image is too large. Reduce the browser size.");
        const piece = await capture.read(file.file, offset, 4 << 20);
        parts.push(Uint8Array.from(atob(piece.data), (c) => c.charCodeAt(0)));
        if (piece.eof) break;
      }
      if (currentTarget(t) && t.id === serial && browser.open) setReview({ target: t, picks, screenshot: new Blob(parts, { type: "image/png" }) });
      return;
    }
    const note = describe(picks[0]);
    const saved = await upload(t.sid, file, false);
    if (!currentTarget(t)) return;
    if (snap.sid === t.sid) await refreshList();
    if (currentTarget(t)) await attach(t.sid, saved, note);
  } finally {
    await capture.discard(file.file).catch(() => {});
  }
}

function onEvent(e: BrowserEvent): void {
  switch (e.event) {
    case "state": {
      const moved = e.url !== browser.url;
      if (browser.picking && (moved || e.loading)) setPicking(false);
      setBrowser({
        url: e.url,
        title: e.title,
        loading: e.loading,
        progress: e.progress,
        back: e.back,
        forward: e.forward,
        ...(moved && browser.picking ? { picking: false } : {}),
      });
      break;
    }
    case "pick": {
      const t = target();
      if (!t || t.id !== e.id || !currentTarget(t)) {
        if (e.file) void window.saturnHost?.capture?.discard(e.file.file).catch(fail);
        return;
      }
      resetPick();
      if (e.error || !e.file) fail(e.error ?? "The browser gave no picture");
      else void deliver(t, e.picks, e.file).catch(fail);
      break;
    }
    case "pickEnd":
      if (target()?.id === e.id) {
        resetPick();
        if (e.moved) fail("An element moved outside the page. Select visible elements again.");
      }
      break;
    case "key":
      if (e.key === "toggle") toggleBrowser();
      else setUrlFocus((n) => n + 1);
      break;
    case "download":
      toast(`Downloading ${e.name ?? "a file"}…`);
      break;
    case "downloaded":
      if (e.ok) toast(`Saved ${e.path?.split("/").pop() ?? "the download"} to Downloads`);
      else toast("The download failed", "error");
      break;
    case "annotateState":
      setLiveAnnotate({
        active: e.active,
        tool: e.tool as AnnotationTool,
        marks: e.marks,
        comments: e.comments,
        canUndo: e.canUndo,
        canRedo: e.canRedo,
      });
      break;
    case "annotateCapture": {
      setLiveAnnotate({ active: false, marks: 0, comments: 0, canUndo: false, canRedo: false });
      if (e.error || !e.file) {
        fail(e.error ?? "Could not capture annotated page");
        break;
      }
      void deliverLiveCapture(e).catch(fail);
      break;
    }
  }
}

async function deliverLiveCapture(e: Extract<BrowserEvent, { event: "annotateCapture" }>): Promise<void> {
  const capture = window.saturnHost?.capture;
  const sid = focusedId();
  if (!capture || !e.file) return;
  try {
    if (!sid || !st.sessions[sid] || st.sessions[sid].archived) {
      throw new Error("Open a chat session first");
    }
    const parts: Uint8Array<ArrayBuffer>[] = [];
    for (let offset = 0; ; offset += 4 << 20) {
      if (offset >= 32 << 20) throw new Error("Captured image is too large");
      const piece = await capture.read(e.file.file, offset, 4 << 20);
      parts.push(Uint8Array.from(atob(piece.data), (c) => c.charCodeAt(0)));
      if (piece.eof) break;
    }
    const blob = new Blob(parts, { type: "image/png" });
    const file = new File([blob], "page-annotation.png", { type: "image/png" });
    const addr = pageAddress(e.url || browser.url);
    const lines: string[] = [e.includeMetadata ? `Page feedback on ${addr}:` : "Page feedback:"];
    for (const c of e.comments) {
      const head = `#${c.index} ${c.note || "(marked region)"}`.trim();
      const details = e.includeMetadata && c.pick ? `\n${describe(c.pick).chat}` : "";
      lines.push(head + details);
    }
    const text = lines.join("\n\n").trim();
    if (st.sessions[sid].view === "chat") {
      setHandoff({ sid, files: [file], text });
      toast("Added page annotation to chat draft");
    } else {
      const saved = await upload(sid, e.file, false);
      await attach(sid, saved, { chat: text, line: `Page annotation on ${addr}:` });
    }
  } finally {
    await capture.discard(e.file.file).catch(() => {});
  }
}

/** Puts the native view over the pane's spot, making it the first time with the address that was waiting. */
export async function show(bounds: [number, number, number, number]): Promise<void> {
  const want = browser.want;
  const first = !browser.live;
  setBrowser({ want: null, live: true });
  await send({ op: "show", bounds, viewport: [innerWidth, innerHeight], ...(want ? { url: want } : {}) });
  if (first && browser.zoom !== 100) await send({ op: "zoom", level: browser.zoom / 100 });
}

export async function clearSiteData(): Promise<void> {
  const h = host();
  if (!h) return;
  try {
    await h.send({ op: "clear" });
    toast("Cleared cookies, storage and cache for every site");
  } catch (e) {
    fail(e);
  }
}
