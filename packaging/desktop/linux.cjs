// The Linux service install keeps its existing database, PTYs and machine pairings.
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");

function localConnection(port, env = process.env) {
  if (!/^[1-9]\d{0,4}$/.test(port) || Number(port) > 65535)
    throw Error("Invalid local Saturn service port");
  const state = env.SATURN_HOME
    ? path.join(env.SATURN_HOME, "state")
    : path.join(
        env.XDG_STATE_HOME || path.join(os.homedir(), ".local/state"),
        "saturn",
      );
  const token = fs.readFileSync(path.join(state, "token"), "utf8").trim();
  if (!token) throw Error("Missing local Saturn service token");
  return {
    url: "ws://127.0.0.1:" + port,
    token,
    local: true,
    bundled: false,
    error: null,
  };
}

// WebKitGTK stores localStorage values as UTF-16LE blobs. Read just the
// desktop origin and leave the old profile intact for the native launcher.
function preferences(env = process.env) {
  const data = env.XDG_DATA_HOME || path.join(os.homedir(), ".local/share");
  const file = path.join(data, "saturn/localstorage/saturn_app_0.localstorage");
  if (!fs.existsSync(file)) return [];
  const { DatabaseSync } = require("node:sqlite");
  const db = new DatabaseSync(file, { readOnly: true });
  try {
    return db
      .prepare("SELECT key, value FROM ItemTable WHERE key GLOB 'saturn.*'")
      .all()
      .map(({ key, value }) => [
        key,
        typeof value === "string"
          ? value
          : Buffer.from(value).toString("utf16le"),
      ]);
  } finally {
    db.close();
  }
}

module.exports = { localConnection, preferences };
