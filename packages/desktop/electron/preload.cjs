const { ipcRenderer } = require("electron");

window.ipc = {
  postMessage(message) {
    ipcRenderer.send("saturn:ipc", message);
  },
};

ipcRenderer.on("saturn:reply", (_event, id, ok, value) => {
  if (typeof window.__saturnReply === "function") {
    window.__saturnReply(id, ok, value);
  }
});

ipcRenderer.on("saturn:event", (_event, name, value) => {
  if (typeof window.__saturnEvent === "function") {
    window.__saturnEvent(name, value);
  }
});
