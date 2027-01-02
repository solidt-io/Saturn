import type { BrowserEvent, BrowserOp, CaptureCheck, CaptureFile, CaptureWindow, DrawSettings, Host } from "./state.ts";

type Connection = Awaited<ReturnType<Host["connection"]>>;
type None = Record<string, never>;

// What crates/saturn-desktop answers. Requests go out through wry's window.ipc; the host replies by calling
// window.__saturnReply(id, ok, value) with the result, or with an error message when ok is false.
interface Requests {
  connection: { params: None; response: Connection };
  pickFolder: { params: None; response: string[] };
  clipboardRead: { params: None; response: string };
  clipboardWrite: { params: { text: string }; response: void };
  openExternal: { params: { url: string }; response: void };
  devtools: { params: None; response: void };
  voiceStart: { params: None; response: number };
  voiceStop: { params: { id: number; discard: boolean }; response: string };
  captureCheck: { params: None; response: CaptureCheck };
  captureGlobal: { params: { enabled: boolean }; response: string | null };
  captureWindows: { params: None; response: CaptureWindow[] };
  captureOverlay: { params: { target: string | null }; response: void };
  captureDraw: { params: DrawSettings; response: void };
  captureOverlayCommand: { params: { cmd: "clear" | "undo" }; response: void };
  captureShoot: { params: { target: string }; response: CaptureFile };
  captureRecord: { params: { target: string; fps: number; microphone: boolean }; response: void };
  captureToolbar: { params: { state: import("./recording").ToolbarState | null }; response: void };
  captureStop: { params: None; response: CaptureFile };
  captureRead: { params: { file: string; offset: number; length: number }; response: { data: string; eof: boolean } };
  captureDiscard: { params: { file: string }; response: void };
  browser: { params: BrowserOp; response: void };
}

declare global {
  interface Window {
    ipc?: { postMessage(message: string): void };
    __saturnReply?: (id: number, ok: boolean, value: unknown) => void;
    __saturnEvent?: (name: string, value: unknown) => void;
  }
}

function platform(): string {
  const ua = navigator.userAgent;
  if (/Mac/.test(ua)) return "darwin";
  if (/Win/.test(ua)) return "win32";
  return "linux";
}

const ipc = window.ipc;
if (ipc) {
  const pending = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();
  let next = 0;
  window.__saturnReply = (id, ok, value) => {
    const p = pending.get(id);
    if (!p) return;
    pending.delete(id);
    if (ok) p.resolve(value);
    else p.reject(new Error(String(value)));
  };
  const request = <K extends keyof Requests>(method: K, params: Requests[K]["params"]): Promise<Requests[K]["response"]> =>
    new Promise((resolve, reject) => {
      const id = ++next;
      pending.set(id, { resolve: resolve as (v: unknown) => void, reject });
      ipc.postMessage(JSON.stringify({ id, method, params }));
    });
  const listeners = new Set<(e: { event: string }) => void>();
  const browsing = new Set<(e: BrowserEvent) => void>();
  window.__saturnEvent = (name, value) => {
    if (name === "capture") listeners.forEach((f) => f(value as { event: string }));
    if (name === "browser") browsing.forEach((f) => f(value as BrowserEvent));
  };
  const host: Host = {
    connection: () => request("connection", {}),
    pickFolder: () => request("pickFolder", {}),
    clipboardRead: () => request("clipboardRead", {}),
    clipboardWrite: (text) => request("clipboardWrite", { text }),
    openExternal: (url) => request("openExternal", { url }),
    platform: platform(),
    voice: { start: () => request("voiceStart", {}), stop: (id, discard) => request("voiceStop", { id, discard }) },
    browser: {
      send: (op) => request("browser", op),
      on(f) {
        browsing.add(f);
        return () => browsing.delete(f);
      },
    },
    capture: {
      check: () => request("captureCheck", {}),
      globalControls: (enabled) => request("captureGlobal", { enabled }),
      windows: () => request("captureWindows", {}),
      overlay: (target) => request("captureOverlay", { target }),
      draw: (d) => request("captureDraw", d),
      command: (cmd) => request("captureOverlayCommand", { cmd }),
      shoot: (target) => request("captureShoot", { target }),
      record: (target, fps, microphone) => request("captureRecord", { target, fps, microphone }),
      toolbar: state => request("captureToolbar", { state }),
      stop: () => request("captureStop", {}),
      read: (file, offset, length) => request("captureRead", { file, offset, length }),
      discard: (file) => request("captureDiscard", { file }),
      on(f) {
        listeners.add(f);
        return () => listeners.delete(f);
      },
    },
  };
  window.saturnHost = host;
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "F12") return;
      e.preventDefault();
      void request("devtools", {});
    },
    true,
  );
}
