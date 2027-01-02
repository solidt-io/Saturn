//! Android emulators beside a session. saturnd starts and stops them, streams their screen to the UI and passes
//! touches and keys back over the emulator's gRPC endpoint. Emulators started elsewhere, by an agent or Android Studio,
//! show up too: each one advertises itself in a file under the runtime dir, with its ports and gRPC token.

import { spawn } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  openSync,
  closeSync,
} from "node:fs";
import http2 from "node:http2";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import { createServer } from "node:net";
import type {
  Avd,
  DeviceApps,
  DeviceFrame,
  DeviceList,
  Emulator,
} from "@saturn/protocol";
import { readConfig, tableString } from "./config.ts";
import { saturnPaths, type SaturnPaths } from "./home.ts";

const SERVICE = "android.emulation.control.EmulatorController";
/** A screen stream that streams frames nobody has asked for in this long stops. */
const IDLE_MS = 15_000;
/** How long a frame request waits for the screen to change before it answers with nothing. */
const WAIT_MS = 20_000;
const BOOT_MS = 120_000;

type Emit = (event: string, data: unknown) => void;
type SessionLookup = (id: string) => { cwd: string };

type Grpc = { port: number; token: string | null };

type AvdFull = Avd & { sysdir: string | null; last: string | null };

type EmuFull = Emulator & {
  pid: number;
  grpc: Grpc | null;
  sdk: string | null;
};

type Apk = { path: string; name: string; size: number; at: number };
type ProjectApp = { name: string; package: string; dir: string };

type Raw = {
  seq: number;
  w: number;
  h: number;
  rotation: number;
  rgb: Uint8Array;
};

type Stream = {
  width: number;
  latest: Raw | null;
  waiters: Array<(frame: Raw | null) => void>;
  polled: number;
  error: string | null;
  done: boolean;
  abort: AbortController;
  task: Promise<void>;
};

type ImageFormat = {
  format: number;
  rotation: number | null;
  width: number;
  height: number;
  display: number;
};

type ImageMsg = {
  format: ImageFormat | null;
  image: Uint8Array;
  seq: number;
};

type StatusMsg = { version: string; uptime: number; booted: boolean };

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function homeDir(): string {
  return process.env.HOME || homedir() || "/";
}

function expandHome(p: string): string {
  if (p === "~") return homeDir();
  if (p.startsWith("~/")) return join(homeDir(), p.slice(2));
  return p;
}

function envPath(name: string): string | null {
  const value = process.env[name];
  return value && value.length > 0 ? value : null;
}

function encodeVarint(n: number): number[] {
  const out: number[] = [];
  let x = n >>> 0;
  if (n < 0) {
    // int32 negatives are 10-byte two's-complement varints.
    let v = BigInt(n);
    if (v < 0n) v += 1n << 64n;
    while (v >= 0x80n) {
      out.push(Number(v & 0x7fn) | 0x80);
      v >>= 7n;
    }
    out.push(Number(v));
    return out;
  }
  while (x >= 0x80) {
    out.push((x & 0x7f) | 0x80);
    x >>>= 7;
  }
  out.push(x);
  return out;
}

function key(field: number, wire: number): number[] {
  return encodeVarint((field << 3) | wire);
}

function encodeBytes(field: number, data: Uint8Array): number[] {
  return [...key(field, 2), ...encodeVarint(data.length), ...data];
}

function encodeString(field: number, value: string): number[] {
  return encodeBytes(field, Buffer.from(value, "utf8"));
}

function encodeInt(field: number, value: number): number[] {
  if (value === 0) return [];
  return [...key(field, 0), ...encodeVarint(value)];
}

function encodeBool(field: number, value: boolean): number[] {
  return value ? [...key(field, 0), 1] : [];
}

function encodeFloats(field: number, data: number[]): number[] {
  if (data.length === 0) return [];
  const packed = Buffer.alloc(data.length * 4);
  data.forEach((n, i) => packed.writeFloatLE(n, i * 4));
  return encodeBytes(field, packed);
}

function encodeMessage(field: number, body: number[]): number[] {
  return encodeBytes(field, Uint8Array.from(body));
}

function encodeEmpty(): Uint8Array {
  return new Uint8Array();
}

function encodeImageFormat(fmt: Partial<ImageFormat> = {}): Uint8Array {
  const body = [
    ...encodeInt(1, fmt.format ?? 0),
    ...(fmt.rotation != null ? encodeMessage(2, encodeInt(1, fmt.rotation)) : []),
    ...encodeInt(3, fmt.width ?? 0),
    ...encodeInt(4, fmt.height ?? 0),
    ...encodeInt(5, fmt.display ?? 0),
  ];
  return Uint8Array.from(body);
}

function encodeTouchEvent(
  x: number,
  y: number,
  identifier: number,
  down: boolean,
): Uint8Array {
  const touch = [
    ...encodeInt(1, x),
    ...encodeInt(2, y),
    ...encodeInt(3, identifier),
    ...encodeInt(4, down ? 1024 : 0),
    ...encodeInt(5, down ? 6 : 0),
  ];
  return Uint8Array.from([...encodeMessage(1, touch), ...encodeInt(2, 0)]);
}

function encodeClip(text: string): Uint8Array {
  return Uint8Array.from(encodeString(1, text));
}

function encodePhysical(z: number): Uint8Array {
  const value = encodeFloats(1, [0, 0, z]);
  return Uint8Array.from([
    ...encodeInt(1, 1),
    ...encodeMessage(3, value),
    ...encodeInt(4, 1),
  ]);
}

