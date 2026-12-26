const { contextBridge, ipcRenderer } = require("electron");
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
