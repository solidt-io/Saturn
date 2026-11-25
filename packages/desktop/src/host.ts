import { Electroview } from "electrobun/view";
import type { HostRPC } from "../host/rpc.ts";
import type { Host } from "./state.ts";

function platform(): string {
  const ua = navigator.userAgent;
  if (/Mac/.test(ua)) return "darwin";
  if (/Win/.test(ua)) return "win32";
  return "linux";
}

if (window.__electrobunWebviewId !== undefined) {
  const rpc = Electroview.defineRPC<HostRPC>({ maxRequestTime: Infinity, handlers: {} });
  new Electroview({ rpc });
  const { request } = rpc;
  const host: Host = {
    connection: () => request.connection({}),
    pickFolder: () => request.pickFolder({}),
    clipboardRead: () => request.clipboardRead({}),
    clipboardWrite: (text) => request.clipboardWrite({ text }),
    openExternal: (url) => request.openExternal({ url }),
    platform: platform(),
  };
  window.saturnHost = host;
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "F12") return;
      e.preventDefault();
      void request.devtools({});
    },
    true,
  );
}
