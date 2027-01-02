import {
  app,
  BrowserWindow,
  clipboard,
  desktopCapturer,
  dialog,
  globalShortcut,
  ipcMain,
  Menu,
  shell,
  WebContentsView,
} from "electron";
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, openSync, readFileSync, readSync, closeSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir, tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";

type IpcRequest = {
  id: number;
  method: string;
  params?: Record<string, unknown>;
};

const MIME: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
  ".ttf": "font/ttf",
  ".json": "application/json",
};

function stateDir(): string {
  if (process.env.SATURN_HOME) return join(process.env.SATURN_HOME, "state");
  const xdg = process.env.XDG_STATE_HOME;
  const base = xdg?.startsWith("/") ? xdg : join(homedir(), ".local/state");
  return join(base, "saturn");
}

function readToken(): string {
  const file = join(stateDir(), "token");
  return existsSync(file) ? readFileSync(file, "utf8").trim() : "";
}

function daemonUrl(): string {
  if (process.env.SATURN_URL) return process.env.SATURN_URL;
  const portFile = join(stateDir(), "port");
  if (existsSync(portFile)) {
    const port = readFileSync(portFile, "utf8").trim();
    if (port) return `ws://127.0.0.1:${port}/ws`;
  }
  return "ws://127.0.0.1:4777/ws";
}

async function isDaemonUp(wsUrl: string): Promise<boolean> {
  try {
    const httpUrl = wsUrl.replace(/^ws(s?):/, "http$1:").replace(/\/ws$/, "/health");
    const res = await fetch(httpUrl, { signal: AbortSignal.timeout(800) });
    return res.ok;
  } catch {
    return false;
  }
}

