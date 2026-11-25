import { spawn } from "node:child_process";
import { existsSync, openSync } from "node:fs";
import { join } from "node:path";
import { BrowserView, BrowserWindow, Utils } from "electrobun/main";
import { loadConfig } from "../../daemon/src/config.ts";
import { ensureDirs, paths } from "../../daemon/src/paths.ts";
import { readToken } from "../../daemon/src/token.ts";
import type { Connection, HostRPC } from "./rpc.ts";

declare const SATURN_DAEMON: string;

const devUrl = process.env.SATURN_DEV_URL;

async function healthy(port: number): Promise<boolean> {
  try {
    const r = await fetch(`http://127.0.0.1:${port}/health`, { signal: AbortSignal.timeout(800) });
    return r.ok;
  } catch {
    return false;
  }
}

async function startLocalDaemon(port: number): Promise<string | null> {
  const p = paths();
  ensureDirs(p);
  const entry = process.env.SATURN_DAEMON ?? SATURN_DAEMON;
  if (!existsSync(entry)) return `saturnd not found at ${entry}`;
  const bun = process.env.SATURN_BUN ?? process.execPath;
  const log = openSync(join(p.state, "saturnd.log"), "a");
  const child = spawn(bun, [entry], { detached: true, stdio: ["ignore", log, log] });
  child.unref();
  let failed: string | null = null;
  child.on("error", (e) => (failed = `could not start saturnd with ${bun}: ${e.message}`));
  for (let i = 0; i < 50; i++) {
    if (failed) return failed;
    if (await healthy(port)) return null;
    await Bun.sleep(100);
  }
  return `saturnd did not start; see ${join(p.state, "saturnd.log")}`;
}

async function connection(): Promise<Connection> {
  if (process.env.SATURN_URL) {
    return { url: process.env.SATURN_URL, token: process.env.SATURN_TOKEN ?? null, local: false, error: null };
  }
  const p = paths();
  const cfg = loadConfig(p.config);
  let error: string | null = null;
  if (!(await healthy(cfg.port))) error = await startLocalDaemon(cfg.port);
  return { url: `ws://127.0.0.1:${cfg.port}`, token: readToken(p), local: true, error };
}

const web = (url: string): boolean => /^https?:/.test(url);

const rpc = BrowserView.defineRPC<HostRPC>({
  maxRequestTime: Infinity,
  handlers: {
    requests: {
      connection: () => connection(),
      pickFolder: async () => {
        const dirs = await Utils.openFileDialog({ canChooseFiles: false, canChooseDirectory: true, allowsMultipleSelection: true });
        return dirs.filter(Boolean);
      },
      clipboardRead: () => Utils.clipboardReadText() ?? "",
      clipboardWrite: ({ text }) => Utils.clipboardWriteText(String(text)),
      openExternal: ({ url }) => {
        if (web(url)) Utils.openExternal(url);
      },
      devtools: (): void => win.webview.toggleDevTools(),
    },
  },
});

const allowed = ["views://*", ...(devUrl ? [`${devUrl.replace(/\/$/, "")}/*`] : [])];

const win = new BrowserWindow({
  title: "Saturn",
  url: devUrl ?? "views://app/index.html",
  frame: { x: 80, y: 60, width: 1440, height: 900 },
  rpc,
});

// The page never leaves Saturn; a blocked web link opens in the browser instead.
win.webview.setNavigationRules(["^*", ...allowed]);
win.webview.on("will-navigate", (e) => {
  const { url, allowed: ok } = JSON.parse((e as { data: { detail: string } }).data.detail) as { url: string; allowed: boolean };
  if (!ok && web(url)) Utils.openExternal(url);
});
