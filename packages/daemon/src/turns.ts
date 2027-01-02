/** Per-turn working tree deltas, matching saturnd's chat.turns and chat.restoreFile. */
import { createHash } from "node:crypto";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import type { ChatItem, Session, TurnRecord } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";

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

function git(cwd: string, args: string[], input?: string): string {
  const proc = Bun.spawnSync(["git", "--no-lazy-fetch", "--literal-pathspecs", ...args], {
    cwd,
    stdin: input == null ? "ignore" : Buffer.from(input),
    stdout: "pipe",
    stderr: "pipe",
  });
  if (proc.exitCode !== 0) throw new Error(proc.stderr.toString() || "git failed");
  return proc.stdout.toString();
}

function names(cwd: string, head: string): Set<string> {
  const paths = new Set<string>();
  for (const args of [
    ["diff", "--relative", "--no-ext-diff", "--no-textconv", "--no-renames", "--name-only", "-z", head, "--", "."],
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
  for (const part of name.split("/")) {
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

function read(cwd: string, name: string): Buffer | null {
  if (privatePath(name) || name.split("/").some((part) => part === ".." || part === "")) {
    throw new Error("Skipped private file");
  }
  const root = realpathSync(cwd);
  const path = join(root, name);
  if (!existsSync(path)) return null;
  const meta = lstatSync(path);
  if (!meta.isFile() || !realpathSync(path).startsWith(root)) throw new Error("Unsupported path");
  const data = readFileSync(path);
  if (data.length > 262144 || data.includes(0)) throw new Error("Binary or large file");
  data.toString("utf8");
  return data;
}

function fingerprint(bytes: Buffer): string {
  return createHash("sha256").update(bytes).digest("hex");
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
      const data = read(cwd, path);
      bytes += data?.length ?? 0;
      if (bytes > 8 * 1024 * 1024) throw new Error("Working tree too large");
      dirty.set(path, data);
    } catch {
      excluded.add(path);
    }
  }
  return { cwd, head, dirty, excluded };
}

function diff(snapshot: Snapshot): TurnRecord["changes"] {
  const paths = names(snapshot.cwd, snapshot.head);
  for (const path of snapshot.dirty.keys()) paths.add(path);
  const dir = mkdtempSync(join(tmpdir(), "saturn-turn-"));
  const files: NonNullable<TurnRecord["changes"]>["files"] = [];
  let size = 0;
  let skipped = 0;
  try {
    for (const path of paths) {
      if (snapshot.excluded.has(path)) {
        skipped += 1;
        continue;
      }
      let after: Buffer | null;
      try {
        after = read(snapshot.cwd, path);
      } catch {
        skipped += 1;
        continue;
      }
      let before: Buffer | null | undefined = snapshot.dirty.has(path)
        ? snapshot.dirty.get(path)!
        : undefined;
      if (before === undefined) {
        const spec = `${snapshot.head}:./${path}`;
        try {
          git(snapshot.cwd, ["cat-file", "-e", spec]);
          const text = git(snapshot.cwd, ["cat-file", "blob", spec]);
          if (text.includes("\0")) {
            skipped += 1;
            continue;
          }
          before = Buffer.from(text);
        } catch {
          before = null;
        }
      }
      if ((before?.equals(after ?? Buffer.alloc(0)) && before !== null && after !== null) || (before === null && after === null)) {
        continue;
      }
      if (before && after && before.equals(after)) continue;
      if (size >= 512 * 1024 || files.length >= 100) {
        skipped += 1;
        continue;
      }
      writeFileSync(join(dir, "before"), before ?? Buffer.alloc(0));
      writeFileSync(join(dir, "after"), after ?? Buffer.alloc(0));
      const compared = Bun.spawnSync(
        ["git", "diff", "--no-index", "--no-ext-diff", "--no-textconv", "--no-color", "--", "before", "after"],
        { cwd: dir, stdout: "pipe", stderr: "pipe" },
      );
      if (compared.exitCode !== 0 && compared.exitCode !== 1) throw new Error("Unable to compare files");
      const body = compared.stdout.toString();
      const at = body.indexOf("\n@@ ");
      const patch = at >= 0 ? body.slice(at + 1).replace(/\n$/, "") : "";
      const added = patch.split("\n").filter((line) => line.startsWith("+")).length;
      const removed = patch.split("\n").filter((line) => line.startsWith("-")).length;
      size += patch.length;
      files.push({
        path,
        added,
        removed,
        patch,
        created: before == null,
        deleted: after == null,
        before: before ? fingerprint(before) : null,
        after: after ? fingerprint(after) : null,
      } as never);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  return { total: files.length, files, skipped };
}

export class Turns {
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

  observeItem(sessionId: string, item: ChatItem): void {
    const turn = this.pending.get(sessionId);
    if (turn && item.kind === "assistant") turn.reply = item.id;
  }

  observeStatus(sessionId: string, busy: boolean): void {
    const turn = this.pending.get(sessionId);
    if (!turn) return;
    if (busy) {
      turn.busy = true;
      return;
    }
    if (!turn.busy) return;
    this.pending.delete(sessionId);
    if (!turn.reply) return;
    const changes = turn.before ? safeDiff(turn.before) : null;
    const records = this.history(sessionId).filter((record) => record.id !== turn.reply);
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
    this.catalog.setKv(`turns:${sessionId}`, JSON.stringify(records.slice(-200)));
  }

  history(id: string): TurnRecord[] {
    const raw = this.catalog.kv(`turns:${id}`);
    if (!raw) return [];
    try {
      const records = JSON.parse(raw) as TurnRecord[];
      return Array.isArray(records) ? records : [];
    } catch {
      return [];
    }
  }

  restore(session: Session, message: string, path: string, redo: boolean, busy: boolean): boolean {
    if (session.archived || busy || session.access === "readonly") {
      throw new Error("Open an idle, writable chat first");
    }
    const record = this.history(session.id).find((entry) => entry.id === message);
    if (!record) throw new Error("Turn unavailable");
    const file = record.changes?.files.find((entry) => entry.path === path) as
      | (TurnRecord["changes"] extends infer C ? (C extends { files: (infer F)[] } ? F : never) : never) & {
          before?: string | null;
          after?: string | null;
          deleted?: boolean;
          created?: boolean;
          patch?: string;
        }
      | undefined;
    if (!file) throw new Error("Change unavailable");
    const from = redo ? "before" : "after";
    const to = redo ? "after" : "before";
    if (!(from in file) || !(to in file) || file.deleted) throw new Error("This change cannot be restored");
    if (path.split("/").some((part) => !part || part === "." || part === ".." || part === ".git")) {
      throw new Error("Invalid change path");
    }
    const root = realpathSync(session.cwd);
    const full = resolve(root, path);
    if (relative(root, full).startsWith("..")) throw new Error("Invalid change path");
    if (existsSync(dirname(full)) && realpathSync(dirname(full)) !== resolve(root, dirname(path))) {
      throw new Error("Folder moved since this turn");
    }
    const current = read(session.cwd, path);
    const currentPrint = current ? fingerprint(current) : null;
    if (currentPrint !== (file[from] ?? null)) {
      throw new Error("File changed since this turn. Your newer edits were kept.");
    }
    const dir = mkdtempSync(join(tmpdir(), "saturn-restore-"));
    try {
      const scratch = join(dir, "content");
      writeFileSync(scratch, current ?? Buffer.alloc(0));
      const patch = file.patch ?? "";
      if (patch) {
        writeFileSync(join(dir, "edit.patch"), `--- a/content\n+++ b/content\n${patch}\n`);
        const args = ["apply", "--no-index", "--whitespace=nowarn"];
        if (!redo) args.push("--reverse");
        args.push("edit.patch");
        const applied = Bun.spawnSync(["git", ...args], { cwd: dir, stdout: "pipe", stderr: "pipe" });
        if (applied.exitCode !== 0) throw new Error("Could not apply the recorded change");
      }
      const bytes = readFileSync(scratch);
      if (file[to] == null) {
        if (!(bytes.length === 0 && file.created && !redo)) throw new Error("Invalid file removal");
        const listed = git(session.cwd, ["ls-files", "--others", "--exclude-standard", "-z", "--", path]);
        if (listed !== `${path}\0`) throw new Error("File is now tracked or ignored. Kept it.");
        unlinkSync(full);
      } else {
        if (file[to] !== fingerprint(bytes)) throw new Error("Original contents could not be verified");
        mkdirSync(dirname(full), { recursive: true });
        writeFileSync(full, bytes);
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
    return true;
  }
}

function safeDiff(snapshot: Snapshot): TurnRecord["changes"] {
  try {
    return diff(snapshot);
  } catch {
    return null;
  }
}
