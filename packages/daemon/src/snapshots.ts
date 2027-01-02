import { execFileSync } from "node:child_process";
import {
  appendFileSync,
  closeSync,
  existsSync,
  fstatSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  unlinkSync,
  writeFileSync,
  writeSync,
} from "node:fs";
import { basename, join } from "node:path";
import type { ImageUpload, Snapshot } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import type { ChatService } from "./chat.ts";
import type { SaturnPaths } from "./home.ts";

const MAX_FILE = 256 << 20;
const MAX_IMAGE_READ = 16 << 20;

type Emit = (event: string, data: unknown) => void;

function plain(name: string): boolean {
  return (
    !!name &&
    name.length <= 120 &&
    !name.startsWith(".") &&
    [...name].every((char) => /[A-Za-z0-9._-]/.test(char))
  );
}

export function snapshotKind(name: string): Snapshot["kind"] | null {
  if (!plain(name)) return null;
  const ext = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
  if (ext === "png" || ext === "jpg" || ext === "jpeg" || ext === "webp") return "image";
  if (ext === "mp4" || ext === "webm" || ext === "mkv") return "video";
  return null;
}

export function tmpDir(state: string, sid: string): string {
  if (!plain(sid) || sid.includes(".")) throw new Error(`not a session id: ${JSON.stringify(sid)}`);
  return join(state, "tmp", sid);
}

export function snapshotDir(state: string, sid: string): string {
  return join(tmpDir(state, sid), "snapshots");
}

function snapshotFile(state: string, sid: string, name: string): { path: string; kind: Snapshot["kind"] } {
  const kind = snapshotKind(name);
  if (!kind) {
    throw new Error(
      `${JSON.stringify(name)} is not a snapshot name (letters, digits, - _ . and a png, jpg, webp, mp4, webm or mkv ending)`,
    );
  }
  return { path: join(snapshotDir(state, sid), name), kind };
}

function describe(path: string, snapshotKindValue: Snapshot["kind"]): Snapshot {
  const meta = statSync(path);
  return {
    name: path.slice(path.lastIndexOf("/") + 1),
    path,
    size: meta.size,
    at: meta.mtimeMs,
    kind: snapshotKindValue,
  };
}

function removeStale(folder: string): void {
  if (!existsSync(folder)) return;
  for (const name of readdirSync(folder)) {
    const inner = name.startsWith(".") && name.endsWith(".partial") ? name.slice(1, -".partial".length) : null;
    if (!inner || !snapshotKind(inner)) continue;
    const path = join(folder, name);
    try {
      if (Date.now() - statSync(path).mtimeMs >= 900_000) unlinkSync(path);
    } catch {
      // The partial file disappeared while we walked the folder.
    }
  }
}

/** Writes a snapshot, or adds to the end of one when `append` is set, so a long recording can come in pieces. */
export function writeSnapshot(
  state: string,
  sid: string,
  name: string,
  bytes: Buffer,
  append: boolean,
): Snapshot {
  const target = snapshotFile(state, sid, name);
  const had = append && existsSync(target.path) ? statSync(target.path).size : 0;
  if (had + bytes.length > MAX_FILE) throw new Error("a snapshot can be at most 256 MB");
  mkdirSync(snapshotDir(state, sid), { recursive: true });
  if (append) appendFileSync(target.path, bytes);
  else writeFileSync(target.path, bytes);
  return describe(target.path, target.kind);
}

