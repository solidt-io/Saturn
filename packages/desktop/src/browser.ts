import { createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import { prefs } from "./prefs.ts";
import { addressOf, isLocal } from "./links.ts";
import { type BrowserEvent, type BrowserOp, type BrowserPick, type CaptureFile, setSt, st, toast } from "./state.ts";
import { attach, refreshList, snap, upload } from "./snapshots.ts";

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
  const live = browser.live;
  setBrowser({ open: false, started: false, live: false, want: null, ...EMPTY });
  if (live) void send({ op: "close" });
}

export const toggleBrowser = (): void => (browser.open ? closeBrowser() : openBrowser());

/** Goes to an address, or searches for what you typed. Before the native view is in place it waits for the pane. */
export function navigate(input: string): void {
  const url = toUrl(input);
  if (!url) return;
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

export function setPicking(on: boolean): void {
  if (on && !pickTarget()) return toast("Open a session to hand it an element", "error");
  setBrowser("picking", on);
  void send({ op: "pick", on });
}

/** Picks go to the session in front of you. */
const pickTarget = (): string | null => (st.active && st.sessions[st.active] && !st.sessions[st.active]!.archived ? st.active : null);

const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n)}…` : s);

/** What the agent reads with the picture: where the element is and what it is made of. */
export function describe(p: BrowserPick): { chat: string; line: string } {
  const where = p.title ? `${p.title} (${p.url})` : p.url;
  const chat = [`The element \`${p.selector}\` on ${where}:`, "```html", clip(p.html, 1200), "```", ""].join("\n");
  const line = `The element \`${p.selector}\` on ${p.url}, picture:`;
  return { chat, line };
}

async function deliver(pick: BrowserPick, file: CaptureFile): Promise<void> {
  const sid = pickTarget();
  if (!sid) {
    await window.saturnHost?.capture?.discard(file.file).catch(() => {});
    return toast("Open a session to hand it an element", "error");
  }
  const s = await upload(sid, file);
  if (snap.sid === sid) await refreshList();
  await attach(sid, s, describe(pick));
  toast(`Handed the <${pick.tag}> to the session`);
}

function onEvent(e: BrowserEvent): void {
  switch (e.event) {
    case "state": {
      const moved = e.url !== browser.url;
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
    case "pick":
      setBrowser("picking", false);
      if (e.error || !e.file) fail(e.error ?? "The browser gave no picture");
      else void deliver(e.pick, e.file).catch(fail);
      break;
    case "pickEnd":
      setBrowser("picking", false);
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
  }
}

/** Puts the native view over the pane's spot, making it the first time with the address that was waiting. */
export async function show(bounds: [number, number, number, number]): Promise<void> {
  const want = browser.want;
  const first = !browser.live;
  setBrowser({ want: null, live: true });
  await send({ op: "show", bounds, ...(want ? { url: want } : {}) });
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
