import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { dirname, join, resolve } from "node:path";

const repo = resolve(import.meta.dirname, "..");
const target = resolve(repo, process.env.CARGO_TARGET_DIR ?? "target");

/** The Rust binaries under test: SATURN_DAEMON_BIN, else the debug build in the cargo target dir. The CLI sits next to saturnd. */
export const saturnd = process.env.SATURN_DAEMON_BIN ?? join(target, "debug", "saturnd");
export const saturn = join(dirname(saturnd), "saturn");

export function requireBinaries(...bins: string[]): void {
  for (const bin of bins) {
    if (!existsSync(bin)) throw new Error(`No ${bin}. Run \`cargo build -p saturn-daemon -p saturn-cli\` or set SATURN_DAEMON_BIN.`);
  }
}

/** saturnd keeps its token in the state folder: $SATURN_HOME/state/token. */
export function readToken(home: string): string {
  return readFileSync(join(home, "state", "token"), "utf8").trim();
}

/** Starts saturnd on a free port with this process's env, so SATURN_HOME and friends carry over. */
export function spawnDaemon(): Promise<{ port: number; close(): Promise<void> }> {
  requireBinaries(saturnd, saturn);
  const child = spawn(saturnd, ["--host", "127.0.0.1", "--port", "0"], { env: process.env, stdio: ["ignore", "pipe", "inherit"] });
  const exited = new Promise<void>((done) => child.once("exit", () => done()));
  return new Promise((done, fail) => {
    child.once("error", fail);
    child.once("exit", (code) => fail(new Error(`${saturnd} exited with ${code}`)));
    createInterface({ input: child.stdout! }).on("line", (line) => {
      const m = / listening on .*:(\d+)$/.exec(line);
      if (!m) return;
      done({
        port: Number(m[1]),
        close: () => {
          child.kill("SIGTERM");
          return exited;
        },
      });
    });
  });
}
