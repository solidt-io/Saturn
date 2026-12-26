const { app, BrowserWindow, shell, dialog } = require("electron");
const path = require("node:path");
app.setName("Saturn Spaces");
app.setPath("userData", path.join(app.getPath("appData"), "saturn-spaces"));
const smoke = process.argv.includes("--spaces-smoke");
let win;
app.on("window-all-closed", () => app.quit());
app
  .whenReady()
  .then(async () => {
    win = new BrowserWindow({
      width: 1320,
      height: 860,
      minWidth: 640,
      minHeight: 500,
      autoHideMenuBar: true,
      backgroundColor: "#101113",
      webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false },
    });
    const contents = win.webContents;
    contents.session.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
    contents.setWindowOpenHandler(({ url }) => {
      if (/^https?:\/\//i.test(url)) void shell.openExternal(url);
      return { action: "deny" };
    });
    contents.on("will-navigate", (e) => e.preventDefault());
    contents.on("will-prevent-unload", (e) => {
      if (
        dialog.showMessageBoxSync(win, { message: "Discard your draft?", buttons: ["Keep editing", "Discard"], cancelId: 0 }) ===
        1
      )
        e.preventDefault();
    });
    await win.loadFile(path.join(__dirname, "web", "index.html"));
    if (smoke) {
      const ready = await contents.executeJavaScript('!!document.querySelector(".spaces-login input[type=password]")');
      if (!ready) throw new Error("Missing sign-in form");
      console.log("Saturn Spaces ready");
      app.exit(0);
    }
  })
  .catch((e) => {
    console.error(e);
    app.exit(1);
  });
