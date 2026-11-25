import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const dev = process.argv.includes("--dev");
const electron = process.env.SATURN_ELECTRON ?? "electron";
const env = { ...process.env };
if (dev) env.SATURN_DEV_URL = "http://localhost:5199";
const args = [here, ...process.argv.slice(2).filter((a) => a !== "--dev")];
if (process.env.WAYLAND_DISPLAY) args.push("--ozone-platform-hint=auto");
const child = spawn(electron, args, { stdio: "inherit", env });
child.on("exit", (code) => process.exit(code ?? 0));
child.on("error", (e) => {
  console.error(`could not start Electron (${electron}): ${e.message}\nOn NixOS run inside \`nix develop\`, or set SATURN_ELECTRON.`);
  process.exit(1);
});
