import { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, shell } from "electron";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, openSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { loadConfig } from "../../daemon/src/config.ts";
import { ensureDirs, paths } from "../../daemon/src/paths.ts";
import { readToken } from "../../daemon/src/token.ts";

interface Connection {
  url: string;
  token: string | null;
  local: boolean;
  error: string | null;
}

const repoRoot = resolve(__dirname, "../../..");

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
  const entry = join(repoRoot, "packages/daemon/src/main.ts");
  if (!existsSync(entry)) return `saturnd not found at ${entry}`;
  const node = process.env.SATURN_NODE ?? "node";
  const log = openSync(join(p.state, "saturnd.log"), "a");
  const child = spawn(node, [entry], { detached: true, stdio: ["ignore", log, log], env: { ...process.env, ELECTRON_RUN_AS_NODE: undefined } });
  child.unref();
  let failed: string | null = null;
  child.on("error", (e) => (failed = `could not start saturnd with ${node}: ${e.message}`));
  for (let i = 0; i < 50; i++) {
    if (failed) return failed;
    if (await healthy(port)) return null;
    await new Promise((r) => setTimeout(r, 100));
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

function createWindow(): BrowserWindow {
  const win = new BrowserWindow({
    width: 1440,
    height: 900,
    minWidth: 720,
    minHeight: 480,
    backgroundColor: "#0F1115",
    autoHideMenuBar: true,
    title: "Saturn",
    webPreferences: {
      preload: join(__dirname, "preload.cjs"),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
    },
  });
  win.webContents.on("before-input-event", (_e, input) => {
    if (input.type === "keyDown" && input.key === "F12") win.webContents.toggleDevTools();
  });
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:/.test(url)) void shell.openExternal(url);
    return { action: "deny" };
  });
  win.webContents.on("will-navigate", (e, url) => {
    if (!url.startsWith("file:") && !url.startsWith(process.env.SATURN_DEV_URL ?? "\0")) {
      e.preventDefault();
      if (/^https?:/.test(url)) void shell.openExternal(url);
    }
  });
  if (process.env.SATURN_DEV_URL) void win.loadURL(process.env.SATURN_DEV_URL);
  else void win.loadFile(join(__dirname, "../dist/index.html"));
  return win;
}

async function snapshot(win: BrowserWindow, file: string, delay: number): Promise<void> {
  await new Promise((r) => setTimeout(r, delay));
  const js = process.env.SATURN_SNAPSHOT_JS;
  if (js) {
    await win.webContents.executeJavaScript(js);
    await new Promise((r) => setTimeout(r, 800));
  }
  const img = await win.webContents.capturePage();
  mkdirSync(resolve(file, ".."), { recursive: true });
  writeFileSync(file, img.toPNG());
  app.quit();
}

if (process.env.SATURN_HOME) app.setPath("userData", join(paths().data, "electron"));

ipcMain.handle("saturn:connection", () => connection());
ipcMain.handle("saturn:pickFolder", async (e) => {
  const win = BrowserWindow.fromWebContents(e.sender);
  const r = win
    ? await dialog.showOpenDialog(win, { properties: ["openDirectory", "multiSelections", "createDirectory"] })
    : await dialog.showOpenDialog({ properties: ["openDirectory", "multiSelections", "createDirectory"] });
  return r.canceled ? [] : r.filePaths;
});
ipcMain.handle("saturn:clipboardRead", () => clipboard.readText());
ipcMain.handle("saturn:clipboardWrite", (_e, text: string) => clipboard.writeText(String(text)));
ipcMain.handle("saturn:openExternal", (_e, url: string) => {
  if (/^https?:/.test(url)) void shell.openExternal(url);
});

app.whenReady().then(() => {
  Menu.setApplicationMenu(null);
  const win = createWindow();
  const shot = process.env.SATURN_SNAPSHOT;
  if (shot) win.webContents.once("did-finish-load", () => void snapshot(win, shot, Number(process.env.SATURN_SNAPSHOT_DELAY ?? 2500)));
  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

app.on("window-all-closed", () => {
  if (process.platform !== "darwin") app.quit();
});
