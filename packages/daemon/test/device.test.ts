import { describe, expect, it } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import http2 from "node:http2";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import {
  DeviceService,
  mapNatural,
  parseIni,
  projectApps,
} from "../src/device.ts";
import {
  databasePath,
  openSaturnDatabase,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

function encodeVarint(n: number): number[] {
  const out: number[] = [];
  let x = n >>> 0;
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

function encodeInt(field: number, value: number): number[] {
  if (value === 0) return [];
  return [...key(field, 0), ...encodeVarint(value)];
}

function encodeBytes(field: number, data: Uint8Array): number[] {
  return [...key(field, 2), ...encodeVarint(data.length), ...data];
}

function encodeImage(width: number, height: number, rgb: Uint8Array, format = 2): Buffer {
  const fmt = [...encodeInt(1, format), ...encodeInt(3, width), ...encodeInt(4, height)];
  return Buffer.from([...encodeBytes(1, Uint8Array.from(fmt)), ...encodeBytes(4, rgb)]);
}

function grpcFrame(msg: Uint8Array): Buffer {
  const framed = Buffer.alloc(5 + msg.length);
  framed.writeUInt32BE(msg.length, 1);
  framed.set(msg, 5);
  return framed;
}

function readVarint(buf: Uint8Array, i: { n: number }): number {
  let n = 0;
  let shift = 0;
  while (i.n < buf.length) {
    const b = buf[i.n++]!;
    n |= (b & 0x7f) << shift;
    if ((b & 0x80) === 0) return n >>> 0;
    shift += 7;
  }
  return n >>> 0;
}

function skipField(buf: Uint8Array, i: { n: number }, wire: number): void {
  if (wire === 0) readVarint(buf, i);
  else if (wire === 1) i.n += 8;
  else if (wire === 2) i.n += readVarint(buf, i);
  else if (wire === 5) i.n += 4;
}

function decodeTouch(payload: Uint8Array): { x: number; y: number; down: boolean } {
  const i = { n: 0 };
  let x = 0;
  let y = 0;
  let pressure = 0;
  while (i.n < payload.length) {
    const tag = readVarint(payload, i);
    const field = tag >>> 3;
    const wire = tag & 7;
    if (field === 1 && wire === 2) {
      const len = readVarint(payload, i);
      const inner = payload.subarray(i.n, i.n + len);
      i.n += len;
      const j = { n: 0 };
      while (j.n < inner.length) {
        const innerTag = readVarint(inner, j);
        const innerField = innerTag >>> 3;
        const innerWire = innerTag & 7;
        if (innerWire === 0 && innerField === 1) x = readVarint(inner, j);
        else if (innerWire === 0 && innerField === 2) y = readVarint(inner, j);
        else if (innerWire === 0 && innerField === 4) pressure = readVarint(inner, j);
        else skipField(inner, j, innerWire);
      }
    } else skipField(payload, i, wire);
  }
  return { x, y, down: pressure > 0 };
}

async function mockEmulator(): Promise<{
  port: number;
  touches: Array<{ x: number; y: number; down: boolean }>;
  close: () => Promise<void>;
}> {
  const touches: Array<{ x: number; y: number; down: boolean }> = [];
  const rgb = Uint8Array.from([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);
  const server = http2.createServer();
  server.on("stream", (stream: http2.ServerHttp2Stream, headers) => {
    const path = String(headers[":path"] ?? "");
    const chunks: Buffer[] = [];
    stream.on("data", (chunk) => chunks.push(chunk as Buffer));
    stream.on("end", () => {
      const body = Buffer.concat(chunks);
      const payload = body.length >= 5 ? body.subarray(5) : Buffer.alloc(0);
      const reply = (msg: Uint8Array) => {
        stream.respond({ ":status": 200, "content-type": "application/grpc" });
        stream.end(grpcFrame(msg));
      };
      if (path.endsWith("/getStatus")) {
        reply(Uint8Array.from([...encodeInt(3, 1)]));
        return;
      }
      if (path.endsWith("/getScreenshot") || path.endsWith("/streamScreenshot")) {
        reply(encodeImage(2, 2, rgb, 2));
        return;
      }
      if (path.endsWith("/sendTouch")) {
        touches.push(decodeTouch(payload));
        reply(new Uint8Array());
        return;
      }
      if (path.endsWith("/setPhysicalModel") || path.endsWith("/setClipboard")) {
        reply(new Uint8Array());
        return;
      }
      stream.respond({ ":status": 200, "content-type": "application/grpc", "grpc-status": "12" });
      stream.end();
    });
  });
  const port = await new Promise<number>((resolve, reject) => {
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (address && typeof address === "object") resolve(address.port);
      else reject(new Error("mock emulator did not bind"));
    });
  });
  return {
    port,
    touches,
    close: () =>
      new Promise((resolve, reject) => {
        server.close((error) => (error ? reject(error) : resolve()));
      }),
  };
}

describe("device helpers", () => {
  it("reads advertised ini", () => {
    const m = parseIni(
      'grpc.port=8554\nport.serial=5580\navd.name=pixel\ncmdline="a" "b"\n',
    );
    expect(m["grpc.port"]).toBe("8554");
    expect(m["port.serial"]).toBe("5580");
    expect(m["avd.name"]).toBe("pixel");
  });

  it("finds expo and gradle apps", () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-device-apps-"));
    try {
      const expo = join(root, "packages/mobile");
      mkdirSync(expo, { recursive: true });
      writeFileSync(
        join(expo, "app.json"),
        '{"expo":{"name":"Saturn","android":{"package":"dev.saturn.app"}}}',
      );
      const native = join(root, "apps/native/android/app");
      mkdirSync(native, { recursive: true });
      writeFileSync(
        join(native, "build.gradle.kts"),
        'android {\n  defaultConfig {\n    applicationId = "com.x.y"\n  }\n}',
      );
      const out = join(root, "apps/native/android/app/build/outputs/apk/debug");
      mkdirSync(out, { recursive: true });
      writeFileSync(join(out, "app-debug.apk"), "pk");
      const { project, apks } = projectApps(root);
      expect(project.map((app) => app.package)).toEqual(["dev.saturn.app", "com.x.y"]);
      expect(project[0]?.name).toBe("Saturn");
      expect(apks).toHaveLength(1);
      expect(apks[0]?.name).toBe("app-debug.apk");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  it("maps picture points to the natural screen", () => {
    expect(mapNatural(0, 1000, 2000, 0.5, 0.25)).toEqual([500, 500]);
    expect(mapNatural(0, 1000, 2000, 1, 1)).toEqual([999, 1999]);
  });
});

describe("device.list", () => {
  it("reports missing AVDs from an empty home", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-device-"));
    const avdHome = join(home, "avd");
    mkdirSync(avdHome, { recursive: true });
    const previous = process.env.ANDROID_AVD_HOME;
    process.env.ANDROID_AVD_HOME = avdHome;
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "device-secret\n");
    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "device-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "device-secret",
      false,
    );
    try {
      await client.connect();
      const list = await client.call("device.list", {});
      expect(list.avds).toEqual([]);
      expect(Array.isArray(list.running)).toBe(true);
      if (list.running.length === 0) {
        expect(list.problem).toContain("There are no emulators (AVDs)");
      }
      let stopped = false;
      try {
        await client.call("device.stop", { serial: "emulator-does-not-exist" });
        stopped = true;
      } catch (error) {
        expect(error instanceof Error ? error.message : String(error)).toContain("not running");
      }
      expect(stopped).toBe(false);
    } finally {
      client.close();
      daemon.close();
      db.close();
      if (previous === undefined) delete process.env.ANDROID_AVD_HOME;
      else process.env.ANDROID_AVD_HOME = previous;
      rmSync(home, { recursive: true, force: true });
    }
  });

  it("rejects a key Saturn cannot send once a serial is missing", async () => {
    const devices = new DeviceService();
    await expect(
      devices.handle("device.key", { serial: "emulator-1", key: "Nope" }),
    ).rejects.toThrow(/not running|not a key/);
  });
});

