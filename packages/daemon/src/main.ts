import { startDesignServer } from "./server.ts";
import {
  databasePath,
  openSaturnDatabase,
  ensureSaturnToken,
  saturnPaths,
} from "./home.ts";
import { readConfig, tableInt, tableString } from "./config.ts";
import { mkdirSync } from "node:fs";

function flag(name: string): string | undefined {
  const index = process.argv.indexOf(name);
  return index >= 0 ? process.argv[index + 1] : undefined;
}

const paths = saturnPaths();
const config = readConfig(paths);
const host = flag("--host") ?? tableString(config, "daemon", "host") ?? "127.0.0.1";
const portFlag = flag("--port");
const port = portFlag !== undefined ? Number(portFlag) : (tableInt(config, "daemon", "port") ?? 7317);
if (!Number.isInteger(port) || port < 0 || port > 65535) {
  console.error("saturnd: --port takes a number");
  process.exit(1);
}

mkdirSync(paths.state, { recursive: true });
mkdirSync(paths.config, { recursive: true });
mkdirSync(paths.data, { recursive: true });
const token = ensureSaturnToken(paths);
const db = openSaturnDatabase(databasePath(paths));
process.on("uncaughtException", (error) => {
  console.error("saturnd bun:", error);
});
process.on("unhandledRejection", (error) => {
  console.error("saturnd bun:", error);
});

const { server } = startDesignServer({
  token,
  hostname: host,
  port,
  database: db,
  paths,
});

console.log(`saturnd bun listening on ${host}:${server.port}`);