class Reader {
  i = 0;
  readonly buf: Uint8Array;
  constructor(buf: Uint8Array) {
    this.buf = buf;
  }
  get left(): number {
    return this.buf.length - this.i;
  }
  varint(): number {
    let n = 0;
    let shift = 0;
    while (this.i < this.buf.length) {
      const b = this.buf[this.i++]!;
      n |= (b & 0x7f) << shift;
      if ((b & 0x80) === 0) return n >>> 0;
      shift += 7;
      if (shift > 35) {
        while (this.i < this.buf.length && (this.buf[this.i]! & 0x80) !== 0) this.i++;
        if (this.i < this.buf.length) this.i++;
        return n >>> 0;
      }
    }
    throw new Error("truncated protobuf varint");
  }
  bytes(): Uint8Array {
    const len = this.varint();
    const start = this.i;
    this.i += len;
    if (this.i > this.buf.length) throw new Error("truncated protobuf bytes");
    return this.buf.subarray(start, start + len);
  }
  skip(wire: number): void {
    if (wire === 0) this.varint();
    else if (wire === 1) this.i += 8;
    else if (wire === 2) this.bytes();
    else if (wire === 5) this.i += 4;
    else throw new Error(`unknown protobuf wire type ${wire}`);
  }
}

function decodeRotation(buf: Uint8Array): number {
  const r = new Reader(buf);
  let rotation = 0;
  while (r.left > 0) {
    const tag = r.varint();
    const field = tag >>> 3;
    const wire = tag & 7;
    if (field === 1 && wire === 0) rotation = r.varint() | 0;
    else r.skip(wire);
  }
  return rotation;
}

function decodeImageFormat(buf: Uint8Array): ImageFormat {
  const r = new Reader(buf);
  const fmt: ImageFormat = {
    format: 0,
    rotation: null,
    width: 0,
    height: 0,
    display: 0,
  };
  while (r.left > 0) {
    const tag = r.varint();
    const field = tag >>> 3;
    const wire = tag & 7;
    if (field === 1 && wire === 0) fmt.format = r.varint() | 0;
    else if (field === 2 && wire === 2) fmt.rotation = decodeRotation(r.bytes());
    else if (field === 3 && wire === 0) fmt.width = r.varint();
    else if (field === 4 && wire === 0) fmt.height = r.varint();
    else if (field === 5 && wire === 0) fmt.display = r.varint();
    else r.skip(wire);
  }
  return fmt;
}

function decodeImage(buf: Uint8Array): ImageMsg {
  const r = new Reader(buf);
  const img: ImageMsg = { format: null, image: new Uint8Array(), seq: 0 };
  while (r.left > 0) {
    const tag = r.varint();
    const field = tag >>> 3;
    const wire = tag & 7;
    if (field === 1 && wire === 2) img.format = decodeImageFormat(r.bytes());
    else if (field === 4 && wire === 2) img.image = r.bytes();
    else if (field === 5 && wire === 0) img.seq = r.varint();
    else r.skip(wire);
  }
  return img;
}

function decodeStatus(buf: Uint8Array): StatusMsg {
  const r = new Reader(buf);
  const status: StatusMsg = { version: "", uptime: 0, booted: false };
  while (r.left > 0) {
    const tag = r.varint();
    const field = tag >>> 3;
    const wire = tag & 7;
    if (field === 1 && wire === 2) status.version = Buffer.from(r.bytes()).toString("utf8");
    else if (field === 2 && wire === 0) status.uptime = r.varint();
    else if (field === 3 && wire === 0) status.booted = r.varint() !== 0;
    else r.skip(wire);
  }
  return status;
}

function frameMessage(msg: Uint8Array): Buffer {
  const framed = Buffer.alloc(5 + msg.length);
  framed[0] = 0;
  framed.writeUInt32BE(msg.length, 1);
  framed.set(msg, 5);
  return framed;
}

function headerText(headers: http2.IncomingHttpHeaders, name: string): string | undefined {
  const value = headers[name];
  if (Array.isArray(value)) return value[0];
  return typeof value === "string" ? value : undefined;
}

class GrpcReply {
  private buf = Buffer.alloc(0);
  private ended = false;
  private error: Error | null = null;
  private wait: (() => void) | null = null;

  private readonly req: http2.ClientHttp2Stream;
  private readonly client: http2.ClientHttp2Session;

  constructor(req: http2.ClientHttp2Stream, client: http2.ClientHttp2Session) {
    this.req = req;
    this.client = client;
    req.on("data", (chunk: Buffer) => {
      this.buf = Buffer.concat([this.buf, chunk]);
      this.wait?.();
    });
    req.on("end", () => {
      this.ended = true;
      this.wait?.();
    });
    req.on("error", (error) => {
      this.error = error instanceof Error ? error : new Error(String(error));
      this.ended = true;
      this.wait?.();
    });
  }

  close(): void {
    this.req.close();
    this.client.close();
  }

  fail(error: Error): void {
    this.error = error;
    this.ended = true;
    this.wait?.();
  }

  async next(): Promise<Uint8Array | null> {
    for (;;) {
      if (this.error) throw this.error;
      if (this.buf.length >= 5) {
        const len = this.buf.readUInt32BE(1);
        if (this.buf.length >= 5 + len) {
          if (this.buf[0] !== 0) throw new Error("compressed gRPC frames are not supported");
          const msg = this.buf.subarray(5, 5 + len);
          this.buf = this.buf.subarray(5 + len);
          return msg;
        }
      }
      if (this.ended) return this.buf.length === 0 ? null : Promise.reject(new Error("truncated gRPC frame"));
      await new Promise<void>((resolve) => {
        this.wait = resolve;
      });
      this.wait = null;
    }
  }
}

