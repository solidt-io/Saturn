import type { Host } from "./state.ts";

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
}

declare global {
  interface Window {
    ipc?: { postMessage(message: string): void };
    __saturnReply?: (id: number, ok: boolean, value: unknown) => void;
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
  const host: Host = {
    connection: () => request("connection", {}),
    pickFolder: () => request("pickFolder", {}),
    clipboardRead: () => request("clipboardRead", {}),
    clipboardWrite: (text) => request("clipboardWrite", { text }),
    openExternal: (url) => request("openExternal", { url }),
    platform: platform(),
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
