const { spawn, execFileSync } = require("node:child_process");
const { createInterface } = require("node:readline");
const { readFileSync } = require("node:fs");
const path = require("node:path");

const windows = process.platform === "win32";
function wsl(...args) {
  return execFileSync("wsl.exe", ["--exec", ...args], {
    encoding: "utf8",
    windowsHide: true,
    timeout: 15000,
  }).trim();
}
function folder(dir) {
  return windows ? wsl("wslpath", "-a", "-u", dir) : dir;
}
function start(resources, home) {
  const binary = folder(path.join(resources, "bin", "saturnd"));
  const args = ["--desktop-child", "--host", "127.0.0.1", "--port", "0"];
  const proc = windows
    ? spawn(
        "wsl.exe",
        [
          "--exec",
          "sh",
          "-c",
          'export SATURN_HOME="$HOME/.local/share/saturn-desktop"; exec "$@"',
          "saturn",
          binary,
          ...args,
        ],
        { windowsHide: true },
      )
    : spawn(binary, args, { env: { ...process.env, SATURN_HOME: home } });
  proc.stderr.on("data", (data) => process.stderr.write(data));
  const ready = new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(Error("Timed out starting saturnd")),
      30000,
    );
    proc.once("error", (err) => {
      clearTimeout(timer);
      reject(err);
    });
    proc.once("exit", () => {
      clearTimeout(timer);
      reject(Error("saturnd stopped during startup"));
    });
    createInterface({ input: proc.stdout }).on("line", (line) => {
      const match = / listening on 127\.0\.0\.1:(\d+)$/.exec(line);
      if (!match) return;
      clearTimeout(timer);
      try {
        const token = windows
          ? wsl(
              "sh",
              "-c",
              'cat "$HOME/.local/share/saturn-desktop/state/token"',
            )
          : readFileSync(path.join(home, "state", "token"), "utf8").trim();
        if (!token) throw Error("No daemon token");
        resolve({
          url: "ws://127.0.0.1:" + match[1],
          token,
          local: true,
          error: null,
        });
      } catch (e) {
        reject(e);
      }
    });
  });
  return { proc, ready };
}
module.exports = { folder, start };