async function call(
  g: Grpc,
  method: string,
  msg: Uint8Array,
  timeoutMs: number | null,
  signal?: AbortSignal,
): Promise<GrpcReply> {
  const client = http2.connect(`http://127.0.0.1:${g.port}`);
  const headers: http2.OutgoingHttpHeaders = {
    ":method": "POST",
    ":path": `/${SERVICE}/${method}`,
    "content-type": "application/grpc",
    te: "trailers",
  };
  if (g.token) headers.authorization = `Bearer ${g.token}`;
  const req = client.request(headers);
  const reply = new GrpcReply(req, client);
  const abort = () => {
    req.close();
    client.close();
  };
  if (signal?.aborted) abort();
  else signal?.addEventListener("abort", abort, { once: true });
  let timer: ReturnType<typeof setTimeout> | undefined;
  if (timeoutMs != null) timer = setTimeout(abort, timeoutMs);
  try {
    const status = await new Promise<http2.IncomingHttpHeaders>((resolve, reject) => {
      const fail = (error: Error) => {
        abort();
        reject(error);
      };
      client.once("error", (error) =>
        fail(new Error(`the emulator's gRPC port ${g.port} did not answer`)),
      );
      req.once("error", (error) =>
        fail(
          error instanceof Error
            ? error
            : new Error(`the emulator's gRPC port ${g.port} did not answer`),
        ),
      );
      req.once("response", (incoming) => resolve(incoming));
      req.end(frameMessage(msg));
    });
    const httpStatus = Number(status[":status"] ?? 0);
    if (httpStatus < 200 || httpStatus >= 300) {
      abort();
      throw new Error(`the emulator answered ${httpStatus} to ${method}`);
    }
    const grpcStatus = headerText(status, "grpc-status");
    if (grpcStatus && grpcStatus !== "0") {
      abort();
      const why = headerText(status, "grpc-message") ?? "";
      throw new Error(`the emulator refused ${method} (status ${grpcStatus}) ${why}`.trim());
    }
    req.once("trailers", (trailers) => {
      const later = headerText(trailers, "grpc-status");
      if (later && later !== "0") {
        const why = headerText(trailers, "grpc-message") ?? "";
        reply.fail(new Error(`the emulator refused ${method} (status ${later}) ${why}`.trim()));
      }
    });
    return reply;
  } finally {
    if (timer) clearTimeout(timer);
  }
}

async function unary(
  g: Grpc,
  method: string,
  msg: Uint8Array,
  timeoutMs = 10_000,
): Promise<Uint8Array> {
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), timeoutMs);
  try {
    const reply = await call(g, method, msg, null, abort.signal);
    try {
      if (abort.signal.aborted) {
        throw new Error(`the emulator's gRPC port ${g.port} did not answer`);
      }
      const next = await Promise.race([
        reply.next(),
        new Promise<never>((_, reject) => {
          abort.signal.addEventListener(
            "abort",
            () => reject(new Error(`the emulator's gRPC port ${g.port} did not answer`)),
            { once: true },
          );
        }),
      ]);
      if (!next) throw new Error(`the emulator gave no answer to ${method}`);
      return next;
    } finally {
      reply.close();
    }
  } finally {
    clearTimeout(timer);
  }
}

/** Android's key code for a DOM key name. */
function keycode(keyName: string): number | null {
  switch (keyName) {
    case "GoHome":
      return 3;
    case "GoBack":
      return 4;
    case "ArrowUp":
      return 19;
    case "ArrowDown":
      return 20;
    case "ArrowLeft":
      return 21;
    case "ArrowRight":
      return 22;
    case "AudioVolumeUp":
      return 24;
    case "AudioVolumeDown":
      return 25;
    case "Power":
      return 26;
    case "Tab":
      return 61;
    case " ":
      return 62;
    case "Enter":
      return 66;
    case "Backspace":
      return 67;
    case "PageUp":
      return 92;
    case "PageDown":
      return 93;
    case "Escape":
      return 111;
    case "Delete":
      return 112;
    case "Home":
      return 122;
    case "End":
      return 123;
    case "AppSwitch":
      return 187;
    default:
      return null;
  }
}

function shellQuote(s: string): string {
  return `'${s.replaceAll("'", "'\\''")}'`;
}

function endpoint(e: EmuFull): Grpc {
  if (!e.grpc) {
    throw new Error(
      `${e.serial} was started without gRPC, so Saturn can't show it. Stop it and start it from Saturn.`,
    );
  }
  return e.grpc;
}

export function parseIni(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of text.split("\n")) {
    const at = line.indexOf("=");
    if (at < 0) continue;
    out[line.slice(0, at).trim()] = line.slice(at + 1).trim();
  }
  return out;
}

function readIni(path: string): Record<string, string> {
  try {
    return parseIni(readFileSync(path, "utf8"));
  } catch {
    return {};
  }
}

function avdHome(): string {
  return (
    envPath("ANDROID_AVD_HOME") ??
    (envPath("ANDROID_USER_HOME") ? join(envPath("ANDROID_USER_HOME")!, "avd") : null) ??
    (envPath("ANDROID_EMULATOR_HOME")
      ? join(envPath("ANDROID_EMULATOR_HOME")!, "avd")
      : null) ??
    join(homeDir(), ".android/avd")
  );
}

function num(map: Record<string, string>, k: string): number {
  const n = Number(map[k]);
  return Number.isFinite(n) ? n : 0;
}

