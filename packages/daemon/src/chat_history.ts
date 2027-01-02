import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  lstatSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { execFileSync } from "node:child_process";
import type { Session, TurnRecord } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";

export const PLAN_INSTRUCTION =
  "Plan only. Inspect without editing files or running commands. Ask for clarification if needed. Return a proposed Markdown plan with a title, implementation steps and tests. Wait for explicit approval before implementing.\n\n";

const PRIVATE = new Set([
  ".git",
  ".ssh",
  ".aws",
  ".npmrc",
  ".netrc",
  "id_rsa",
  "id_ed25519",
  "credentials.json",
  "auth.json",
]);

type Snapshot = {
  cwd: string;
  head: string;
  dirty: Map<string, Buffer | null>;
  excluded: Set<string>;
};

type Pending = {
  start: number;
  plan: boolean;
  reply: string | null;
  busy: boolean;
  before: Snapshot | null;
};

type ChangeFile = {
  path: string;
  added: number | null;
  removed: number | null;
  patch?: string;
  created?: boolean;
  deleted?: boolean;
  before?: string | null;
  after?: string | null;
};

type ChangeSet = {
  files: ChangeFile[];
  total: number;
  skipped?: number;
};

type StoredTurn = {
  id: string;
  plan: boolean;
  ms: number;
  changes: ChangeSet | null;
};

export type RestoreRequest = {
  id: string;
  message: string;
  path: string;
  redo: boolean;
};

function git(cwd: string, args: string[], input?: string): string {
  const out = execFileSync(
    "git",
    ["--no-lazy-fetch", "--literal-pathspecs", ...args],
    {
      cwd,
      encoding: "utf8",
      input,
      stdio: ["pipe", "pipe", "ignore"],
      maxBuffer: 512 * 1024 + 1,
    },
  );
  if (Buffer.byteLength(out) > 512 * 1024) {
    throw new Error("Change preview exceeds 512 KiB");
  }
  return out;
}

function fingerprint(bytes: Buffer): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function names(cwd: string, head: string): Set<string> {
  const paths = new Set<string>();
  for (const args of [
    [
      "diff",
      "--relative",
      "--no-ext-diff",
      "--no-textconv",
      "--no-renames",
      "--name-only",
      "-z",
      head,
      "--",
      ".",
    ],
    ["ls-files", "--others", "--exclude-standard", "-z", "--", "."],
  ]) {
    for (const name of git(cwd, args).split("\0")) {
      if (!name) continue;
      if (paths.size >= 500) throw new Error("Too many working tree changes");
      paths.add(name);
    }
  }
  return paths;
}

function privatePath(name: string): boolean {
  for (const part of name.split(/[\\/]/)) {
    if (!part || part === "." || part === "..") throw new Error("Invalid path");
    const lower = part.toLowerCase();
    if (
      PRIVATE.has(lower) ||
      lower.startsWith(".env") ||
      lower.endsWith(".pem") ||
      lower.endsWith(".key")
    ) {
      return true;
    }
  }
  return false;
}

function readTurnFile(cwd: string, name: string): Buffer | null {
  if (privatePath(name)) throw new Error("Skipped private file");
  const root = realpathSync(cwd);
  const path = resolve(root, name);
  const rel = relative(root, path);
  if (!rel || rel.startsWith("..") || isAbsolute(rel)) {
    throw new Error("Unsupported path");
  }
  if (!existsSync(path)) return null;
  const meta = lstatSync(path);
  const real = realpathSync(path);
  if (!meta.isFile() || (real !== root && !real.startsWith(root + sep))) {
    throw new Error("Unsupported path");
  }
  const data = readFileSync(path);
  if (data.length > 262144) throw new Error("Binary or large file");
  if (data.includes(0)) throw new Error("Binary or large file");
  data.toString("utf8");
  if (Buffer.from(data.toString("utf8"), "utf8").compare(data) !== 0) {
    throw new Error("Binary or large file");
  }
  return data;
}

function capture(cwd: string): Snapshot {
  let head: string;
  try {
    head = git(cwd, ["rev-parse", "--verify", "HEAD"]).trim();
  } catch {
    head = git(cwd, ["hash-object", "-t", "tree", "--stdin"], "").trim();
  }
  const dirty = new Map<string, Buffer | null>();
  const excluded = new Set<string>();
  let bytes = 0;
  for (const path of names(cwd, head)) {
    try {
      const data = readTurnFile(cwd, path);
      bytes += data?.length ?? 0;
      if (bytes > 8 * 1024 * 1024) throw new Error("Working tree too large");
      dirty.set(path, data);
    } catch (error) {
      if (error instanceof Error && error.message === "Working tree too large") throw error;
      excluded.add(path);
    }
  }
  return { cwd, head, dirty, excluded };
}