/** Only publish a recording after the last contiguous chunk. A retry from offset zero replaces an interrupted upload. */
export function stageSnapshot(
  state: string,
  sid: string,
  name: string,
  bytes: Buffer,
  offset: number,
  eof: boolean,
): Snapshot {
  const target = snapshotFile(state, sid, name);
  if (!bytes.length || offset > MAX_FILE || bytes.length > MAX_FILE - offset) {
    throw new Error("Invalid or oversized snapshot chunk");
  }
  const folder = snapshotDir(state, sid);
  mkdirSync(folder, { recursive: true });
  const temp = join(folder, `.${name}.partial`);
  if (offset === 0) {
    removeStale(folder);
    try {
      unlinkSync(temp);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
  }
  const fd = openSync(temp, offset === 0 ? "wx" : "a");
  try {
    if (fstatSync(fd).size !== offset) throw new Error("Unexpected snapshot offset");
    writeSync(fd, bytes);
  } finally {
    closeSync(fd);
  }
  if (eof) {
    renameSync(temp, target.path);
    return describe(target.path, target.kind);
  }
  return describe(temp, target.kind);
}

export function listSnapshots(state: string, sid: string): Snapshot[] {
  const folder = snapshotDir(state, sid);
  removeStale(folder);
  if (!existsSync(folder)) return [];
  return readdirSync(folder)
    .map((name) => {
      const kind = snapshotKind(name);
      if (!kind) return null;
      try {
        return describe(join(folder, name), kind);
      } catch {
        return null;
      }
    })
    .filter((item): item is Snapshot => !!item)
    .sort((a, b) => a.at - b.at || a.name.localeCompare(b.name));
}

/** An image's bytes, so the desktop can attach an earlier screenshot to a chat message. */
export function readSnapshotImage(state: string, sid: string, name: string): Buffer {
  const target = snapshotFile(state, sid, name);
  if (target.kind !== "image") throw new Error(`${name} is not an image`);
  if (statSync(target.path).size > MAX_IMAGE_READ) throw new Error(`${name} is too large to attach`);
  return readFileSync(target.path);
}

export function removeSnapshot(state: string, sid: string, name: string): void {
  const target = snapshotFile(state, sid, name);
  try {
    unlinkSync(target.path);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
}

/** A file the user attached to a session's first prompt, under `<state>/tmp/<session>/files`. */
export function attachFile(state: string, sid: string, name: string, bytes: Buffer): string {
  const dir = join(tmpDir(state, sid), "files");
  const base = basename(name);
  let clean = [...base.replace(/^\.+/, "")]
    .map((char) => (/[\p{L}\p{N}_\-. ]/u.test(char) ? char : "_"))
    .join("")
    .slice(0, 120);
  if (!clean.trim()) clean = "file";
  const dot = clean.lastIndexOf(".");
  const stem = dot > 0 ? clean.slice(0, dot) : clean;
  const ext = dot > 0 ? clean.slice(dot) : "";
  mkdirSync(dir, { recursive: true });
  let path = join(dir, clean);
  let n = 2;
  while (existsSync(path)) {
    path = join(dir, `${stem}-${n}${ext}`);
    n += 1;
  }
  writeFileSync(path, bytes);
  return path;
}

/** Deletes a session's tmp folder with everything in it. */
export function clearTmp(state: string, sid: string): void {
  try {
    rmSync(tmpDir(state, sid), { recursive: true, force: true });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
}

/** Deletes the tmp folders of sessions that `keep` no longer wants. */
export function sweepTmp(state: string, keep: (id: string) => boolean): void {
  const root = join(state, "tmp");
  if (!existsSync(root)) return;
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    if (entry.isDirectory() && !keep(entry.name)) {
      rmSync(join(root, entry.name), { recursive: true, force: true });
    }
  }
}

function frameTimes(duration: number, marks: number[]): number[] {
  const count = Math.min(8, Math.max(1, Math.ceil(duration / 3)));
  const times = marks
    .map((ms) => ms / 1000)
    .filter((time) => time <= duration + 0.5)
    .map((time) => Math.min(time + 0.2, Math.max(duration - 0.15, 0)));
  times.sort((a, b) => a - b);
  const unique: number[] = [];
  for (const time of times) {
    if (!unique.length || Math.abs(time - unique[unique.length - 1]!) >= 0.5) unique.push(time);
  }
  if (unique.length > 8) {
    return Array.from({ length: 8 }, (_, i) => unique[Math.round((i * (unique.length - 1)) / 7)]!);
  }
  const context = Array.from({ length: count }, (_, i) => ((i + 0.5) * duration) / count);
  while (unique.length < 8 && context.length) {
    let best = 0;
    let gap = -1;
    for (let i = 0; i < context.length; i++) {
      const distance = unique.reduce(
        (min, time) => Math.min(min, Math.abs(time - context[i]!)),
        Number.POSITIVE_INFINITY,
      );
      if (distance > gap) {
        gap = distance;
        best = i;
      }
    }
    if (gap < 0.5) break;
    unique.push(context.splice(best, 1)[0]!);
  }
  unique.sort((a, b) => a - b);
  return unique;
}

/** Session screenshots and recordings under the daemon state folder. */
export class SnapshotService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly chats: ChatService;

  constructor(
    catalog: CatalogService,
    paths: SaturnPaths,
    emit: Emit,
    chats: ChatService,
  ) {
    this.catalog = catalog;
    this.paths = paths;
    this.emit = emit;
    this.chats = chats;
  }

  supports(method: string): boolean {
    return (
      method === "snapshots.list" ||
      method === "snapshots.write" ||
      method === "snapshots.send" ||
      method === "snapshots.read" ||
      method === "snapshots.remove"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    const session = String(params.session ?? "");
    this.catalog.session(session);
    if (method === "snapshots.list") return listSnapshots(this.paths.state, session);
    if (method === "snapshots.write") return this.write(session, params);
    if (method === "snapshots.read") return this.read(session, String(params.name ?? ""));
    if (method === "snapshots.remove") {
      removeSnapshot(this.paths.state, session, String(params.name ?? ""));
      this.emit("snapshots.changed", { session });
      return null;
    }
    if (method === "snapshots.send") return this.send(session, params);
    throw new Error(`Unknown snapshot method: ${method}`);
  }

  private write(session: string, params: Record<string, unknown>): Snapshot {
    const current = this.catalog.session(session);
    if (current.settledAt != null) {
      throw new Error(`${current.title} is settled; its snapshots are gone`);
    }
    const name = String(params.name ?? "");
    const bytes = Buffer.from(String(params.data ?? ""), "base64");
    let snap: Snapshot;
    if (params.offset != null || params.eof != null) {
      if (params.offset == null || params.eof == null) {
        throw new Error("Snapshot chunks require offset and eof");
      }
      snap = stageSnapshot(
        this.paths.state,
        session,
        name,
        bytes,
        Number(params.offset),
        params.eof === true,
      );
    } else {
      snap = writeSnapshot(this.paths.state, session, name, bytes, params.append === true);
    }
    if (params.eof !== false) this.emit("snapshots.changed", { session });
    return snap;
  }

  private read(session: string, name: string): ImageUpload {
    const bytes = readSnapshotImage(this.paths.state, session, name);
    const ext = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
    return {
      mediaType: ext === "jpg" || ext === "jpeg" ? "image/jpeg" : ext === "webp" ? "image/webp" : "image/png",
      data: bytes.toString("base64"),
    };
  }

  private async send(session: string, params: Record<string, unknown>): Promise<boolean | null> {
    const current = this.catalog.session(session);
    if (current.view !== "chat" || current.archived) throw new Error("Open an active chat first");
    const name = String(params.name ?? "");
    if (!name.endsWith(".mp4") || snapshotKind(name) !== "video") throw new Error("Select an MP4 recording");
    const path = snapshotFile(this.paths.state, session, name).path;
    const marks = Array.isArray(params.marks) ? params.marks.map(Number) : [];
    if (marks.length > 4096) throw new Error("Too many drawing timestamps");
    const duration = Number(
      execFileSync(
        "ffprobe",
        [
          "-v",
          "error",
          "-protocol_whitelist",
          "file",
          "-format_whitelist",
          "mov",
          "-show_entries",
          "format=duration",
          "-of",
          "csv=p=0",
          path,
        ],
        { encoding: "utf8" },
      ).trim(),
    );
    if (!Number.isFinite(duration) || duration <= 0 || duration > 3600) {
      throw new Error("Invalid video duration");
    }
    const images: ImageUpload[] = [];
    const times: string[] = [];
    for (const timestamp of frameTimes(duration, marks)) {
      const output = execFileSync(
        "ffmpeg",
        [
          "-v",
          "error",
          "-protocol_whitelist",
          "file",
          "-format_whitelist",
          "mov",
          "-ss",
          timestamp.toFixed(3),
          "-i",
          path,
          "-frames:v",
          "1",
          "-vf",
          "scale=w='min(iw,2000)':h='min(ih,1440)':force_original_aspect_ratio=decrease",
          "-f",
          "image2pipe",
          "-vcodec",
          "mjpeg",
          "-q:v",
          "2",
          "-",
        ],
        { encoding: "buffer", maxBuffer: 20 << 20 },
      );
      if (!output.length) continue;
      times.push(`${timestamp.toFixed(2)}s`);
      images.push({ mediaType: "image/jpeg", data: output.toString("base64") });
    }
    if (!images.length) {
      throw new Error("No frames could be read. The recording is still available in Snapshots.");
    }
    let text = `Review my screen recording. The frames are in order at ${times.join(", ")}. Describe the relevant UI or bug and ask if my intent is unclear.`;
    if (params.microphone === true) {
      throw new Error("Configure SATURN_WHISPER_MODEL and whisper-cli on the selected machine");
    }
    this.chats.sendMedia(session, text, images);
    if (params.cleanup === true) {
      let removed = false;
      try {
        removeSnapshot(this.paths.state, session, name);
        removed = true;
      } catch {
        removed = false;
      }
      this.emit("snapshots.changed", { session });
      return removed;
    }
    return null;
  }
}
