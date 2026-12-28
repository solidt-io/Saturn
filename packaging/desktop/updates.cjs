const { app, dialog, shell } = require("electron");
const fs = require("node:fs");
const path = require("node:path");
const semver = require("semver");
const { findRelease } = require("./channels.cjs");
const repo = require("./package.json").saturnRepository || "solidt-io/Saturn";
const version = app.getVersion();
const preference = path.join(app.getPath("userData"), "desktop-channel");
let channel = version.includes("-nightly.") ? "nightly" : "stable";
try {
  const saved = fs.readFileSync(preference, "utf8");
  if (["nightly", "stable"].includes(saved)) channel = saved;
} catch {}
let busy = false;
let offered = "";
const info = () => ({ version, channel, busy });
async function check(requested) {
  if (busy) return "Desktop update in progress.";
  if (!app.isPackaged) return "Updates are available in installed builds.";
  busy = true;
  const manual = !!requested;
  try {
    if (
      manual &&
      ["nightly", "stable"].includes(requested) &&
      requested !== channel
    ) {
      fs.writeFileSync(preference, requested);
      channel = requested;
    }
    const release = await findRelease(repo, channel);
    if (!release) return "No desktop release on this channel yet.";
    if (!semver.gt(release.version, version))
      return "No newer " + channel + " build available.";
    if (!manual && release.tag === offered) return;
    offered = release.tag;
    const external =
      process.platform === "darwin" ||
      (process.platform === "linux" && !process.env.APPIMAGE);
    const choice = await dialog.showMessageBox({
      type: "info",
      buttons: [external ? "Open release" : "Download", "Later"],
      cancelId: 1,
      message: "Saturn " + release.version + " is available",
      detail:
        channel === "nightly"
          ? "Nightly builds may break."
          : "Stable desktop release.",
    });
    if (choice.response !== 0) return "Update postponed.";
    const root = "https://github.com/" + repo + "/releases/";
    if (external) {
      await shell.openExternal(root + "tag/" + release.tag);
      return "Open the downloaded package to install it.";
    }
    const { autoUpdater } = require("electron-updater");
    autoUpdater.autoDownload = false;
    autoUpdater.autoInstallOnAppQuit = false;
    autoUpdater.allowPrerelease = channel === "nightly";
    autoUpdater.allowDowngrade = false;
    autoUpdater.setFeedURL({
      provider: "generic",
      url: root + "download/" + release.tag + "/",
      channel: channel === "nightly" ? "nightly" : "latest",
      useMultipleRangeRequest: false,
    });
    const result = await autoUpdater.checkForUpdates();
    if (
      !result?.isUpdateAvailable ||
      result.updateInfo.version !== release.version
    )
      throw Error("Release metadata did not match the selected version.");
    await autoUpdater.downloadUpdate();
    const install = await dialog.showMessageBox({
      type: "info",
      buttons: ["Restart and install", "Later"],
      cancelId: 1,
      message: "Saturn is ready to update",
      detail:
        process.env.SATURN_LOCAL_PORT || process.env.SATURN_URL
          ? "Save your work. The separate Saturn service will keep running."
          : "Save your work. Restarting also restarts the bundled daemon and its shells.",
    });
    if (install.response === 0) autoUpdater.quitAndInstall(false, true);
    return "Downloaded " + release.version;
  } catch (e) {
    return "Could not update desktop. " + e.message;
  } finally {
    busy = false;
  }
}
module.exports = { info, check };
