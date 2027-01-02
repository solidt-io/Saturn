import {
  app,
  BrowserWindow,
  clipboard,
  desktopCapturer,
  dialog,
  globalShortcut,
  ipcMain,
  Menu,
  screen,
  shell,
  WebContentsView,
} from "electron";
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { extname, join, resolve } from "node:path";
import {
  OVERLAY_TITLE,
  captureCheck,
  captureDiscard,
  captureRead,
  captureRecord,
  captureSavePng,
  captureShoot,
  captureStop,
  captureWindows,
  findOverlay,
  findTarget,
  focusWindow,
  hasHyprland,
  isRecording,
  placeOverlay,
} from "./capture.ts";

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
    if (port) return `ws://127.0.0.1:${port}`;
  }
  return "ws://127.0.0.1:4777";
}

async function isDaemonUp(wsUrl: string): Promise<boolean> {
  try {
    const httpUrl = wsUrl.replace(/^ws(s?):/, "http$1:").replace(/\/ws$/, "");
    const res = await fetch(httpUrl, { signal: AbortSignal.timeout(800) });
    return res.status === 401 || res.ok;
  } catch {
    return false;
  }
}

async function ensureDaemon(): Promise<{ url: string; token: string | null; local: boolean; error: string | null }> {
  const local = !process.env.SATURN_URL;
  const initialUrl = daemonUrl();
  if (!local || (await isDaemonUp(initialUrl))) {
    return { url: initialUrl, token: readToken() || null, local, error: null };
  }

  const repoRoot = resolve(__dirname, "../../..");
  const packagedEntry = process.resourcesPath ? join(process.resourcesPath, "daemon/src/main.ts") : "";
  const entry =
    process.env.SATURN_DAEMON ||
    (packagedEntry && existsSync(packagedEntry) ? packagedEntry : join(repoRoot, "packages/daemon/src/main.ts"));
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
      return { url, token: readToken() || null, local, error: null };
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  return { url: daemonUrl(), token: readToken() || null, local, error: `saturnd did not start from ${entry}` };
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
let overlayWindow: BrowserWindow | null = null;
let overlayPlaced: { over: string; under: string } | null = null;
let overlayPoll: ReturnType<typeof setInterval> | null = null;
let uiBaseUrl = "";
let browserView: WebContentsView | null = null;
let browserAttached = false;
let pickingId = 0;
let voiceProc: ChildProcess | null = null;
let voiceId = 0;
let voiceChunks: Buffer[] = [];

function pickScript(): string {
  const file = join(__dirname, "../electron/pick.js");
  return existsSync(file) ? readFileSync(file, "utf8") : "";
}

function sendEvent(name: string, value: unknown): void {
  mainWindow?.webContents.send("saturn:event", name, value);
}

function overlayEval(payload: Record<string, unknown>): void {
  if (!overlayWindow || overlayWindow.isDestroyed()) return;
  void overlayWindow.webContents
    .executeJavaScript(`window.__overlay?.(${JSON.stringify(payload)})`)
    .catch(() => {});
}

function closeOverlay(): void {
  if (overlayPoll) {
    clearInterval(overlayPoll);
    overlayPoll = null;
  }
  overlayPlaced = null;
  if (overlayWindow && !overlayWindow.isDestroyed()) {
    overlayWindow.destroy();
  }
  overlayWindow = null;
}

function setOverlayInteractive(on: boolean): void {
  if (!overlayWindow || overlayWindow.isDestroyed()) return;
  if (on) {
    if (!overlayWindow.isVisible()) overlayWindow.show();
    overlayWindow.setFocusable(true);
    overlayWindow.setIgnoreMouseEvents(false);
    try {
      const b = overlayWindow.getBounds();
      overlayWindow.setShape([{ x: 0, y: 0, width: Math.max(1, b.width), height: Math.max(1, b.height) }]);
    } catch {
      // ignore on platforms without setShape
    }
    if (overlayPlaced) focusWindow(overlayPlaced.over);
  } else {
    overlayWindow.setIgnoreMouseEvents(true, { forward: true });
    overlayWindow.setFocusable(false);
    try {
      overlayWindow.setShape([]);
    } catch {
      // ignore on platforms without setShape
    }
    if (overlayPlaced) focusWindow(overlayPlaced.under);
  }
}

async function openOverlay(targetId: string): Promise<void> {
  closeOverlay();
  if (!mainWindow || !uiBaseUrl) throw new Error("Main window is not ready.");

  if (!hasHyprland()) {
    const display = screen.getPrimaryDisplay();
    const b = display.bounds;
    const win = new BrowserWindow({
      title: OVERLAY_TITLE,
      x: b.x,
      y: b.y,
      width: b.width,
      height: b.height,
      frame: false,
      transparent: true,
      alwaysOnTop: true,
      skipTaskbar: true,
      hasShadow: false,
      backgroundColor: "#00000000",
      webPreferences: {
        preload: join(__dirname, "../electron/preload.cjs"),
        contextIsolation: false,
        nodeIntegration: false,
      },
    });
    win.setMenuBarVisibility(false);
    win.setIgnoreMouseEvents(true);
    win.on("closed", () => {
      if (overlayWindow === win) {
        closeOverlay();
        sendEvent("capture", { event: "closed" });
      }
    });
    overlayWindow = win;
    await win.loadURL(`${uiBaseUrl}/overlay.html`);
    return;
  }

  const under = findTarget(targetId);

  const win = new BrowserWindow({
    title: OVERLAY_TITLE,
    width: Math.max(100, under.size[0]),
    height: Math.max(100, under.size[1]),
    frame: false,
    transparent: true,
    alwaysOnTop: true,
    skipTaskbar: true,
    hasShadow: false,
    resizable: true,
    backgroundColor: "#00000000",
    parent: mainWindow,
    webPreferences: {
      preload: join(__dirname, "../electron/preload.cjs"),
      contextIsolation: false,
      nodeIntegration: false,
    },
  });
  win.setMenuBarVisibility(false);
  win.setIgnoreMouseEvents(true, { forward: true });
  win.setFocusable(false);
  try {
    win.setShape([]);
  } catch {
    // ignore
  }
  win.webContents.on("before-input-event", (_event, input) => {
    if (input.type === "keyDown" && input.key === "Escape") {
      setOverlayInteractive(false);
      win.hide();
      sendEvent("capture", { event: "escape" });
    }
  });
  win.on("closed", () => {
    if (overlayWindow === win) {
      closeOverlay();
      sendEvent("capture", { event: "closed" });
    }
  });
  overlayWindow = win;
  await win.loadURL(`${uiBaseUrl}/overlay.html`);

  const overAddr = await findOverlay(3000);
  if (!overAddr) {
    closeOverlay();
    throw new Error("The overlay did not show up.");
  }
  try {
    placeOverlay(overAddr, under);
  } catch (e) {
    closeOverlay();
    throw e;
  }
  focusWindow(under.address);
  overlayPlaced = { over: overAddr, under: under.address };

  let last = JSON.stringify([under.at, under.size, under.workspace.id]);
  overlayPoll = setInterval(() => {
    if (!overlayWindow || overlayWindow.isDestroyed() || !overlayPlaced) return;
    try {
      const c = findTarget(overlayPlaced.under);
      const now = JSON.stringify([c.at, c.size, c.workspace.id]);
      if (now !== last) {
        if (isRecording()) sendEvent("capture", { event: "moved" });
        placeOverlay(overlayPlaced.over, c);
        last = now;
      }
    } catch {
      closeOverlay();
      sendEvent("capture", { event: "gone" });
    }
  }, 400);
}

function ensureBrowserView(): WebContentsView {
  if (!browserView) {
    browserView = new WebContentsView({
      webPreferences: {
        partition: "persist:saturn-browser",
        preload: join(__dirname, "../electron/browser-preload.cjs"),
        contextIsolation: true,
        sandbox: true,
      },
    });
    const wc = browserView.webContents;
    const emitState = () => {
      sendEvent("browser", {
        event: "state",
        url: wc.getURL(),
        title: wc.getTitle(),
        loading: wc.isLoading(),
        progress: wc.isLoading() ? 0.5 : 1,
        back: wc.navigationHistory.canGoBack(),
        forward: wc.navigationHistory.canGoForward(),
      });
    };
    const injectPick = () => {
      const js = pickScript();
      if (js) void wc.executeJavaScript(js).catch(() => {});
    };
    wc.on("did-start-loading", emitState);
    wc.on("did-stop-loading", emitState);
    wc.on("did-finish-load", () => {
      emitState();
      injectPick();
    });
    wc.on("did-navigate", emitState);
    wc.on("did-navigate-in-page", emitState);
    wc.on("page-title-updated", emitState);
  }
  if (!browserAttached && mainWindow) {
    mainWindow.contentView.addChildView(browserView);
    browserAttached = true;
  }
  return browserView;
}

function applyBrowserBounds(bounds: unknown): void {
  if (!browserView || !Array.isArray(bounds) || bounds.length < 4) return;
  const [x, y, width, height] = bounds.map((n) => Number(n));
  if ([x, y, width, height].some((n) => !Number.isFinite(n))) return;
  browserView.setBounds({
    x: Math.round(x),
    y: Math.round(y),
    width: Math.max(0, Math.round(width)),
    height: Math.max(0, Math.round(height)),
  });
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
      return captureCheck();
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
      if (hasHyprland()) return captureWindows();
      const sources = await desktopCapturer.getSources({
        types: ["screen", "window"],
        thumbnailSize: { width: 1, height: 1 },
      });
      const primary = screen.getPrimaryDisplay().size;
      return sources.map((s) => ({
        id: s.id,
        title: s.id.startsWith("screen:") ? `Entire screen · ${s.name}` : s.name,
        app: s.id.startsWith("screen:") ? "Display" : s.name,
        workspace: "",
        width: primary.width,
        height: primary.height,
        saturn: s.name === "Saturn",
      }));
    }
    case "captureOverlay": {
      const target = params.target;
      if (!target || target === "null") {
        closeOverlay();
        return null;
      }
      await openOverlay(String(target));
      return null;
    }
    case "captureDraw": {
      const on = Boolean(params.draw);
      if (overlayWindow && !overlayWindow.isDestroyed()) {
        setOverlayInteractive(on);
        overlayEval(params);
      }
      return null;
    }
    case "captureOverlayCommand":
      overlayEval(params);
      return null;
    case "captureShoot": {
      overlayEval({ bare: true });
      await new Promise((r) => setTimeout(r, 150));
      try {
        if (hasHyprland()) {
          return captureShoot(String(params.target ?? ""));
        }
        const target = String(params.target ?? "");
        const primary = screen.getPrimaryDisplay().size;
        const sources = await desktopCapturer.getSources({
          types: ["screen", "window"],
          thumbnailSize: { width: primary.width, height: primary.height },
        });
        const picked = sources.find((s) => s.id === target) ?? sources[0];
        if (!picked) throw new Error("No capture source available.");
        return captureSavePng(picked.thumbnail.toPNG());
      } finally {
        overlayEval({ bare: false });
      }
    }
    case "captureRecord": {
      overlayEval({ bare: true });
      await new Promise((r) => setTimeout(r, 150));
      try {
        await captureRecord(String(params.target ?? ""), Number(params.fps ?? 30), Boolean(params.microphone));
      } catch (e) {
        overlayEval({ bare: false });
        throw e;
      }
      return null;
    }
    case "captureStop": {
      try {
        return await captureStop();
      } finally {
        overlayEval({ bare: false, draw: false });
        setOverlayInteractive(false);
        if (overlayWindow && !overlayWindow.isDestroyed()) overlayWindow.hide();
        mainWindow?.focus();
      }
    }
    case "captureRead":
      return captureRead(String(params.file ?? ""), Number(params.offset ?? 0), Number(params.length ?? 65536));
    case "captureDiscard":
      captureDiscard(String(params.file ?? ""));
      return null;
    case "browser": {
      const op = String(params.op ?? "");
      if (op === "hide" || op === "close") {
        if (browserView && mainWindow && browserAttached) {
          mainWindow.contentView.removeChildView(browserView);
          browserAttached = false;
        }
        if (op === "close") browserView = null;
        return null;
      }
      const view = ensureBrowserView();
      if (op === "show") {
        applyBrowserBounds(params.bounds);
        if (typeof params.url === "string" && params.url) {
          await view.webContents.loadURL(params.url);
        }
      } else if (op === "bounds") {
        applyBrowserBounds(params.bounds);
      } else if (op === "navigate" && typeof params.url === "string") {
        await view.webContents.loadURL(params.url);
      } else if (op === "zoom" && typeof params.level === "number") {
        view.webContents.setZoomFactor(params.level);
      } else if (op === "back") {
        view.webContents.navigationHistory.goBack();
      } else if (op === "forward") {
        view.webContents.navigationHistory.goForward();
      } else if (op === "reload") {
        view.webContents.reload();
      } else if (op === "stop") {
        view.webContents.stop();
      } else if (op === "focus") {
        view.webContents.focus();
      } else if (op === "inspect") {
        view.webContents.openDevTools({ mode: "detach" });
      } else if (op === "pick") {
        const on = Boolean(params.on);
        const id = Number(params.id ?? 0);
        const batch = Boolean(params.batch);
        pickingId = on ? id : 0;
        const js = pickScript();
        if (js) await view.webContents.executeJavaScript(js).catch(() => {});
        await view.webContents.executeJavaScript(`window.__saturnPick?.(${on},${id},${batch})`).catch(() => {});
        if (on) view.webContents.focus();
      } else if (op === "review") {
        const id = Number(params.id ?? 0);
        if (id && pickingId === id) {
          await view.webContents.executeJavaScript(`window.__saturnReview?.(${id})`).catch(() => {});
        }
      } else if (op === "clear") {
        await view.webContents.session.clearStorageData();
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

  ipcMain.on("saturn:browser-ipc", async (_event, raw: string) => {
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(raw) as Record<string, unknown>;
    } catch {
      return;
    }
    const ev = String(msg.event ?? "");
    if (ev === "key") {
      sendEvent("browser", msg);
      return;
    }
    if (ev === "pickEnd") {
      if (Number(msg.id ?? 0) === pickingId) pickingId = 0;
      sendEvent("browser", msg);
      return;
    }
    if (ev === "pick") {
      const id = Number(msg.id ?? 0);
      if (!id || id !== pickingId) return;
      pickingId = 0;
      const picks = Array.isArray(msg.picks) ? msg.picks : msg.pick ? [msg.pick] : [];
      try {
        const img = browserView ? await browserView.webContents.capturePage() : null;
        const file = img ? captureSavePng(img.toPNG()) : undefined;
        sendEvent("browser", { event: "pick", id, picks, ...(file ? { file } : {}) });
      } catch (err) {
        sendEvent("browser", {
          event: "pick",
          id,
          picks,
          error: err instanceof Error ? err.message : String(err),
        });
      }
    }
  });

  ipcMain.on("saturn:ipc", async (event, raw: string) => {
    if (overlayWindow && !overlayWindow.isDestroyed() && event.sender === overlayWindow.webContents) {
      try {
        sendEvent("capture", JSON.parse(raw));
      } catch {
        // ignore
      }
      return;
    }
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
    uiBaseUrl = devUrl.replace(/\/+$/, "");
    await mainWindow.loadURL(devUrl);
  } else {
    const distDir = resolve(__dirname, "../dist");
    uiBaseUrl = await startStaticServer(distDir);
    await mainWindow.loadURL(uiBaseUrl);
  }
}

app.whenReady().then(createWindow);
app.on("window-all-closed", () => {
  closeOverlay();
  globalShortcut.unregisterAll();
  if (process.platform !== "darwin") app.quit();
});
