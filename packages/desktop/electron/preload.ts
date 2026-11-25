import { contextBridge, ipcRenderer } from "electron";

contextBridge.exposeInMainWorld("saturnHost", {
  connection: () => ipcRenderer.invoke("saturn:connection"),
  pickFolder: () => ipcRenderer.invoke("saturn:pickFolder"),
  clipboardRead: () => ipcRenderer.invoke("saturn:clipboardRead"),
  clipboardWrite: (text: string) => ipcRenderer.invoke("saturn:clipboardWrite", text),
  openExternal: (url: string) => ipcRenderer.invoke("saturn:openExternal", url),
  platform: process.platform,
});
