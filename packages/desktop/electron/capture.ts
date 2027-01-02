import { execFile, execFileSync, spawn, type ChildProcess } from "node:child_process";
import { closeSync, existsSync, mkdirSync, openSync, readdirSync, readSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

export interface CaptureWindow {
  id: string;
  title: string;
  app: string;
  workspace: string;
  width: number;
  height: number;
  saturn: boolean;
}

export interface CaptureCheck {
  region?: boolean;
  screenshot: boolean;
  record: boolean;
  missing: string[];
}

export interface CaptureFile {
  drawings?: { ms: number; file: string | null }[];
  file: string;
  size: number;
  kind: "image" | "video";
}

interface HyprWorkspace {
  id: number;
  name?: string;
}

export interface HyprClient {
  address: string;
  at: [number, number];
  size: [number, number];
  title?: string;
  class?: string;
  pid?: number;
  mapped?: boolean;
  hidden?: boolean;
  workspace: HyprWorkspace;
  monitor?: number;
}

interface HyprMonitor {
  id: number;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scale: number;
  transform: number;
  activeWorkspace: HyprWorkspace;
  specialWorkspace?: HyprWorkspace | null;
}

export const TOOLBAR_TITLE = "Saturn recording controls";
export const OVERLAY_TITLE = "Saturn overlay";
const CAPTURE_DIR = join(tmpdir(), `saturn-capture-${process.pid}`);

function findBin(name: string): string | null {
  const pathEnv = process.env.PATH ?? "";
  for (const dir of pathEnv.split(":")) {
    if (!dir) continue;
    const candidate = join(dir, name);
    if (existsSync(candidate)) return candidate;
  }
  return null;
}

export function hasHyprland(): boolean {
  return Boolean(process.env.HYPRLAND_INSTANCE_SIGNATURE) && Boolean(findBin("hyprctl"));
}

export function captureSavePng(png: Buffer): CaptureFile {
  mkdirSync(CAPTURE_DIR, { recursive: true });
  const path = join(CAPTURE_DIR, `shot-${Date.now()}-${Math.random().toString(36).slice(2, 6)}.png`);
  writeFileSync(path, png);
  return capturedFile(path, "image");
}

function runCmd(bin: string, args: string[]): string {
  const resolved = findBin(bin) ?? bin;
  try {
    return execFileSync(resolved, args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  } catch (err: unknown) {
    const e = err as { stderr?: string | Buffer; stdout?: string | Buffer; message?: string };
    const detail = String(e.stderr || e.stdout || e.message || err).trim();
    throw new Error(`${bin} failed: ${detail}`);
  }
}

function monitors(): HyprMonitor[] {
  const out = runCmd("hyprctl", ["monitors", "-j"]);
  return JSON.parse(out) as HyprMonitor[];
}

function monitorToClient(m: HyprMonitor): HyprClient | null {
  if (m.width <= 0 || m.height <= 0 || !Number.isFinite(m.scale) || m.scale <= 0) return null;
  let w = Math.round(m.width / m.scale);
  let h = Math.round(m.height / m.scale);
  if (m.transform % 2 !== 0) [w, h] = [h, w];
  return {
    address: `screen:${m.name}`,
    at: [m.x, m.y],
    size: [w, h],
    title: `Entire screen · ${m.name}`,
    class: "Display",
    pid: 0,
    mapped: true,
    hidden: false,
    workspace: m.activeWorkspace,
    monitor: m.id,
  };
}

function clients(): HyprClient[] {
  if (!hasHyprland()) {
    throw new Error("Snapshots need Hyprland. They work on Hyprland, with grim for screenshots and wf-recorder for recordings.");
  }
  const out = runCmd("hyprctl", ["clients", "-j"]);
  return JSON.parse(out) as HyprClient[];
}

export function findTarget(address: string): HyprClient {
  if (address.startsWith("screen:")) {
    const hit = monitors()
      .map(monitorToClient)
      .find((c): c is HyprClient => c !== null && c.address === address);
    if (!hit) throw new Error("That display is disconnected. Pick another one.");
    return hit;
  }
  const hit = clients().find((c) => c.address === address);
  if (!hit) throw new Error("That window is gone. Pick another one.");
  return hit;
}

let cachedLua: boolean | null = null;
function hasLuaDispatchers(): boolean {
  if (cachedLua !== null) return cachedLua;
  try {
    runCmd("hyprctl", ["eval", "assert(hl.dsp.window)"]);
    cachedLua = true;
  } catch {
    cachedLua = false;
  }
  return cachedLua;
}

function luaWindow(address: string): string {
  const digits = address.startsWith("0x") ? address.slice(2) : "";
  if (!digits || !/^[0-9a-fA-F]+$/.test(digits)) {
    throw new Error("Invalid Hyprland window address");
  }
  return `window="address:${address}"`;
}

function dispatchLegacy(cmds: string[]): void {
  const batch = cmds.map((c) => `dispatch ${c}`).join(" ; ");
  runCmd("hyprctl", ["--batch", batch]);
}

export function placeOverlay(overlayAddress: string, target: HyprClient): void {
  if (hasLuaDispatchers()) {
    const w = luaWindow(overlayAddress);
    const cmd = (action: string, options: string) =>
      runCmd("hyprctl", ["dispatch", `hl.dsp.window.${action}({${w},${options}})`]);
    cmd("float", 'action="set"');
    for (const [key, value] of [
      ["no_anim", 1],
      ["no_blur", 1],
      ["border_size", 0],
      ["no_shadow", 1],
      ["rounding", 0],
      ["opaque", 0],
    ] as const) {
      try {
        cmd("set_prop", `prop="${key}",value="${value}"`);
      } catch {
        // older Hyprland ignores unknown props
      }
    }
    cmd("move", `workspace=${target.workspace.id},follow=false`);
    cmd("resize", `x=${target.size[0]},y=${target.size[1]},relative=false`);
    cmd("move", `x=${target.at[0]},y=${target.at[1]},relative=false`);
    return;
  }
  const a = `address:${overlayAddress}`;
  dispatchLegacy([
    `setfloating ${a}`,
    `movetoworkspacesilent ${target.workspace.id},${a}`,
    `resizewindowpixel exact ${target.size[0]} ${target.size[1]},${a}`,
    `movewindowpixel exact ${target.at[0]} ${target.at[1]},${a}`,
  ]);
  try {
    dispatchLegacy(
      [
        ["border_size", "0"],
        ["no_shadow", "1"],
        ["rounding", "0"],
        ["no_blur", "1"],
        ["no_anim", "1"],
        ["opaque", "0"],
      ].map(([k, v]) => `setprop ${a} ${k} ${v}`),
    );
  } catch {
    // ignore unknown props
  }
}

export function focusWindow(address: string): void {
  if (address.startsWith("screen:")) {
    try {
      const appWin = clients().find((c) => c.pid === process.pid && c.title !== OVERLAY_TITLE && c.title !== TOOLBAR_TITLE && (c.mapped ?? true) && !c.hidden);
      if (appWin) focusWindow(appWin.address);
    } catch {
      // ignore
    }
    return;
  }
  try {
    if (hasLuaDispatchers()) {
      const w = luaWindow(address);
      runCmd("hyprctl", ["dispatch", `hl.dsp.focus({${w}})`]);
    } else {
      dispatchLegacy([`focuswindow address:${address}`]);
    }
  } catch {
    // ignore
  }
}

export async function findOverlay(waitMs = 3000, title = OVERLAY_TITLE): Promise<string | null> {
  const end = Date.now() + waitMs;
  while (Date.now() < end) {
    try {
      const hit = clients().find((c) => c.pid === process.pid && c.title === title);
      if (hit) return hit.address;
    } catch {
      return null;
    }
    await new Promise((r) => setTimeout(r, 40));
  }
  return null;
}

export async function placeToolbar(target: string, current: () => boolean, height = 92) {
  const address = await findOverlay(3000, TOOLBAR_TITLE);
  if (!address || !current()) return;
  const source = findTarget(target);
  const screens = monitors().map(monitorToClient).filter((m): m is HyprClient => !!m);
  const screen = screens.find(m => m.monitor !== source.monitor) ?? screens[0];
  if (!screen) return;
  const [x,y] = screen.at;
  const [w,h] = screen.size;
  const top = source.at[1] > y + 145 || source.monitor !== screen.monitor;
  placeOverlay(address, { ...screen, size: [600, height],
    at: [x + Math.max(0, Math.round((w - 600) / 2)), top ? y + 42 : y + h - height - 20] });
}

export function previewFrame(done: (data: string | null) => void) {
  if (!activeRec) return done(null);
  execFile("grim", ["-t","jpeg","-q","68","-s","0.25","-g",activeRec.region,"-"],
    { encoding: "buffer", timeout: 1500 }, (err, data) => done(err ? null : "data:image/jpeg;base64," + data.toString("base64")));
}

export function isRecording(): boolean {
  return activeRec !== null;
}

function ensureShowing(c: HyprClient): void {
  const mons = monitors();
  const shown = mons.some(
    (m) =>
      m.id === c.monitor &&
      (m.activeWorkspace.id === c.workspace.id || m.specialWorkspace?.id === c.workspace.id),
  );
  if (!shown) {
    throw new Error(`${c.title || c.class || "Window"} is on workspace ${c.workspace.name ?? c.workspace.id}, which isn't showing. Go to it first.`);
  }
}

function geometry(c: HyprClient): string {
  return `${c.at[0]},${c.at[1]} ${c.size[0]}x${c.size[1]}`;
}

function capturedFile(path: string, kind: "image" | "video"): CaptureFile {
  const stat = statSync(path);
  return { file: basename(path), size: stat.size, kind };
}

function safeCapturePath(file: string): string {
  if (!file || file.startsWith(".") || !/^[A-Za-z0-9._-]+$/.test(file)) {
    throw new Error(`not a capture: ${JSON.stringify(file)}`);
  }
  return join(CAPTURE_DIR, file);
}

interface Recording {
  child: ChildProcess;
  path: string;
  finished: boolean;
  stderr: string;
  started: number;
  region: string;
  scale: number;
  drawings: Promise<{ ms: number; file: string | null }>[];
}
let activeRec: Recording | null = null;

// Capture the same region as wf-recorder at pen-up, before a later stroke or clear.
// The timestamp remains usable for video extraction if the compositor misses the grab.
export async function captureStroke(): Promise<void> {
  const rec = activeRec;
  if (!rec) return;
  const ms = Math.round(performance.now() - rec.started);
  const path = rec.path + ".stroke-" + rec.drawings.length + ".jpg";
  const pending = new Promise<{ ms: number; file: string | null }>(resolve => {
    // Let Chromium submit the final pointer-up paint to Wayland before grim reads it.
    setTimeout(() => {
      execFile("grim", ["-t", "jpeg", "-q", "88", "-s", String(rec.scale), "-g", rec.region, path],
        { timeout: 5000 }, error => {
          resolve({ ms, file: error ? null : basename(path) });
        });
    }, 50);
  });
  rec.drawings.push(pending);
  await pending;
}

export function captureCheck(): CaptureCheck {
  const h = hasHyprland();
  const g = Boolean(findBin("grim"));
  const s = Boolean(findBin("slurp"));
  const r = Boolean(findBin("wf-recorder"));
  if (h && g) {
    const missing: string[] = [];
    if (!r) missing.push("wf-recorder");
    return { region: s, screenshot: true, record: r, missing };
  }
  // Cross-platform fallback via Electron desktopCapturer (screenshots work on macOS/Windows/GNOME/KDE)
  return {
    region: false,
    screenshot: true,
    record: false,
    missing: h ? ["grim", "wf-recorder"] : [],
  };
}

export function captureWindows(): CaptureWindow[] {
  const list: HyprClient[] = [
    ...clients(),
    ...monitors()
      .map(monitorToClient)
      .filter((c): c is HyprClient => c !== null),
  ];
  return list
    .filter((c) => (c.mapped ?? true) && !c.hidden && !(c.pid === process.pid && (c.title === OVERLAY_TITLE || c.title === TOOLBAR_TITLE)) && c.size[0] > 0)
    .map((c) => ({
      id: c.address,
      title: c.title ?? "",
      app: c.class ?? "",
      workspace: c.workspace?.name ?? String(c.workspace?.id ?? ""),
      width: c.size[0],
      height: c.size[1],
      saturn: c.pid === process.pid,
    }));
}

export function captureShoot(target: string): CaptureFile {
  if (!findBin("grim")) {
    throw new Error("Snapshots need grim. They work on Hyprland, with grim for screenshots and wf-recorder for recordings.");
  }
  mkdirSync(CAPTURE_DIR, { recursive: true });
  let geom: string;
  if (target === "region") {
    if (!findBin("slurp")) throw new Error("Region screenshots need slurp.");
    geom = runCmd("slurp", []).trim();
    if (!geom) throw new Error("Cancelled region selection.");
  } else {
    const c = findTarget(target);
    ensureShowing(c);
    geom = geometry(c);
  }
  const path = join(CAPTURE_DIR, `shot-${Date.now()}.png`);
  runCmd("grim", ["-t", "png", "-g", geom, path]);
  return capturedFile(path, "image");
}

export async function captureRecord(target: string, fps: number, microphone: boolean, onExit: () => void): Promise<void> {
  const wfBin = findBin("wf-recorder");
  if (!wfBin) {
    throw new Error("Snapshots need wf-recorder. They work on Hyprland, with grim for screenshots and wf-recorder for recordings.");
  }
  if (activeRec) throw new Error("A recording is already running.");
  const c = findTarget(target);
  ensureShowing(c);
  const mon = monitors().find((m) => m.id === c.monitor);
  if (!mon) throw new Error("The display is disconnected");
  mkdirSync(CAPTURE_DIR, { recursive: true });
  const path = join(CAPTURE_DIR, `rec-${Date.now()}.mp4`);
  const clampedFps = Math.max(5, Math.min(60, Math.round(fps || 30)));
  const args = ["-o", mon.name, "-c", "libx264", "-p", "crf=16"];
  if (microphone) args.push("--audio-backend=pulse", "--audio=@DEFAULT_SOURCE@");
  args.push("-y", "--no-damage", "-g", geometry(c), "-r", String(clampedFps), "-f", path);

  const child = spawn(wfBin, args, { stdio: ["ignore", "ignore", "pipe"] });
  const rec: Recording = {
    child, path, finished: false, stderr: "", started: performance.now(), region: geometry(c),
    scale: Math.min(mon.scale, 1800 / Math.max(...c.size)), drawings: [],
  };
  child.stderr?.on("data", (chunk: Buffer) => {
    const text = chunk.toString("utf8");
    rec.stderr = (rec.stderr + text).slice(-4096);
    if (text.includes("kb/s:")) rec.finished = true;
  });

  await new Promise((r) => setTimeout(r, 400));
  if (child.exitCode !== null || child.signalCode !== null) {
    const last =
      rec.stderr
        .split("\n")
        .map((l) => l.trim())
        .filter(Boolean)
        .pop() ?? "it stopped at once";
    throw new Error(`wf-recorder failed: ${last}`);
  }
  activeRec = rec;
  child.once("exit", () => {
    if (activeRec === rec) onExit();
  });
}

export async function captureStop(): Promise<CaptureFile> {
  const rec = activeRec;
  if (!rec) throw new Error("No recording is running.");
  activeRec = null;

  try {
    rec.child.kill("SIGINT");
  } catch {
    // ignore
  }

  const deadline = Date.now() + 6000;
  let finishedAt: number | null = null;
  while (rec.child.exitCode === null && rec.child.signalCode === null) {
    if (rec.finished && finishedAt === null) finishedAt = Date.now();
    if (Date.now() > deadline || (finishedAt !== null && Date.now() - finishedAt > 300)) {
      try {
        rec.child.kill("SIGKILL");
      } catch {
        // ignore
      }
      break;
    }
    await new Promise((r) => setTimeout(r, 50));
  }

  const late = Date.now() + 300;
  while (!rec.finished && Date.now() < late) {
    await new Promise((r) => setTimeout(r, 20));
  }

  if (!existsSync(rec.path) || statSync(rec.path).size === 0) {
    if (existsSync(rec.path)) rmSync(rec.path, { force: true });
    throw new Error("The recording is empty. Check that the selected target is visible and try again.");
  }
  return { ...capturedFile(rec.path, "video"), drawings: await Promise.all(rec.drawings) };
}

export function captureRead(file: string, offset: number, length: number): { data: string; eof: boolean } {
  const path = safeCapturePath(file);
  const fd = openSync(path, "r");
  try {
    const buf = Buffer.alloc(length);
    const bytes = readSync(fd, buf, 0, length, offset);
    return { data: buf.subarray(0, bytes).toString("base64"), eof: bytes < length };
  } finally {
    closeSync(fd);
  }
}

export function captureDiscard(file: string): void {
  const path = safeCapturePath(file);
  if (file.endsWith(".mp4") && existsSync(CAPTURE_DIR)) {
    for (const entry of readdirSync(CAPTURE_DIR)) {
      if (entry.startsWith(file + ".stroke-") && entry.endsWith(".jpg")) rmSync(join(CAPTURE_DIR, entry), { force: true });
    }
  }
  rmSync(path, { force: true });
}