async function ensureDaemon(): Promise<{ url: string; token: string; error?: string }> {
  const initialUrl = daemonUrl();
  if (process.env.SATURN_URL || (await isDaemonUp(initialUrl))) {
    return { url: initialUrl, token: readToken() };
  }

  const repoRoot = resolve(__dirname, "../../..");
  const entry = process.env.SATURN_DAEMON || join(repoRoot, "packages/daemon/src/main.ts");
  const bunBin = process.env.SATURN_BUN || "bun";
  mkdirSync(stateDir(), { recursive: true });

  const child = spawn(bunBin, [entry, "--port", "4777"], {
    detached: true,
    stdio: "ignore",
    env: process.env,
  });
  child.unref();

  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    const url = daemonUrl();
    if (await isDaemonUp(url)) {
      return { url, token: readToken() };
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  return { url: daemonUrl(), token: readToken(), error: `saturnd did not start from ${entry}` };
}

function startStaticServer(distDir: string): Promise<string> {
  return new Promise((resolveUrl, reject) => {
    const server = createServer((req, res) => {
      const clean = (req.url || "/").split("?")[0] || "/";
      const rel = clean === "/" ? "index.html" : clean.replace(/^\/+/, "");
      const file = join(distDir, rel);
      if (!existsSync(file)) {
        res.writeHead(404);
        res.end("not found");
        return;
      }
      res.writeHead(200, { "Content-Type": MIME[extname(file)] || "application/octet-stream" });
      res.end(readFileSync(file));
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") return reject(new Error("Failed to bind static server"));
      resolveUrl(`http://127.0.0.1:${addr.port}`);
    });
  });
}

let mainWindow: BrowserWindow | null = null;
let browserView: WebContentsView | null = null;
let voiceProc: ChildProcess | null = null;
let voiceId = 0;
let voiceChunks: Buffer[] = [];
const captureDir = join(tmpdir(), "saturn-electron-capture");

function sendEvent(name: string, value: unknown): void {
  mainWindow?.webContents.send("saturn:event", name, value);
}

function ensureBrowserView(): WebContentsView {
  if (browserView) return browserView;
  browserView = new WebContentsView({
    webPreferences: {
      partition: "persist:saturn-browser",
      contextIsolation: true,
      sandbox: true,
    },
  });
  const wc = browserView.webContents;
  const emitNav = () => {
    sendEvent("browser", {
      event: "nav",
      url: wc.getURL(),
      title: wc.getTitle(),
      back: wc.navigationHistory.canGoBack(),
      forward: wc.navigationHistory.canGoForward(),
      loading: wc.isLoading(),
    });
  };
  wc.on("did-start-loading", emitNav);
  wc.on("did-stop-loading", emitNav);
  wc.on("did-navigate", emitNav);
  wc.on("did-navigate-in-page", emitNav);
  wc.on("page-title-updated", emitNav);
  mainWindow?.contentView.addChildView(browserView);
  return browserView;
}

async function handleIpc(method: string, params: Record<string, unknown>): Promise<unknown> {
  switch (method) {
    case "connection":
      return ensureDaemon();
    case "pickFolder": {
      if (!mainWindow) return [];
      const res = await dialog.showOpenDialog(mainWindow, {
        properties: ["openDirectory", "multiSelections"],
      });
      return res.canceled ? [] : res.filePaths;
    }
    case "clipboardRead":
      return clipboard.readText();
    case "clipboardWrite":
      clipboard.writeText(String(params.text ?? ""));
      return null;
    case "openExternal":
      await shell.openExternal(String(params.url ?? ""));
      return null;
    case "devtools":
      mainWindow?.webContents.toggleDevTools();
      return null;
    case "voiceStart": {
      voiceId += 1;
      voiceChunks = [];
      voiceProc?.kill("SIGTERM");
      voiceProc = spawn("ffmpeg", ["-f", "pulse", "-i", "default", "-ar", "16000", "-ac", "1", "-f", "s16le", "pipe:1"], {
        stdio: ["ignore", "pipe", "ignore"],
      });
      voiceProc.stdout?.on("data", (chunk: Buffer) => voiceChunks.push(chunk));
      return voiceId;
    }
    case "voiceStop": {
      const discard = Boolean(params.discard);
      voiceProc?.kill("SIGTERM");
      voiceProc = null;
      const data = discard ? "" : Buffer.concat(voiceChunks).toString("base64");
      voiceChunks = [];
      return data;
    }
    case "captureCheck":
      return { screen: true, microphone: true, platform: process.platform };
    case "captureGlobal": {
      globalShortcut.unregisterAll();
      if (params.enabled) {
        const accel = process.platform === "darwin" ? "CommandOrControl+Shift+S" : "Control+Shift+S";
        const ok = globalShortcut.register(accel, () => sendEvent("capture", { event: "shoot" }));
        return ok ? accel : null;
      }
      return null;
    }
    case "captureWindows": {
      const sources = await desktopCapturer.getSources({ types: ["screen", "window"], thumbnailSize: { width: 1, height: 1 } });
      return sources.map((s) => ({
        id: s.id,
        title: s.name,
        app: s.id.startsWith("screen:") ? "Screen" : s.name,
      }));
    }
    case "captureOverlay":
    case "captureDraw":
    case "captureOverlayCommand":
      return null;
    case "captureShoot": {
      mkdirSync(captureDir, { recursive: true });
      const target = String(params.target ?? "");
      const sources = await desktopCapturer.getSources({
        types: ["screen", "window"],
        thumbnailSize: { width: 1920, height: 1080 },
      });
      const picked = sources.find((s) => s.id === target) ?? sources[0];
      if (!picked) throw new Error("No capture source available");
      const png = picked.thumbnail.toPNG();
      const file = join(captureDir, `shot-${Date.now()}.png`);
      writeFileSync(file, png);
      return { file, mime: "image/png", bytes: png.length };
    }
    case "captureRecord":
    case "captureStop":
      throw new Error("Screen recording is not yet implemented in the Electron host");
    case "captureRead": {
      const file = String(params.file ?? "");
      const offset = Number(params.offset ?? 0);
      const length = Number(params.length ?? 65536);
      const fd = openSync(file, "r");
      try {
        const buf = Buffer.alloc(length);
        const bytes = readSync(fd, buf, 0, length, offset);
        return { data: buf.subarray(0, bytes).toString("base64"), eof: bytes < length };
      } finally {
        closeSync(fd);
      }
    }
    case "captureDiscard": {
      const file = String(params.file ?? "");
      if (file && existsSync(file)) rmSync(file, { force: true });
      return null;
    }
    case "browser": {
      const op = String(params.op ?? "");
      if (op === "hide" || op === "close") {
        if (browserView && mainWindow) {
          mainWindow.contentView.removeChildView(browserView);
          if (op === "close") browserView = null;
        }
        return null;
      }
      const view = ensureBrowserView();
      if (op === "show" || op === "bounds") {
        const b = params as { x?: number; y?: number; width?: number; height?: number };
        if (typeof b.x === "number" && typeof b.y === "number" && typeof b.width === "number" && typeof b.height === "number") {
          view.setBounds({
            x: Math.round(b.x),
            y: Math.round(b.y),
            width: Math.max(0, Math.round(b.width)),
            height: Math.max(0, Math.round(b.height)),
          });
        }
      } else if (op === "navigate" && typeof params.url === "string") {
        await view.webContents.loadURL(params.url);
      } else if (op === "back") {
        view.webContents.navigationHistory.goBack();
      } else if (op === "forward") {
        view.webContents.navigationHistory.goForward();
      } else if (op === "reload") {
        view.webContents.reload();
      }
      return null;
    }
    default:
      throw new Error(`Unknown desktop host method: ${method}`);
  }
}

async function createWindow(): Promise<void> {
  Menu.setApplicationMenu(null);
  mainWindow = new BrowserWindow({
    width: 1400,
    height: 900,
    title: "Saturn",
    autoHideMenuBar: true,
    webPreferences: {
      preload: join(__dirname, "../electron/preload.cjs"),
      contextIsolation: false,
      nodeIntegration: false,
    },
  });
  mainWindow.setMenuBarVisibility(false);

  ipcMain.on("saturn:ipc", async (event, raw: string) => {
    let req: IpcRequest;
    try {
      req = JSON.parse(raw) as IpcRequest;
    } catch {
      return;
    }
    try {
      const value = await handleIpc(req.method, req.params ?? {});
      event.sender.send("saturn:reply", req.id, true, value);
    } catch (error) {
      event.sender.send("saturn:reply", req.id, false, error instanceof Error ? error.message : String(error));
    }
  });

  const devUrl = process.env.SATURN_DEV_URL;
  if (devUrl) {
    await mainWindow.loadURL(devUrl);
  } else {
    const distDir = resolve(__dirname, "../dist");
    const url = await startStaticServer(distDir);
    await mainWindow.loadURL(url);
  }
}

app.whenReady().then(createWindow);
app.on("window-all-closed", () => {
  globalShortcut.unregisterAll();
  if (process.platform !== "darwin") app.quit();
});