describe("device gRPC", () => {
  it("lists, frames, shots, touches, and keys a mock emulator", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-device-grpc-"));
    const runtime = join(home, "run");
    const avdHome = join(home, "avd");
    const avdDir = join(avdHome, "pixel.avd");
    const adbDir = join(home, "platform-tools");
    mkdirSync(join(runtime, "avd/running"), { recursive: true });
    mkdirSync(avdDir, { recursive: true });
    mkdirSync(adbDir, { recursive: true });
    writeFileSync(join(avdHome, "pixel.ini"), `path=${avdDir}\ntarget=android-34\n`);
    writeFileSync(
      join(avdDir, "config.ini"),
      "avd.ini.displayname=Pixel\nhw.lcd.width=1000\nhw.lcd.height=2000\nhw.device.name=pixel\n",
    );
    writeFileSync(
      join(adbDir, "adb"),
      `#!/bin/sh
if [ "$3" = "shell" ] && [ "$4" = "pm" ]; then
  echo package:dev.saturn.app
  exit 0
fi
if [ "$3" = "shell" ] && [ "$4" = "input" ]; then
  exit 0
fi
if [ "$3" = "shell" ] && [ "$4" = "monkey" ]; then
  echo "Events injected: 1"
  exit 0
fi
exit 0
`,
    );
    chmodSync(join(adbDir, "adb"), 0o755);
    const emulator = await mockEmulator();
    const fakePid = Bun.spawn(["sleep", "60"], { stdout: "ignore", stderr: "ignore" });
    writeFileSync(
      join(runtime, "avd/running", `pid_${fakePid.pid}.ini`),
      [
        // Prefer the fixture SDK over ANDROID_HOME on hosted runners.
        `launcher.dir=${join(home, "emulator")}`,
        "port.serial=5580",
        `grpc.port=${emulator.port}`,
        "avd.name=pixel",
        `avd.dir=${avdDir}`,
        "",
      ].join("\n"),
    );
    const previous = {
      avd: process.env.ANDROID_AVD_HOME,
      runtime: process.env.XDG_RUNTIME_DIR,
      path: process.env.PATH,
    };
    process.env.ANDROID_AVD_HOME = avdHome;
    process.env.XDG_RUNTIME_DIR = runtime;
    process.env.PATH = `${adbDir}:${previous.path ?? ""}`;
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    const devices = new DeviceService(paths);
    try {
      const list = (await devices.handle("device.list")) as {
        avds: Array<{ name: string; title: string }>;
        running: Array<{ serial: string; booted: boolean; viewable: boolean }>;
      };
      expect(list.avds.map((avd) => avd.name)).toContain("pixel");
      expect(list.running).toEqual([
        expect.objectContaining({
          serial: "emulator-5580",
          booted: true,
          viewable: true,
        }),
      ]);
      const shot = (await devices.handle("device.shot", { serial: "emulator-5580" })) as {
        width: number;
        height: number;
        data: string;
      };
      expect(shot.width).toBe(2);
      expect(shot.height).toBe(2);
      expect(shot.data.length).toBeGreaterThan(0);
      const frame = (await devices.handle("device.frame", {
        serial: "emulator-5580",
        width: 240,
        after: 0,
      })) as { seq: number; width: number; height: number; data: string };
      expect(frame.seq).toBeGreaterThan(0);
      expect(frame.width).toBe(2);
      expect(frame.data.length).toBeGreaterThan(0);
      expect(Buffer.from(frame.data, "base64").subarray(0, 3)).toEqual(Buffer.from([0xff, 0xd8, 0xff]));
      await devices.handle("device.touch", {
        serial: "emulator-5580",
        x: 0.5,
        y: 0.25,
        down: true,
      });
      expect(emulator.touches.at(-1)).toEqual({ x: 500, y: 500, down: true });
      await devices.handle("device.touch", {
        serial: "emulator-5580",
        x: 0.5,
        y: 0.25,
        down: false,
      });
      await devices.handle("device.rotate", { serial: "emulator-5580" });
      await devices.handle("device.key", { serial: "emulator-5580", key: "GoHome" });
      await devices.handle("device.key", { serial: "emulator-5580", text: "hi" });
      const apps = (await devices.handle("device.apps", { serial: "emulator-5580" })) as {
        installed: string[];
      };
      expect(apps.installed).toEqual(["dev.saturn.app"]);
      await devices.handle("device.launch", {
        serial: "emulator-5580",
        package: "dev.saturn.app",
      });
    } finally {
      devices.close();
      fakePid.kill();
      await emulator.close();
      if (previous.avd === undefined) delete process.env.ANDROID_AVD_HOME;
      else process.env.ANDROID_AVD_HOME = previous.avd;
      if (previous.runtime === undefined) delete process.env.XDG_RUNTIME_DIR;
      else process.env.XDG_RUNTIME_DIR = previous.runtime;
      if (previous.path === undefined) delete process.env.PATH;
      else process.env.PATH = previous.path;
      rmSync(home, { recursive: true, force: true });
    }
  });
});
