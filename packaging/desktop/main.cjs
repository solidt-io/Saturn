const {
  app,
  BrowserWindow,
  clipboard,
  dialog,
  ipcMain,
  shell,
} = require("electron");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const service = require("./service.cjs");

const smoke = process.argv.includes("--saturn-smoke");
if (smoke) {
  const fs = require("node:fs");
  const userData = fs.mkdtempSync(
    path.join(app.getPath("temp"), "saturn-smoke-"),
  );
  app.setPath("userData", userData);
  app.on("quit", () => fs.rmSync(userData, { recursive: true, force: true }));
}
const updates = require("./updates.cjs");
const index = path.join(__dirname, "ui", "index.html");
const origin = pathToFileURL(index).href;
let child, win;
if (!app.requestSingleInstanceLock()) app.quit();
else {
  app.on("second-instance", () => {
    win?.restore();
    win?.focus();
  });
  app.on("window-all-closed", () => app.quit());
  app.on("will-quit", () => child?.stdin.end());
  app
    .whenReady()
    .then(start)
    .catch((e) => {
      const help =
        process.platform === "win32"
          ? "\nUse WSL 2 with Ubuntu 24.04 or set SATURN_URL and SATURN_TOKEN."
          : "";
      if (smoke) console.error(e);
      else dialog.showErrorBox("Cannot start Saturn", e.message + help);
      child?.stdin.end();
      app.exit(1);
    });
}

async function start() {
  const remote = process.env.SATURN_URL;
  const localPort =
    !smoke &&
    process.platform === "linux" &&
    !remote &&
    process.env.SATURN_LOCAL_PORT;
  let conn;
  if (remote && !smoke) {
    if (!/^wss?:\/\//.test(remote)) throw Error("Invalid SATURN_URL");
    conn = {
      url: remote,
      token: process.env.SATURN_TOKEN || null,
      local: false,
      error: null,
    };
  } else if (localPort) {
    conn = require("./linux.cjs").localConnection(localPort);
  } else {
    const instance = service.start(
      app.isPackaged ? process.resourcesPath : __dirname,
      path.join(app.getPath("userData"), "service"),
    );
    child = instance.proc;
    conn = await instance.ready;
  }
  win = new BrowserWindow({
    width: 1400,
    height: 930,
    minWidth: 720,
    minHeight: 520,
    show: !smoke,
    webPreferences: {
      preload: path.join(__dirname, "preload.cjs"),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      additionalArguments: localPort ? ["--saturn-service-profile"] : [],
    },
  });
  win.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
  win.webContents.on("will-navigate", (e) => e.preventDefault());
  win.webContents.session.setPermissionRequestHandler(
    (_contents, _permission, callback) => callback(false),
  );
  const handle = (method, fn) =>
    ipcMain.handle(method, (event, value) => {
      if (
        event.sender !== win.webContents ||
        event.senderFrame !== win.webContents.mainFrame ||
        event.senderFrame.url.split("#")[0] !== origin
      )
        throw Error("Invalid sender");
      return fn(value);
    });
  if (localPort) {
    ipcMain.on("linuxPreferences", (event) => {
      if (
        event.sender !== win.webContents ||
        event.senderFrame !== win.webContents.mainFrame ||
        event.senderFrame.url !== origin
      ) {
        event.returnValue = null;
        return;
      }
      try {
        event.returnValue = require("./linux.cjs").preferences();
      } catch (e) {
        event.returnValue = null;
        console.warn("Could not import Linux desktop preferences", e.message);
      }
    });
  }
  handle("connection", () => conn);
  handle("clipboardRead", () => clipboard.readText());
  handle("clipboardWrite", (text) => clipboard.writeText(String(text)));
  handle("openExternal", (value) => {
    const url = new URL(value);
    if (["https:", "http:", "mailto:"].includes(url.protocol))
      return shell.openExternal(url.href);
  });
  handle("pickFolder", async () => {
    if (!conn.local) throw Error("Enter a folder path on the remote machine.");
    const selection = await dialog.showOpenDialog(win, {
      properties: ["openDirectory", "multiSelections"],
    });
    return selection.filePaths.map(service.folder);
  });
  handle("updateInfo", updates.info);
  handle("checkUpdates", (channel) => updates.check(channel));
  await win.loadFile(index);
  if (smoke) {
    const desktop = await win.webContents.executeJavaScript(
      "window.saturnHost.desktopUpdates.info()",
    );
    if (desktop.version !== app.getVersion())
      throw Error("Desktop bridge failed");
    const health = await fetch(conn.url.replace("ws:", "http:") + "/health");
    if (!(await health.json()).ok) throw Error("Daemon health check failed");
    for (let i = 0; i < 60; i++) {
      const ok = await win.webContents.executeJavaScript(
        'Boolean(document.querySelector("#root")?.innerText.includes("Welcome to Saturn") && window.saturnHost?.desktopUpdates)',
      );
      if (ok) {
        console.log("Saturn desktop smoke passed");
        app.quit();
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
    throw Error("Renderer did not reach the workspace");
  }
  setTimeout(() => void updates.check(), 10000);
  setInterval(() => void updates.check(), 3600000);
}