function avdAt(name: string, dir: string, target: string | null): AvdFull {
  const cfg = readIni(join(dir, "config.ini"));
  let last: string | null = null;
  try {
    const line = readFileSync(join(dir, "emu-launch-params.txt"), "utf8").split("\n")[1];
    if (line) last = dirname(dirname(line));
  } catch {
    last = null;
  }
  const api = (target ?? cfg.target ?? null)?.replace(/^android-/, "") ?? null;
  return {
    name,
    title: cfg["avd.ini.displayname"] ?? name.replaceAll("_", " "),
    api,
    device: cfg["hw.device.name"] ?? null,
    width: num(cfg, "hw.lcd.width"),
    height: num(cfg, "hw.lcd.height"),
    sysdir: cfg["image.sysdir.1"] ?? null,
    last,
  };
}

export function avds(): AvdFull[] {
  const home = avdHome();
  let names: string[] = [];
  try {
    names = readdirSync(home);
  } catch {
    return [];
  }
  const out: AvdFull[] = [];
  for (const file of names) {
    if (!file.endsWith(".ini")) continue;
    const name = file.slice(0, -4);
    const ini = readIni(join(home, file));
    const dir =
      ini.path && existsSync(ini.path) && statSync(ini.path).isDirectory()
        ? ini.path
        : join(home, `${name}.avd`);
    if (existsSync(dir) && statSync(dir).isDirectory()) {
      out.push(avdAt(name, dir, ini.target ?? null));
    }
  }
  out.sort((a, b) => a.name.localeCompare(b.name));
  return out;
}

function runningDirs(): string[] {
  const dirs: string[] = [];
  const runtime = envPath("XDG_RUNTIME_DIR");
  if (runtime) dirs.push(join(runtime, "avd/running"));
  const uid = typeof process.getuid === "function" ? process.getuid() : 0;
  dirs.push(`/run/user/${uid}/avd/running`);
  dirs.push(join(avdHome(), "running"));
  return [...new Set(dirs)];
}

