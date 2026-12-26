const { contextBridge, ipcRenderer } = require("electron");
// Read preferences before the renderer initializes its stores. Never replace
// values already saved in this profile, even after an interrupted migration.
if (process.isMainFrame && process.argv.includes("--saturn-service-profile")) {
  try {
    const marker = "saturn.migratedWebKit";
    if (!localStorage.getItem(marker)) {
      const entries = ipcRenderer.sendSync("linuxPreferences");
      if (entries) {
        for (const [key, value] of entries)
          if (localStorage.getItem(key) === null)
            localStorage.setItem(key, value);
        localStorage.setItem(marker, "1");
      }
    }
  } catch (e) {
    console.warn("Could not import Linux desktop preferences", e.message);
  }
}
contextBridge.exposeInMainWorld("saturnHost", {
  platform: process.platform,
  connection: () => ipcRenderer.invoke("connection"),
  pickFolder: () => ipcRenderer.invoke("pickFolder"),
  clipboardRead: () => ipcRenderer.invoke("clipboardRead"),
  clipboardWrite: (text) => ipcRenderer.invoke("clipboardWrite", text),
  openExternal: (url) => ipcRenderer.invoke("openExternal", url),
  desktopUpdates: {
    info: () => ipcRenderer.invoke("updateInfo"),
    check: (channel) => ipcRenderer.invoke("checkUpdates", channel),
  },
});
