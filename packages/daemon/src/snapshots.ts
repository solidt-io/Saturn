import { execFile } from "node:child_process";
import { promisify } from "node:util";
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
import { tmpdir } from "node:os";
import { mkdtempSync } from "node:fs";
import type { ImageUpload, Snapshot } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import type { ChatService } from "./chat.ts";
import type { SaturnPaths } from "./home.ts";
import { resolveWhisperModelPath } from "./voice.ts";

const run = promisify(execFile);
const maxFile = (kind: Snapshot["kind"]) => kind === "video" ? 8 * 1024 ** 3 : 256 * 1024 ** 2;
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
  if (had + bytes.length > maxFile(target.kind)) throw new Error("Snapshot exceeds the file size limit");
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
  if (!bytes.length || !Number.isSafeInteger(offset) || offset < 0 || bytes.length > maxFile(target.kind) - offset) {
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
    if (target.kind === "video") {
      rmSync(target.path + ".marks.json", { force: true });
      rmSync(target.path + ".drawings", { recursive: true, force: true });
    }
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

function drawingName(index: number, ms: number): string {
  return `${String(index + 1).padStart(6, "0")}-${Math.round(ms)}ms.jpg`;
}

// Keep a single chat turn manageable. The full recording and drawing times remain available.
const MAX_CONTEXT = 60;
const MAX_JPEG_BYTES = 15 * 1024 ** 2;

function spread<T>(items: T[], count: number): T[] {
  if (items.length <= count) return items;
  if (count === 1) return [items[Math.floor(items.length / 2)]!];
  return Array.from({ length: count }, (_, i) => items[Math.round(i * (items.length - 1) / (count - 1))]!);
}

export function frameTimes(duration: number, marks: number[]): number[] {
  const drawing: number[] = [];
  for (const ms of marks.filter(Number.isFinite).sort((a, b) => a - b)) {
    if (ms < 0 || ms > (duration + 0.5) * 1000) continue;
    const time = Math.min(ms / 1000 + 0.2, Math.max(duration - 0.15, 0));
    if (!drawing.length || time - drawing.at(-1)! >= 0.5) drawing.push(time);
  }
  // Sample short demos every three seconds, then grow the sample with runtime.
  const count = Math.ceil(Math.min(duration / 3, 20 + Math.max(0, duration - 60) / 15, MAX_CONTEXT));
  const context = Array.from({ length: count }, (_, i) => ((i + 0.5) * duration) / count)
    .filter(time => !drawing.some(mark => Math.abs(time - mark) < 0.5));
  const selected = spread(drawing, MAX_CONTEXT - Math.min(12, context.length));
  return selected.concat(spread(context, MAX_CONTEXT - selected.length)).sort((a, b) => a - b);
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
      method === "snapshots.drawing" ||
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
    if (method === "snapshots.drawing") {
      const { path, kind } = snapshotFile(this.paths.state, session, String(params.name ?? ""));
      const index = Number(params.drawingIndex);
      if (kind !== "video" || !existsSync(path) || this.catalog.session(session).settledAt != null) {
        throw new Error("Recording no longer available");
      }
      const marks = JSON.parse(readFileSync(path + ".marks.json", "utf8"));
      if (!Number.isSafeInteger(index) || index < 0 || !Number.isFinite(marks[index])) throw new Error("Invalid drawing index");
      const bytes = Buffer.from(String(params.data ?? ""), "base64");
      if (bytes.length > 4 * 1024 ** 2 || bytes[0] !== 255 || bytes[1] !== 216) throw new Error("Expected a JPEG drawing");
      const dir = path + ".drawings";
      mkdirSync(dir, { recursive: true });
      writeFileSync(join(dir, drawingName(index, marks[index])), bytes);
      return null;
    }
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
    if (params.eof !== false) {
      if (snap.kind === "video") {
        const metadata = snap.path + ".marks.json";
        const marks = Array.isArray(params.marks) ? params.marks.filter(Number.isFinite) : [];
        if (!params.append || params.eof) rmSync(snap.path + ".drawings", { recursive: true, force: true });
        if (marks.length) writeFileSync(metadata, JSON.stringify(marks));
        else if (!params.append || params.eof) rmSync(metadata, { force: true });
      }
      this.emit("snapshots.changed", { session });
    }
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
    const metadata = path + ".marks.json";
    const marks: number[] = Array.isArray(params.marks) && params.marks.length
      ? params.marks.map(Number)
      : existsSync(metadata) ? JSON.parse(readFileSync(metadata, "utf8")) : [];
    const duration = Number(
      (await run(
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
      )).stdout.trim(),
    );
    if (!Number.isFinite(duration) || duration <= 0) {
      throw new Error("Invalid video duration");
    }
    // Live pen-up JPEGs are independent of the context sampler. Only the chat
    // payload is size-limited. Every original stays addressable by sequence number.
    const dir = path + ".drawings";
    const saved = existsSync(dir) ? new Set(readdirSync(dir)) : new Set<string>();
    const drawings: { time: number; path: string; size: number }[] = [];
    const missing: number[] = [];
    for (const [index, ms] of marks.entries()) {
      if (!Number.isFinite(ms) || ms < 0) continue;
      const file = drawingName(index, ms);
      if (saved.has(file)) {
        const image = join(dir, file);
        drawings.push({ time: ms / 1000, path: image, size: statSync(image).size });
      } else missing.push(ms);
    }
    const frames: { time: number; jpeg: Buffer }[] = [];
    let bytes = 0;
    let pending = drawings;
    while (pending.length) {
      const size = pending.reduce((total, item) => total + item.size, 0);
      if (size <= MAX_JPEG_BYTES) break;
      pending = spread(drawings, Math.floor(pending.length * MAX_JPEG_BYTES / size));
    }
    for (const item of pending) {
      frames.push({ time: item.time, jpeg: readFileSync(item.path) });
      bytes += item.size;
    }
    const context: typeof frames = [];
    for (const timestamp of frameTimes(duration, missing)) {
      if (drawings.some(d => Math.abs(d.time - timestamp) < 0.5)) continue;
      const { stdout: output } = await run(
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
          "scale=w='min(iw,1440)':h='min(ih,1000)':force_original_aspect_ratio=decrease",
          "-f",
          "image2pipe",
          "-vcodec",
          "mjpeg",
          "-q:v",
          "4",
          "-",
        ],
        { encoding: "buffer", maxBuffer: 20 << 20 },
      );
      if (!output.length) continue;
      context.push({ time: timestamp, jpeg: output });
    }
    let extra = context;
    while (extra.length && bytes + extra.reduce((total, frame) => total + frame.jpeg.length, 0) > MAX_JPEG_BYTES) {
      extra = spread(context, extra.length - 1);
    }
    frames.push(...extra);
    if (!frames.length) {
      throw new Error("No frames could be read. The recording is still available in Snapshots.");
    }
    const selected = frames.sort((a, b) => a.time - b.time);
    const images: ImageUpload[] = selected.map(({ jpeg }) => ({ mediaType: "image/jpeg", data: jpeg.toString("base64") }));
    const times = selected.map(({ time }) => `${time.toFixed(2)}s`);
    let text = `Review my screen recording (${duration.toFixed(2)}s). The frames are in order at ${times.join(", ")}. Describe the relevant UI or bug and ask if my intent is unclear.`;
    text += `\nOriginal MP4 on the session machine: ${JSON.stringify(path)}. If you have file access, inspect additional frames there as needed.`;
    if (drawings.length) {
      text += `\nCompleted drawings: ${drawings.length} JPEGs in ${JSON.stringify(dir)} (sequence number and milliseconds in each filename). ${pending.length} included here. Inspect the remaining drawings there if you have file access.`;
    }
    const drawn = marks.filter(ms => Number.isFinite(ms) && ms >= 0 && ms <= (duration + 0.5) * 1000);
    if (drawn.length > 256) text += `\nDrawing times in milliseconds: ${JSON.stringify(metadata)}`;
    else if (drawn.length) text += `\nDrawing times: ${drawn.map(ms => (ms / 1000).toFixed(2) + "s").join(", ")}`;
    if (params.microphone === true) {
      const model = resolveWhisperModelPath(this.paths);
      const dir = mkdtempSync(join(tmpdir(), "saturn-narrate-"));
      try {
        const wav = join(dir, "narration.wav");
        const { stderr } = await run("ffmpeg", ["-nostdin", "-hide_banner", "-nostats", "-y", "-i", path,
          "-vn", "-ac", "1", "-ar", "16000", "-af", "volumedetect", wav], { encoding:"utf8", timeout: 120_000 });
        const peak = stderr.match(/max_volume:\s*(-?[\d.]+) dB/);
        if (peak && Number(peak[1]) <= -60) {
          text += "\n\nMicrophone signal was too low to transcribe. Ask for the missing instructions if needed.";
        } else if (model) {
          const lang = params.language === "da" || params.language === "en" ? params.language : "auto";
          const transcript = (await run("whisper-cli", ["--no-timestamps", "-m", model, "-l", lang, "-f", wav], {
            encoding: "utf8",
            timeout: 600_000,
          })).stdout.trim();
          if (transcript) text += "\n\nNarration:\n" + transcript;
          else text += "\n\nNo speech was transcribed. Check the original MP4 for narration.";
        } else {
          text += "\n\nNo speech model is installed. Use the original MP4 for narration if available.";
        }
      } catch {
        text += "\n\nAutomatic transcription failed. Check the original MP4 for narration before acting.";
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    }
    const latest = this.catalog.session(session);
    if (latest.settledAt != null || latest.archived || !existsSync(path)) throw new Error("Recording no longer available");
    this.chats.sendMedia(session, text, images);
    // Older desktops issue snapshots.remove on a falsy reply to a cleanup request.
    return params.cleanup === true ? true : null;
  }
}