function alive(pid: number): boolean {
  if (pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

/** The emulators that say they are running, from the files they advertise themselves in. */
export function running(): EmuFull[] {
  const out: EmuFull[] = [];
  for (const dir of runningDirs()) {
    let files: string[] = [];
    try {
      files = readdirSync(dir);
    } catch {
      continue;
    }
    for (const name of files) {
      const pidText = /^pid_(\d+)\.ini$/.exec(name)?.[1];
      if (!pidText) continue;
      const pid = Number(pidText);
      if (!alive(pid) || out.some((e) => e.pid === pid)) continue;
      const ini = readIni(join(dir, name));
      const port = ini["port.serial"];
      if (!port) continue;
      const avdName = ini["avd.name"] ?? "";
      const avd = ini["avd.dir"] ? avdAt(avdName, ini["avd.dir"]!, null) : null;
      const grpcPort = ini["grpc.port"] ? Number(ini["grpc.port"]) : NaN;
      out.push({
        serial: `emulator-${port}`,
        title: avd?.title ?? avdName,
        width: avd?.width ?? 0,
        height: avd?.height ?? 0,
        avd: avdName,
        viewable: "grpc.port" in ini,
        booted: false,
        pid,
        grpc: Number.isFinite(grpcPort)
          ? {
              port: grpcPort,
              token: ini["grpc.token"] ? ini["grpc.token"]! : null,
            }
          : null,
        sdk: ini["launcher.dir"] ? dirname(ini["launcher.dir"]!) : null,
      });
    }
  }
  out.sort((a, b) => a.serial.localeCompare(b.serial));
  return out;
}

function find(serial: string): EmuFull {
  const emu = running().find((e) => e.serial === serial);
  if (!emu) throw new Error(`${serial} is not running`);
  return emu;
}

function hasEmulator(sdk: string): boolean {
  try {
    return statSync(join(sdk, "emulator/emulator")).isFile();
  } catch {
    return false;
  }
}

function isDir(path: string): boolean {
  try {
    return statSync(path).isDirectory();
  } catch {
    return false;
  }
}

function publicAvd(avd: AvdFull): Avd {
  return {
    name: avd.name,
    title: avd.title,
    api: avd.api,
    device: avd.device,
    width: avd.width,
    height: avd.height,
  };
}

function publicEmu(emu: EmuFull): Emulator {
  return {
    serial: emu.serial,
    avd: emu.avd,
    title: emu.title,
    width: emu.width,
    height: emu.height,
    viewable: emu.viewable,
    booted: emu.booted,
  };
}

function rgbBmp(rgb: Uint8Array, w: number, h: number): Buffer {
  const row = Math.ceil((w * 3) / 4) * 4;
  const pixels = row * h;
  const buf = Buffer.alloc(54 + pixels);
  buf.write("BM", 0);
  buf.writeUInt32LE(54 + pixels, 2);
  buf.writeUInt32LE(54, 10);
  buf.writeUInt32LE(40, 14);
  buf.writeInt32LE(w, 18);
  buf.writeInt32LE(h, 22);
  buf.writeUInt16LE(1, 26);
  buf.writeUInt16LE(24, 28);
  buf.writeUInt32LE(pixels, 34);
  for (let y = 0; y < h; y++) {
    const srcY = h - 1 - y;
    for (let x = 0; x < w; x++) {
      const si = (srcY * w + x) * 3;
      const di = 54 + y * row + x * 3;
      buf[di] = rgb[si + 2]!;
      buf[di + 1] = rgb[si + 1]!;
      buf[di + 2] = rgb[si]!;
    }
  }
  return buf;
}

async function encodeJpeg(raw: Raw): Promise<Buffer> {
  const Image = (
    Bun as unknown as {
      Image: new (data: Buffer) => {
        jpeg(quality?: number): { toBuffer(): Promise<Buffer> };
      };
    }
  ).Image;
  try {
    return await new Image(rgbBmp(raw.rgb, raw.w, raw.h)).jpeg(80).toBuffer();
  } catch (error) {
    throw new Error(
      `could not encode the screen: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
}

function canBind(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const server = createServer();
    server.once("error", () => resolve(false));
    server.listen(port, "127.0.0.1", () => {
      server.close(() => resolve(true));
    });
  });
}

function tail(path: string): string {
  let text = "";
  try {
    text = readFileSync(path, "utf8");
  } catch {
    text = "";
  }
  const lines = text.split("\n").filter((l) => /ERROR|FATAL|PANIC/.test(l));
  const pick = lines.length
    ? lines
    : text
        .split("\n")
        .filter((l, i, all) => i >= all.length - 3);
  return pick.join("\n");
}

function appIn(dir: string): ProjectApp | null {
  const name = () => basename(dir);
  try {
    const parsed = JSON.parse(readFileSync(join(dir, "app.json"), "utf8")) as {
      expo?: { name?: string; android?: { package?: string } };
    };
    const pkg = parsed.expo?.android?.package;
    if (pkg) {
      return {
        name: parsed.expo?.name ?? name(),
        package: pkg,
        dir,
      };
    }
  } catch {
    // not an Expo app
  }
  const re = /applicationId\s*=?\s*["']([\w.]+)["']/;
  for (const file of [
    "android/app/build.gradle",
    "android/app/build.gradle.kts",
    "app/build.gradle",
    "app/build.gradle.kts",
  ]) {
    try {
      const text = readFileSync(join(dir, file), "utf8");
      const match = re.exec(text);
      if (match?.[1]) return { name: name(), package: match[1], dir };
    } catch {
      // missing gradle file
    }
  }
  return null;
}

function apksIn(dir: string, out: Apk[]): void {
  let files: string[] = [];
  try {
    files = readdirSync(dir);
  } catch {
    return;
  }
  for (const name of files) {
    if (!name.endsWith(".apk")) continue;
    const path = join(dir, name);
    try {
      const meta = statSync(path);
      if (!meta.isFile()) continue;
      out.push({
        name,
        path,
        size: meta.size,
        at: meta.mtimeMs,
      });
    } catch {
      // gone
    }
  }
}

/** The Android apps in a checkout, at its root or one level into packages/ or apps/, and the APKs it has built. */
export function projectApps(root: string): { project: ProjectApp[]; apks: Apk[] } {
  const dirs = [root];
  for (const sub of ["packages", "apps"]) {
    try {
      const more = readdirSync(join(root, sub))
        .map((name) => join(root, sub, name))
        .filter((path) => {
          try {
            return statSync(path).isDirectory();
          } catch {
            return false;
          }
        })
        .sort();
      dirs.push(...more);
    } catch {
      // no such folder
    }
  }
  const project: ProjectApp[] = [];
  const apks: Apk[] = [];
  apksIn(root, apks);
  for (const dir of dirs) {
    const app = appIn(dir);
    if (app) project.push(app);
    for (const kind of ["debug", "release"]) {
      apksIn(join(dir, "android/app/build/outputs/apk", kind), apks);
      apksIn(join(dir, "app/build/outputs/apk", kind), apks);
    }
  }
  apks.sort((a, b) => b.at - a.at);
  return { project, apks };
}

export function mapNatural(
  rotation: number,
  width: number,
  height: number,
  u: number,
  v: number,
): [number, number] {
  const uu = Math.min(1, Math.max(0, u));
  const vv = Math.min(1, Math.max(0, v));
  let x = uu;
  let y = vv;
  if (rotation === 1) {
    x = 1 - vv;
    y = uu;
  } else if (rotation === 2) {
    x = 1 - uu;
    y = 1 - vv;
  } else if (rotation === 3) {
    x = vv;
    y = 1 - uu;
  }
  const px = (f: number, n: number) =>
    Math.min(Math.max(0, Math.round(f * n)), Math.max(0, n - 1));
  return [px(x, width), px(y, height)];
}

function asciiGraphicOrSpace(text: string): boolean {
  for (const ch of text) {
    if (ch === " ") continue;
    const code = ch.charCodeAt(0);
    if (code < 0x21 || code > 0x7e) return false;
  }
  return true;
}

/** Android emulator control for the Bun daemon. */
export class DeviceService {
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly session: SessionLookup | null;
  private readonly streams = new Map<string, Stream>();

  constructor(
    paths: SaturnPaths = saturnPaths(),
    emit: Emit = () => {},
    session: SessionLookup | null = null,
  ) {
    this.paths = paths;
    this.emit = emit;
    this.session = session;
  }

  supports(method: string): boolean {
    return method.startsWith("device.");
  }

  close(): void {
    for (const stream of this.streams.values()) stream.abort.abort();
    this.streams.clear();
  }

  async handle(method: string, params: Record<string, unknown> = {}): Promise<unknown> {
    switch (method) {
      case "device.list":
        return this.list();
      case "device.start": {
        const emu = await this.start(String(params.avd ?? ""));
        this.emit("device.changed", {});
        return publicEmu(emu);
      }
      case "device.stop": {
        const serial = String(params.serial ?? "");
        const emu = find(serial);
        this.dropStream(serial);
        await this.stop(emu);
        this.emit("device.changed", {});
        return null;
      }
      case "device.frame":
        return this.frame({
          serial: String(params.serial ?? ""),
          width: Number(params.width ?? 0),
          after: params.after == null ? 0 : Number(params.after),
        });
      case "device.shot": {
        const emu = find(String(params.serial ?? ""));
        const img = decodeImage(await unary(endpoint(emu), "getScreenshot", encodeImageFormat()));
        const format = img.format ?? {
          format: 0,
          rotation: null,
          width: 0,
          height: 0,
          display: 0,
        };
        return {
          data: Buffer.from(img.image).toString("base64"),
          width: format.width,
          height: format.height,
        };
      }
      case "device.touch": {
        const emu = find(String(params.serial ?? ""));
        const [x, y] = this.natural(emu, Number(params.x ?? 0), Number(params.y ?? 0));
        await unary(
          endpoint(emu),
          "sendTouch",
          encodeTouchEvent(x, y, Number(params.pointer ?? 0), params.down === true),
        );
        return null;
      }
      // Keys go through adb: the emulator only takes gRPC keys on AVDs with a hardware keyboard, and most have none.
      case "device.key": {
        const emu = find(String(params.serial ?? ""));
        const keyName = typeof params.key === "string" ? params.key : "";
        const text = typeof params.text === "string" ? params.text : "";
        if (keyName) {
          const code = keycode(keyName);
          if (code == null) throw new Error(`${keyName} is not a key Saturn can send`);
          await this.adb(emu, ["shell", "input", "keyevent", String(code)], 15);
        } else if (asciiGraphicOrSpace(text)) {
          const typed = shellQuote(text.replaceAll(" ", "%s"));
          await this.adb(emu, ["shell", "input", "text", typed], 30);
        } else {
          await unary(endpoint(emu), "setClipboard", encodeClip(text));
          await this.adb(emu, ["shell", "input", "keyevent", "279"], 15);
        }
        return null;
      }
      // A short, slow swipe: the emulator's own wheel needs a virtual mouse most AVDs lack, and a slow
      // finger stops where it lifts instead of flinging.
      case "device.wheel": {
        const emu = find(String(params.serial ?? ""));
        const g = endpoint(emu);
        const dy = Number(params.dy ?? 0);
        const reach = Math.min(0.6, Math.max(-0.6, dy * 0.1));
        let from = Math.min(1, Math.max(0, Number(params.y ?? 0)));
        let to = Math.min(0.98, Math.max(0.02, from + reach));
        from = Math.min(0.98, Math.max(0.02, to - reach));
        const steps = 6;
        for (let i = 0; i <= steps + 1; i++) {
          const down = i <= steps;
          const v = from + ((to - from) * Math.min(i, steps)) / steps;
          const [x, y] = this.natural(emu, Number(params.x ?? 0), v);
          await unary(g, "sendTouch", encodeTouchEvent(x, y, 0, down));
          await sleep(i === steps ? 120 : 16);
        }
        return null;
      }
      case "device.rotate": {
        const emu = find(String(params.serial ?? ""));
        const upright = this.rotation(emu.serial) === 0 || this.rotation(emu.serial) === 2;
        await unary(endpoint(emu), "setPhysicalModel", encodePhysical(upright ? 90 : 0));
        return null;
      }
      case "device.apps": {
        const emu = find(String(params.serial ?? ""));
        const out = await this.adb(emu, ["shell", "pm", "list", "packages", "-3"], 20);
        const installed = out
          .split("\n")
          .map((line) => line.trim())
          .filter((line) => line.startsWith("package:"))
          .map((line) => line.slice("package:".length))
          .sort();
        const sessionId = typeof params.session === "string" ? params.session : null;
        let cwd: string | null = null;
        if (sessionId) {
          if (!this.session) throw new Error("Session unavailable");
          cwd = this.session(sessionId).cwd;
        }
        const found = cwd ? projectApps(cwd) : { project: [], apks: [] };
        return {
          installed,
          project: found.project,
          apks: found.apks,
        } satisfies DeviceApps;
      }
      case "device.launch": {
        await this.launch(find(String(params.serial ?? "")), String(params.package ?? ""));
        return null;
      }
      case "device.install": {
        const emu = find(String(params.serial ?? ""));
        const path = String(params.path ?? "");
        if (!path.endsWith(".apk") || !existsSync(path) || !statSync(path).isFile()) {
          throw new Error(`${path} is not an APK`);
        }
        await this.adb(emu, ["install", "-r", "-t", path], 300);
        const pkg = typeof params.package === "string" ? params.package : "";
        if (pkg) await this.launch(emu, pkg);
        return null;
      }
      default:
        throw new Error(`unknown method: ${method}`);
    }
  }

  private candidates(avd: AvdFull | null): string[] {
    const out: string[] = [];
    const set = tableString(readConfig(this.paths), "app", "device_sdk")?.trim();
    if (set) out.push(expandHome(set));
    for (const keyName of ["ANDROID_HOME", "ANDROID_SDK_ROOT"]) {
      const dir = envPath(keyName);
      if (dir) out.push(dir);
    }
    out.push(join(homeDir(), "Android/Sdk"));
    if (avd?.last) out.push(avd.last);
    for (const emu of running()) {
      if (emu.sdk) out.push(emu.sdk);
    }
    const seen = new Set<string>();
    return out.filter((path) => {
      if (seen.has(path)) return false;
      seen.add(path);
      return true;
    });
  }

  private sdkFor(avd: AvdFull): string {
    const sdk = this.candidates(avd).find(
      (path) => hasEmulator(path) && (!avd.sysdir || isDir(join(path, avd.sysdir))),
    );
    if (!sdk) {
      throw new Error(
        `No Android SDK Saturn knows has the emulator${
          avd.sysdir ? ` and ${avd.name}'s system image (${avd.sysdir})` : ""
        }. Set the SDK in Settings › Device.`,
      );
    }
    return sdk;
  }

  private async list(): Promise<DeviceList> {
    const found = avds();
    const live = running();
    for (const emu of live) {
      if (!emu.grpc) continue;
      try {
        const status = decodeStatus(await unary(emu.grpc, "getStatus", encodeEmpty(), 2000));
        emu.booted = status.booted;
      } catch {
        emu.booted = false;
      }
    }
    const sdk = this.candidates(null).find((path) => hasEmulator(path)) ?? null;
    let problem: string | null = null;
    if (found.length === 0 && live.length === 0) {
      problem = `There are no emulators (AVDs) in ${avdHome()}. Make one in Android Studio or with avdmanager.`;
    } else if (!sdk && live.length === 0) {
      problem = "Saturn can't find an Android SDK with the emulator. Set it in Settings › Device.";
    }
    return {
      avds: found.map(publicAvd),
      running: live.map(publicEmu),
      sdk,
      problem,
    };
  }

  /** How the emulator is turned, as its last picture says: 0 upright, 1 and 3 on their sides, 2 upside down. */
  private rotation(serial: string): number {
    return this.streams.get(serial)?.latest?.rotation ?? 0;
  }

  /** Where a point on the picture is on the screen in its natural orientation. The UI sends 0..1 of the picture. */
  private natural(emu: EmuFull, u: number, v: number): [number, number] {
    return mapNatural(this.rotation(emu.serial), emu.width, emu.height, u, v);
  }

  private dropStream(serial: string): void {
    const stream = this.streams.get(serial);
    if (!stream) return;
    stream.abort.abort();
    this.streams.delete(serial);
  }

  /** The next picture of the screen after `after`, or null when the screen didn't change for a while. A request
   * at a time keeps a slow connection from piling up frames. */
  private async frame(req: {
    serial: string;
    width: number;
    after: number;
  }): Promise<DeviceFrame | null> {
    const width = Math.min(2000, Math.max(120, req.width || 0));
    let stream = this.streams.get(req.serial);
    const fresh = stream && !stream.done && stream.width === width;
    if (!fresh) {
      this.dropStream(req.serial);
      const grpc = endpoint(find(req.serial));
      stream = this.stream(grpc, width);
      this.streams.set(req.serial, stream);
    }
    stream!.polled = Date.now();
    const raw = await this.waitFrame(stream!, req.after);
    if (!raw) return null;
    const jpeg = await encodeJpeg(raw);
    return {
      seq: raw.seq,
      width: raw.w,
      height: raw.h,
      rotation: raw.rotation,
      data: jpeg.toString("base64"),
    };
  }

  private waitFrame(stream: Stream, after: number): Promise<Raw | null> {
    if (stream.latest && stream.latest.seq > after) return Promise.resolve(stream.latest);
    if (stream.done) {
      this.streams.forEach((value, key) => {
        if (value === stream) this.streams.delete(key);
      });
      throw new Error(`Lost the emulator's screen: ${stream.error ?? "it stopped"}`);
    }
    return new Promise((resolve, reject) => {
      const waiter = (frame: Raw | null) => {
        clearTimeout(timer);
        if (frame && frame.seq > after) {
          resolve(frame);
          return;
        }
        if (stream.done) {
          this.streams.forEach((value, key) => {
            if (value === stream) this.streams.delete(key);
          });
          reject(new Error(`Lost the emulator's screen: ${stream.error ?? "it stopped"}`));
          return;
        }
        stream.waiters.push(waiter);
      };
      const timer = setTimeout(() => {
        stream.waiters = stream.waiters.filter((fn) => fn !== waiter);
        resolve(null);
      }, WAIT_MS);
      stream.waiters.push(waiter);
      if (stream.latest && stream.latest.seq > after) waiter(stream.latest);
      else if (stream.done) waiter(null);
    });
  }

  private stream(g: Grpc, width: number): Stream {
    const abort = new AbortController();
    const stream: Stream = {
      width,
      latest: null,
      waiters: [],
      polled: Date.now(),
      error: null,
      done: false,
      abort,
      task: Promise.resolve(),
    };
    stream.task = this.pump(g, width, stream).catch((error) => {
      stream.error = error instanceof Error ? error.message : String(error);
    }).finally(() => {
      stream.done = true;
      const waiters = stream.waiters;
      stream.waiters = [];
      for (const waiter of waiters) waiter(null);
    });
    return stream;
  }

  private async pump(g: Grpc, width: number, stream: Stream): Promise<void> {
    const fmt = encodeImageFormat({ format: 2, width, height: width * 4 });
    let seq = 0;
    const send = (img: ImageMsg) => {
      const format = img.format ?? {
        format: 0,
        rotation: null,
        width: 0,
        height: 0,
        display: 0,
      };
      const w = format.width;
      const h = format.height;
      if (w === 0 || h === 0 || img.image.length < w * h * 3) return;
      const raw: Raw = {
        seq,
        w,
        h,
        rotation: format.rotation ?? 0,
        rgb: img.image,
      };
      stream.latest = raw;
      const waiters = stream.waiters;
      stream.waiters = [];
      for (const waiter of waiters) waiter(raw);
    };
    const reply = await call(g, "streamScreenshot", fmt, null, stream.abort.signal);
    try {
      try {
        const first = decodeImage(await unary(g, "getScreenshot", fmt));
        seq += 1;
        send(first);
      } catch {
        // The stream only sends a frame when the screen changes, so a missed first shot is fine.
      }
      for (;;) {
        if (stream.abort.signal.aborted) return;
        const next = await reply.next();
        if (!next) break;
        if (Date.now() - stream.polled > IDLE_MS) return;
        seq += 1;
        send(decodeImage(next));
      }
      throw new Error("the emulator stopped sending its screen");
    } finally {
      reply.close();
    }
  }

  private async freePort(): Promise<number> {
    const taken = new Set(running().map((e) => e.serial));
    for (let port = 5554; port <= 5584; port += 2) {
      if (taken.has(`emulator-${port}`)) continue;
      const ports = [port, port + 1, port + 3000];
      let free = true;
      for (const candidate of ports) {
        if (!(await canBind(candidate))) {
          free = false;
          break;
        }
      }
      if (free) return port;
    }
    throw new Error("every emulator port from 5554 to 5585 is taken");
  }

  /** Starts an AVD with no window of its own and gRPC behind a token, and waits until it has advertised itself. One
   * that is already running is just returned. */
  private async start(name: string): Promise<EmuFull> {
    const already = running().find((e) => e.avd === name);
    if (already) return already;
    const avd = avds().find((a) => a.name === name);
    if (!avd) throw new Error(`there is no AVD called ${name}`);
    const sdk = this.sdkFor(avd);
    const port = await this.freePort();
    // The emulator only serves gRPC, and only says it is running, when it is given a port for it.
    const grpc = port + 3000;
    const dir = join(this.paths.state, "devices");
    mkdirSync(dir, { recursive: true });
    const logPath = join(dir, `${name}.log`);
    const log = openSync(logPath, "w");
    let failed: string | null = null;
    try {
      const child = spawn(
        join(sdk, "emulator/emulator"),
        [
          "-avd",
          name,
          "-port",
          String(port),
          "-grpc",
          String(grpc),
          "-no-window",
          "-no-audio",
          "-no-boot-anim",
          "-grpc-use-token",
        ],
        {
          detached: true,
          stdio: ["ignore", log, log],
          env: { ...process.env, ANDROID_HOME: sdk, ANDROID_SDK_ROOT: sdk },
        },
      );
      child.on("error", (error) => {
        failed = error.message;
      });
      child.on("exit", (code, signal) => {
        if (code && code !== 0) failed = `exit status: ${code}`;
        else if (signal) failed = `signal: ${signal}`;
      });
      child.unref();
    } catch (error) {
      throw new Error(
        `could not run ${join(sdk, "emulator/emulator")}: ${
          error instanceof Error ? error.message : String(error)
        }`,
      );
    } finally {
      closeSync(log);
    }
    const serial = `emulator-${port}`;
    const deadline = Date.now() + BOOT_MS;
    for (;;) {
      const emu = running().find((e) => e.serial === serial);
      if (emu) return emu;
      if (failed) throw new Error(`The emulator stopped (${failed}). ${tail(logPath)}`);
      if (Date.now() > deadline) {
        throw new Error(`The emulator did not start in time; see ${logPath}`);
      }
      await sleep(400);
    }
  }

  private async stop(emu: EmuFull): Promise<void> {
    try {
      process.kill(emu.pid, "SIGTERM");
    } catch {
      return;
    }
    const deadline = Date.now() + 20_000;
    while (alive(emu.pid)) {
      if (Date.now() > deadline) {
        try {
          process.kill(emu.pid, "SIGKILL");
        } catch {
          // already gone
        }
        break;
      }
      await sleep(250);
    }
  }

  private adbBin(emu: EmuFull): string {
    const sdks = [...(emu.sdk ? [emu.sdk] : []), ...this.candidates(null)];
    for (const sdk of sdks) {
      const bin = join(sdk, "platform-tools/adb");
      if (existsSync(bin)) return bin;
    }
    return "adb";
  }

  private async adb(emu: EmuFull, args: string[], secs: number): Promise<string> {
    const bin = this.adbBin(emu);
    const proc = spawn(bin, ["-s", emu.serial, ...args], {
      stdio: ["ignore", "pipe", "pipe"],
    });
    const stdout: Buffer[] = [];
    const stderr: Buffer[] = [];
    proc.stdout.on("data", (chunk) => stdout.push(chunk as Buffer));
    proc.stderr.on("data", (chunk) => stderr.push(chunk as Buffer));
    const finished = new Promise<{ code: number | null }>((resolve, reject) => {
      proc.once("error", (error) =>
        reject(new Error(`could not run ${bin}: ${error.message}`)),
      );
      proc.once("close", (code) => resolve({ code }));
    });
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        proc.kill("SIGKILL");
        reject(new Error(`adb ${args.join(" ")} took too long`));
      }, secs * 1000);
    });
    try {
      const { code } = await Promise.race([finished, timeout]);
      const text = Buffer.concat(stdout).toString("utf8");
      if (code !== 0) {
        const err = Buffer.concat(stderr).toString("utf8").trim();
        const last = err.split("\n").filter(Boolean).at(-1) ?? text.trim();
        throw new Error(`adb ${args.join(" ")}: ${last}`);
      }
      return text;
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  private async launch(emu: EmuFull, pkg: string): Promise<void> {
    if (![...pkg].every((ch) => /[A-Za-z0-9._]/.test(ch))) {
      throw new Error(`${pkg} is not a package name`);
    }
    const out = await this.adb(
      emu,
      ["shell", "monkey", "-p", pkg, "-c", "android.intent.category.LAUNCHER", "1"],
      30,
    );
    if (out.includes("No activities found") || out.includes("monkey aborted")) {
      throw new Error(`${pkg} is not installed on ${emu.serial}, or has nothing to open`);
    }
  }
}