function blobAt(cwd: string, head: string, path: string): Buffer | null | undefined {
  const spec = `${head}:./${path}`;
  try {
    git(cwd, ["cat-file", "-e", spec]);
  } catch {
    return null;
  }
  try {
    const text = git(cwd, ["cat-file", "blob", spec]);
    if (text.includes("\0")) return undefined;
    const bytes = Buffer.from(text, "utf8");
    if (bytes.toString("utf8") !== text) return undefined;
    return bytes;
  } catch {
    return undefined;
  }
}

function patchOf(before: Buffer | null, after: Buffer | null): { patch: string; added: number; removed: number } {
  const dir = mkdtempSync(join(tmpdir(), "saturn-turn-"));
  try {
    writeFileSync(join(dir, "before"), before ?? Buffer.alloc(0));
    writeFileSync(join(dir, "after"), after ?? Buffer.alloc(0));
    let body = "";
    try {
      body = execFileSync(
        "git",
        ["diff", "--no-index", "--no-ext-diff", "--no-textconv", "--no-color", "--", "before", "after"],
        { cwd: dir, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
      );
    } catch (error) {
      const status = (error as { status?: number; stdout?: string }).status;
      if (status !== 1) throw new Error("Unable to compare files");
      body = String((error as { stdout?: string }).stdout ?? "");
    }
    const at = body.indexOf("\n@@ ");
    const patch = at >= 0 ? body.slice(at + 1).replace(/\n$/, "") : "";
    return {
      patch,
      added: patch.split("\n").filter((line) => line.startsWith("+")).length,
      removed: patch.split("\n").filter((line) => line.startsWith("-")).length,
    };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function diffSnapshot(snapshot: Snapshot): ChangeSet {
  const paths = names(snapshot.cwd, snapshot.head);
  for (const path of snapshot.dirty.keys()) paths.add(path);
  const files: ChangeFile[] = [];
  let size = 0;
  let skipped = 0;
  for (const path of paths) {
    if (snapshot.excluded.has(path)) {
      skipped += 1;
      continue;
    }
    let after: Buffer | null;
    try {
      after = readTurnFile(snapshot.cwd, path);
    } catch {
      skipped += 1;
      continue;
    }
    let before: Buffer | null;
    if (snapshot.dirty.has(path)) {
      before = snapshot.dirty.get(path) ?? null;
    } else {
      const blob = blobAt(snapshot.cwd, snapshot.head, path);
      if (blob === undefined) {
        skipped += 1;
        continue;
      }
      before = blob;
    }
    if ((before === null && after === null) || (before && after && before.equals(after))) continue;
    if (size >= 512 * 1024 || files.length >= 100) {
      skipped += 1;
      continue;
    }
    const compared = patchOf(before, after);
    size += compared.patch.length;
    files.push({
      before: before ? fingerprint(before) : null,
      after: after ? fingerprint(after) : null,
      path,
      added: compared.added,
      removed: compared.removed,
      patch: compared.patch,
      created: before === null,
      deleted: after === null,
    });
  }
  return { total: files.length, files, skipped };
}

function historyOf(catalog: CatalogService, id: string): StoredTurn[] {
  const raw = catalog.kv(`turns:${id}`);
  if (!raw) return [];
  try {
    const records = JSON.parse(raw) as StoredTurn[];
    return Array.isArray(records) ? records : [];
  } catch {
    return [];
  }
}

function saveHistory(catalog: CatalogService, id: string, records: StoredTurn[]): void {
  catalog.setKv(`turns:${id}`, JSON.stringify(records));
}

function normalPath(path: string): boolean {
  if (!path || path.startsWith("/") || path.includes("\\")) return false;
  return path.split("/").every((part) => part && part !== "." && part !== ".." && part !== ".git");
}

function currentBytes(cwd: string, path: string): Buffer | null {
  return readTurnFile(cwd, path);
}

function writeAtomic(path: string, bytes: Buffer, original: Buffer | null): void {
  const parent = dirname(path);
  const tmp = join(parent, `.saturn-restore-${createHash("sha1").update(path + Date.now()).digest("hex")}`);
  const mode = original && existsSync(path) ? statSync(path).mode : 0o644;
  writeFileSync(tmp, bytes);
  chmodSync(tmp, mode);
  if (original) {
    const latest = existsSync(path) ? readFileSync(path) : null;
    if (!latest || !latest.equals(original)) {
      unlinkSync(tmp);
      throw new Error("File changed during restore");
    }
  } else if (existsSync(path)) {
    unlinkSync(tmp);
    throw new Error("File changed during restore");
  }
  renameSync(tmp, path);
}

function applyPatch(current: Buffer | null, patch: string, redo: boolean): Buffer {
  const dir = mkdtempSync(join(tmpdir(), "saturn-restore-"));
  try {
    const scratch = join(dir, "content");
    writeFileSync(scratch, current ?? Buffer.alloc(0));
    if (patch) {
      writeFileSync(join(dir, "edit.patch"), `--- a/content\n+++ b/content\n${patch}\n`);
      const args = ["apply", "--no-index", "--whitespace=nowarn"];
      if (!redo) args.push("--reverse");
      args.push("edit.patch");
      try {
        execFileSync("git", args, { cwd: dir, stdio: ["ignore", "ignore", "ignore"] });
      } catch {
        throw new Error("Could not apply the recorded change");
      }
    }
    return readFileSync(scratch);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** Per-turn file checkpoints, plan files, and context usage for the Bun daemon. */
export class ChatHistory {
  private readonly pending = new Map<string, Pending>();
  private readonly catalog: CatalogService;

  constructor(catalog: CatalogService) {
    this.catalog = catalog;
  }

  begin(session: Session, plan: boolean): void {
    let before: Snapshot | null = null;
    try {
      before = capture(session.cwd);
    } catch {
      before = null;
    }
    this.pending.set(session.id, {
      start: Date.now(),
      plan,
      reply: null,
      busy: false,
      before,
    });
  }

  cancel(id: string): void {
    this.pending.delete(id);
  }

  observeAssistant(id: string, reply: string): void {
    const turn = this.pending.get(id);
    if (turn) turn.reply = reply;
  }

  observeStatus(id: string, busy: boolean): void {
    const turn = this.pending.get(id);
    if (!turn) return;
    if (busy) {
      turn.busy = true;
      return;
    }
    if (!turn.busy) return;
    this.pending.delete(id);
    if (!turn.reply) return;
    let changes: ChangeSet | null = null;
    try {
      changes = turn.before ? diffSnapshot(turn.before) : null;
    } catch {
      changes = null;
    }
    const records = historyOf(this.catalog, id).filter((entry) => entry.id !== turn.reply);
    records.push({
      id: turn.reply,
      plan: turn.plan,
      ms: Date.now() - turn.start,
      changes,
    });
    let size = 0;
    for (let i = records.length - 1; i >= 0; i--) {
      size += JSON.stringify(records[i]?.changes ?? null).length;
      if (size > 4 * 1024 * 1024 && records[i]) records[i]!.changes = null;
    }
    if (records.length > 200) records.splice(0, records.length - 200);
    saveHistory(this.catalog, id, records);
  }

  history(id: string): TurnRecord[] {
    return historyOf(this.catalog, id);
  }

  context(id: string): { used?: number | null; limit?: number | null } | null {
    const raw = this.catalog.kv(`context:${id}`);
    if (!raw) return null;
    try {
      return JSON.parse(raw) as { used?: number | null; limit?: number | null };
    } catch {
      return null;
    }
  }

  setContext(
    id: string,
    used: number | null | undefined,
    limit: number | null | undefined,
    reset: boolean,
  ): void {
    const value = this.context(id) ?? {};
    if (reset) value.used = null;
    if (used != null) value.used = used;
    if (limit != null) value.limit = limit;
    this.catalog.setKv(`context:${id}`, JSON.stringify(value));
  }

  savePlan(session: Session, filename: string, text: string): string {
    if (session.archived || session.access === "readonly") {
      throw new Error("Open a writable chat first");
    }
    const stem = filename.endsWith(".md") ? filename.slice(0, -3) : "";
    if (!stem || stem.length > 240 || !/^[\p{L}\p{N}-]+$/u.test(stem)) {
      throw new Error("Invalid plan filename");
    }
    if (!text.trim() || Buffer.byteLength(text) > 512 * 1024) {
      throw new Error("Empty or oversized plan");
    }
    const dir = realpathSync(session.cwd);
    const dest = join(dir, filename);
    try {
      writeFileSync(dest, text, { flag: "wx" });
    } catch (error) {
      if ((error as { code?: string }).code === "EEXIST") {
        throw new Error("File exists");
      }
      throw error;
    }
    return filename;
  }

  restore(session: Session, request: RestoreRequest, busy: boolean): boolean {
    if (session.archived || busy || session.access === "readonly") {
      throw new Error("Open an idle, writable chat first");
    }
    const records = historyOf(this.catalog, request.id);
    const record = records.find((entry) => entry.id === request.message);
    if (!record) throw new Error("Turn unavailable");
    const file = record.changes?.files.find((entry) => entry.path === request.path);
    if (!file) throw new Error("Change unavailable");
    const from = request.redo ? "before" : "after";
    const to = request.redo ? "after" : "before";
    if (!(from in file) || !(to in file) || file.deleted !== false) {
      throw new Error("This change cannot be restored");
    }
    if (!normalPath(request.path)) throw new Error("Invalid change path");
    const root = realpathSync(session.cwd);
    const path = join(root, request.path);
    const parent = dirname(path);
    if (!existsSync(parent) || realpathSync(parent) !== parent) {
      throw new Error("Folder moved since this turn");
    }
    const current = currentBytes(session.cwd, request.path);
    const currentHash = current ? fingerprint(current) : null;
    if (currentHash !== (file[from] ?? null)) {
      throw new Error("File changed since this turn. Your newer edits were kept.");
    }
    const bytes = applyPatch(current, file.patch ?? "", request.redo);
    if (file[to] == null) {
      if (bytes.length || file.created !== true || request.redo) {
        throw new Error("Invalid file removal");
      }
      const untracked = git(session.cwd, [
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
        "--",
        request.path,
      ]);
      if (untracked !== `${request.path}\0`) {
        throw new Error("File is now tracked or ignored. Kept it.");
      }
      const again = currentBytes(session.cwd, request.path);
      if ((again === null) !== (current === null) || (again && current && !again.equals(current))) {
        throw new Error("File changed during restore");
      }
      unlinkSync(path);
    } else {
      if (file[to] !== fingerprint(bytes)) {
        throw new Error("Original contents could not be verified");
      }
      writeAtomic(path, bytes, current);
    }
    return true;
  }

  rewindFiles(
    session: Session,
    messages: string[],
    redo: boolean,
    chat: { busy: boolean; approvals: unknown[]; items: { id: string }[] } | null,
    restoreOne: (request: RestoreRequest) => boolean,
  ): number {
    const records = historyOf(this.catalog, session.id);
    if (!messages.length || messages.length > records.length) {
      throw new Error("No saved checkpoint");
    }
    const range = records.slice(records.length - messages.length);
    if (!chat) throw new Error("Open the conversation first");
    if (
      chat.busy ||
      chat.approvals.length ||
      chat.items.at(-1)?.id !== messages.at(-1)
    ) {
      throw new Error("Conversation changed. Review the latest turn first.");
    }
    const ops: { request: RestoreRequest; file: ChangeFile }[] = [];
    for (let i = 0; i < range.length; i++) {
      const record = range[i]!;
      const message = messages[i]!;
      const changes = record.changes;
      if (record.id !== message || changes?.skipped !== 0) {
        throw new Error("Incomplete or stale checkpoint");
      }
      if (!changes.files) throw new Error("Missing file history");
      for (const file of changes.files) {
        if (file.deleted !== false || !("before" in file) || !("after" in file)) {
          throw new Error("Unsupported file change");
        }
        if (!file.path) throw new Error("Missing path");
        ops.push({
          request: { id: session.id, message, path: file.path, redo },
          file,
        });
      }
    }
    if (!ops.length || ops.length > 200) {
      throw new Error("Select a range with 1 to 200 file changes");
    }
    if (!redo) ops.reverse();
    const hashes = new Map<string, string | null>();
    const from = redo ? "before" : "after";
    const to = redo ? "after" : "before";
    for (const op of ops) {
      if (!hashes.has(op.request.path)) {
        const current = currentBytes(session.cwd, op.request.path);
        hashes.set(op.request.path, current ? fingerprint(current) : null);
      }
      if (hashes.get(op.request.path) !== (op.file[from] ?? null)) {
        throw new Error(`${op.request.path} changed outside the selected turns. No changes applied.`);
      }
      hashes.set(op.request.path, op.file[to] ?? null);
    }
    for (let i = 0; i < ops.length; i++) {
      try {
        restoreOne(ops[i]!.request);
      } catch (error) {
        const failed: string[] = [];
        for (let j = i - 1; j >= 0; j--) {
          try {
            restoreOne({ ...ops[j]!.request, redo: !redo });
          } catch {
            failed.push(ops[j]!.request.path);
          }
        }
        if (failed.length) {
          throw new Error(
            `Restore failed. Check these files after rollback: ${failed.join(", ")}`,
          );
        }
        throw error;
      }
    }
    return hashes.size;
  }
}

export function planningDrivers(): Set<string> {
  return new Set(["claude", "pi", "codex"]);
}
