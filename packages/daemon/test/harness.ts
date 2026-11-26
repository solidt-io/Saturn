import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

/** Runs a saturnd binary (the Rust port) with this process's env, so the same tests check both daemons. */
export function spawnDaemon(bin: string): Promise<{ port: number; close(): Promise<void> }> {
  const child = spawn(bin, ["--host", "127.0.0.1", "--port", "0"], { env: process.env, stdio: ["ignore", "pipe", "inherit"] });
  const exited = new Promise<void>((done) => child.once("exit", () => done()));
  return new Promise((done, fail) => {
    child.once("error", fail);
    child.once("exit", (code) => fail(new Error(`${bin} exited with ${code}`)));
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
