#!/usr/bin/env node
import { writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { loadConfig } from "./config.ts";
import { ensureDirs, paths } from "./paths.ts";
import { startDaemon } from "./server.ts";

function flag(name: string): string | undefined {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
}

const p = paths();
ensureDirs(p);
const cfg = loadConfig(p.config);
const host = flag("--host") ?? cfg.host;
const port = Number(flag("--port") ?? cfg.port);

const d = await startDaemon(p, host, port).catch((e: NodeJS.ErrnoException) => {
  if (e.code === "EADDRINUSE") console.error(`saturnd: ${host}:${port} is in use. Is saturnd already running?`);
  else console.error(`saturnd: ${e.message}`);
  process.exit(1);
});

const pidFile = join(p.state, "saturnd.pid");
writeFileSync(pidFile, String(process.pid));
console.log(`saturnd ${cfg.machine} listening on ${host}:${d.port}`);
if (host !== "127.0.0.1" && host !== "localhost" && host !== "::1") {
  console.log("saturnd: listening beyond localhost. Keep it behind Tailscale or a firewall; the token is the only lock.");
}

let stopping = false;
async function stop(): Promise<void> {
  if (stopping) return;
  stopping = true;
  await d.close();
  rmSync(pidFile, { force: true });
  process.exit(0);
}
process.on("SIGINT", () => void stop());
process.on("SIGTERM", () => void stop());
