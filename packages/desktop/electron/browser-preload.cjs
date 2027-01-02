const { contextBridge, ipcRenderer } = require("electron");

contextBridge.exposeInMainWorld("ipc", {
  postMessage(message) {
    ipcRenderer.send("saturn:browser-ipc", message);
  },
});
