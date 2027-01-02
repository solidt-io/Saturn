/** Git worktree handoff. No branch, tag or index is changed on the source.
 * A short-lived temp file holds each pack. Only opaque handles cross the RPC boundary. */
import { spawn } from "node:child_process";
import {
  closeSync,
  copyFileSync,
  existsSync,
  fstatSync,
  mkdtempSync,
  openSync,
  readSync,
  realpathSync,
  rmSync,
  writeSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { GitSnapshot, TransferOps } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";

const CHUNK = 3 * 1024 * 1024;
const MAX = 512 * 1024 * 1024;
const GIT_PREFIX = [
  "--no-replace-objects",
  "--no-lazy-fetch",
  "-c",
  "core.hooksPath=/dev/null",
];
const STANDARD_BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

type Pack = {
  fd: number;
  path: string;
  incoming: boolean;
  timer: ReturnType<typeof setTimeout>;
};

const PACKS = new Map<string, Pack>();

function gitEnv(extra?: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  return { ...process.env, GIT_TERMINAL_PROMPT: "0", ...extra };
}

function gitError(stderr: string | Buffer | undefined, fallback: string): Error {
  const text = (typeof stderr === "string" ? stderr : stderr?.toString("utf8") ?? "").trim();
  return new Error(text ? `Git transfer: ${text}` : fallback);
}

function run(dir: string, args: string[], extra?: { env?: NodeJS.ProcessEnv }): string {
  const result = Bun.spawnSync({
    cmd: ["git", ...GIT_PREFIX, ...args],
    cwd: dir,
    env: gitEnv(extra?.env),
    stdin: "ignore",
    stdout: "pipe",
    stderr: "pipe",
  });
  if (result.exitCode !== 0) throw gitError(result.stderr.toString("utf8"), "Git transfer failed");
  return result.stdout.toString("utf8").trimEnd();
}

function oid(value: string): boolean {
  return (value.length === 40 || value.length === 64) && /^[0-9a-fA-F]+$/.test(value);
}

function tempfile(): { fd: number; path: string } {
  const dir = mkdtempSync(join(tmpdir(), "saturn-pack-"));
  const path = join(dir, "pack");
  return { fd: openSync(path, "w+"), path };
}

function discard(file: { fd: number; path: string }): void {
  try {
    closeSync(file.fd);
  } catch {
    /* already closed */
  }
  rmSync(dirname(file.path), { recursive: true, force: true });
}

function closePack(pack: Pack): void {
  clearTimeout(pack.timer);
  discard(pack);
}

function writeAll(fd: number, bytes: Buffer): void {
  let offset = 0;
  while (offset < bytes.length) {
    const written = writeSync(fd, bytes, offset, bytes.length - offset);
    if (written <= 0) throw new Error("Could not write Git pack");
    offset += written;
  }
}

function keep(file: { fd: number; path: string }, incoming: boolean): string {
  if (PACKS.size >= 12) throw new Error("Too many concurrent transfers");
  const key = crypto.randomUUID();
  const timer = setTimeout(() => {
    const pack = PACKS.get(key);
    if (!pack) return;
    PACKS.delete(key);
    closePack(pack);
  }, 1800_000);
  timer.unref?.();
  PACKS.set(key, { fd: file.fd, path: file.path, incoming, timer });
  return key;
}

function take(token: string, message: string): Pack {
  const pack = PACKS.get(token);
  if (!pack) throw new Error(message);
  PACKS.delete(token);
  clearTimeout(pack.timer);
  return pack;
}

function repoPath(catalog: CatalogService, projectId: string, repo: string): string {
  const project = catalog.project(projectId);
  const found = repo ? project.repos.find((item) => item.name === repo) : project.repos[0];
  if (!found) {
    throw new Error(`project ${project.name} has no repo ${repo}`.trim());
  }
  return found.path;
}

function commonDir(dir: string): string {
  return realpathSync(run(dir, ["rev-parse", "--path-format=absolute", "--git-common-dir"]));
}

function decodeStandard(data: string): Buffer {
  if (!STANDARD_BASE64.test(data)) throw new Error("Invalid transfer data");
  return Buffer.from(data, "base64");
}

async function packObjects(dir: string, input: string, fd: number): Promise<number> {
  const child = spawn("git", [...GIT_PREFIX, "pack-objects", "--stdout", "--revs", "--quiet"], {
    cwd: dir,
    env: gitEnv(),
    stdio: ["pipe", "pipe", "ignore"],
  });
  child.stdin?.end(input);
  let size = 0;
  let overflow = false;
  try {
    for await (const chunk of child.stdout ?? []) {
      const bytes = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
      if (overflow) continue;
      const room = MAX + 1 - size;
      const takeBytes = bytes.subarray(0, Math.max(0, room));
      if (takeBytes.length) {
        writeAll(fd, takeBytes);
        size += takeBytes.length;
      }
      if (size > MAX) {
        overflow = true;
        child.kill();
      }
    }
    const status = await new Promise<number | null>((resolve, reject) => {
      child.once("error", reject);
      child.once("close", resolve);
    });
    if (overflow || size > MAX) {
      throw new Error("Git pack exceeds 512 MiB. Sync the repository first.");
    }
    if (status !== 0) throw new Error("Could not package Git objects");
    return size;
  } catch (error) {
    child.kill();
    throw error;
  }
}

async function snapshot(dir: string, have: string[]): Promise<GitSnapshot> {
  const head = run(dir, ["rev-parse", "--verify", "HEAD^{commit}"]);
  const temp = mkdtempSync(join(tmpdir(), "saturn-index-"));
  try {
    const index = join(temp, "index");
    const original = run(dir, ["rev-parse", "--path-format=absolute", "--git-path", "index"]);
    if (existsSync(original)) copyFileSync(original, index);
    const staged = (args: string[]) => run(dir, args, { env: { GIT_INDEX_FILE: index } });
    if (staged(["ls-files", "-u"])) {
      throw new Error("Resolve merge conflicts before sending");
    }
    staged(["add", "-A", "--", ":/"]);
    if (staged(["diff", "--ignore-submodules=none", "--name-only"])) {
      throw new Error(
        "Changes detected during snapshot or dirty submodule. Finish writes and retry.",
      );
    }
    const tree = staged(["write-tree"]);
    const dirty = tree !== run(dir, ["rev-parse", `${head}^{tree}`]);
    const tip = dirty
      ? run(
          dir,
          ["commit-tree", tree, "-p", head, "-m", "Saturn sync: work in progress"],
          {
            env: {
              GIT_AUTHOR_NAME: "Saturn",
              GIT_AUTHOR_EMAIL: "sync@saturn.local",
              GIT_COMMITTER_NAME: "Saturn",
              GIT_COMMITTER_EMAIL: "sync@saturn.local",
            },
          },
        )
      : head;
    const history = run(dir, ["rev-list", "-n", "2048", head]);
    const common = history.split("\n").find((line) => have.includes(line)) ?? null;
    const diff = run(dir, [
      "diff",
      "--name-status",
      "--no-renames",
      common ?? head,
      tip,
      "--",
    ]);
    const files = diff ? diff.split("\n") : [];
    const input = common ? `${tip}\n^${common}\n` : `${tip}\n`;
    const file = tempfile();
    let kept = false;
    try {
      const size = await packObjects(dir, input, file.fd);
      if (run(dir, ["rev-parse", "HEAD"]) !== head) {
        throw new Error("Source branch moved. Prepare again.");
      }
      const token = keep(file, false);
      kept = true;
      return {
        token,
        size,
        tip,
        dirty,
        common,
        count: files.length,
        files: files.slice(0, 500),
      };
    } finally {
      if (!kept) discard(file);
    }
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

function asString(value: unknown, name: string): string {
  if (typeof value !== "string") throw new Error(`Invalid transfer ${name}`);
  return value;
}

function asOffset(value: unknown): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0) {
    throw new Error("Invalid transfer offset");
  }
  return value;
}

function asHave(value: unknown): string[] {
  if (!Array.isArray(value) || value.some((item) => typeof item !== "string")) {
    throw new Error("Invalid destination history");
  }
  return value;
}

/** Handle `workspace.transfer` ops from protocol TransferOps. */
export async function handleTransfer(
  catalog: CatalogService,
  params: Record<string, unknown>,
): Promise<unknown> {
  const op = asString(params.op, "op") as keyof TransferOps;
  switch (op) {
    case "have": {
      const path = repoPath(
        catalog,
        asString(params.project, "project"),
        asString(params.repo, "repo"),
      );
      const commits = run(path, [
        "rev-list",
        "-n",
        "2048",
        "--end-of-options",
        asString(params.branch, "branch"),
        "--",
      ]);
      return commits ? commits.split("\n") : [];
    }
    case "prepare": {
      const have = asHave(params.have);
      if (have.length > 2048 || have.some((id) => !oid(id))) {
        throw new Error("Invalid destination history");
      }
      const session = catalog.session(asString(params.id, "id"));
      const repo = repoPath(catalog, session.projectId, session.repo);
      if (commonDir(session.cwd) !== commonDir(repo)) {
        throw new Error("Session is outside its original repository");
      }
      return snapshot(session.cwd, have);
    }
    case "begin": {
      const file = tempfile();
      try {
        return keep(file, true);
      } catch (error) {
        discard(file);
        throw error;
      }
    }
    case "read": {
      const token = asString(params.token, "token");
      const offset = asOffset(params.offset);
      const pack = PACKS.get(token);
      if (!pack) throw new Error("Snapshot expired");
      const size = fstatSync(pack.fd).size;
      if (pack.incoming || offset >= size) throw new Error("Invalid snapshot offset");
      const bytes = Buffer.alloc(Math.min(CHUNK, size - offset));
      const read = readSync(pack.fd, bytes, 0, bytes.length, offset);
      const slice = bytes.subarray(0, read);
      return { data: slice.toString("base64"), size: slice.length };
    }
    case "append": {
      const token = asString(params.token, "token");
      const offset = asOffset(params.offset);
      const bytes = decodeStandard(asString(params.data, "data"));
      const pack = PACKS.get(token);
      if (!pack) throw new Error("Transfer expired");
      const size = fstatSync(pack.fd).size;
      if (
        !pack.incoming ||
        offset !== size ||
        bytes.length > CHUNK ||
        offset + bytes.length > MAX
      ) {
        throw new Error("Invalid transfer chunk");
      }
      writeAll(pack.fd, bytes);
      return true;
    }
    case "import": {
      const tip = asString(params.tip, "tip");
      if (!oid(tip)) throw new Error("Invalid commit");
      const path = repoPath(
        catalog,
        asString(params.project, "project"),
        asString(params.repo, "repo"),
      );
      const pack = take(asString(params.token, "token"), "Transfer expired");
      const reader = openSync(pack.path, "r");
      try {
        if (!pack.incoming) throw new Error("Expected an incoming pack");
        const packed = await new Promise<{ status: number | null; stderr: string }>(
          (resolve, reject) => {
            const child = spawn(
              "git",
              [...GIT_PREFIX, "index-pack", "--stdin", "--strict"],
              {
                cwd: path,
                env: gitEnv(),
                stdio: [reader, "pipe", "pipe"],
              },
            );
            const stderr: Buffer[] = [];
            child.stderr?.on("data", (chunk) => stderr.push(Buffer.from(chunk)));
            child.once("error", reject);
            child.once("close", (status) => {
              resolve({ status, stderr: Buffer.concat(stderr).toString("utf8") });
            });
          },
        );
        if (packed.status !== 0) throw gitError(packed.stderr, "Could not import Git pack");
        if (run(path, ["rev-parse", "--verify", `${tip}^{commit}`]) !== tip) {
          throw new Error("Missing sync commit");
        }
        return true;
      } finally {
        try {
          closeSync(reader);
        } catch {
          /* already closed */
        }
        closePack(pack);
      }
    }
    case "drop": {
      const token = asString(params.token, "token");
      const pack = PACKS.get(token);
      if (pack) {
        PACKS.delete(token);
        closePack(pack);
      }
      return true;
    }
    default:
      throw new Error("Unknown transfer op");
  }
}
