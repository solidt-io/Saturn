/** An owner publishes immutable APKs locally. Only an authenticated direct
 * pairing can read the current release. No RPC writes or executes a package. */
import { closeSync, openSync, readFileSync, readSync, statSync } from "node:fs";
import { join } from "node:path";

const CHUNK = 512 * 1024;
const MAX_SIZE = 256 * 1024 * 1024;
const SHA256 = /^[0-9a-fA-F]{64}$/;

export type AndroidRelease = {
  versionCode: number;
  sha256: string;
  size: number;
};

function isNotFound(error: unknown): boolean {
  return (
    !!error &&
    typeof error === "object" &&
    "code" in error &&
    (error as { code?: string }).code === "ENOENT"
  );
}

function validRelease(value: unknown): value is AndroidRelease {
  if (!value || typeof value !== "object") return false;
  const release = value as Record<string, unknown>;
  return (
    Number.isInteger(release.versionCode) &&
    (release.versionCode as number) >= 1 &&
    (release.versionCode as number) <= 2100000000 &&
    Number.isInteger(release.size) &&
    (release.size as number) >= 1 &&
    (release.size as number) <= MAX_SIZE &&
    typeof release.sha256 === "string" &&
    SHA256.test(release.sha256)
  );
}

export function latestAndroid(root: string): AndroidRelease | null {
  let data: string;
  try {
    data = readFileSync(join(root, "latest.json"), "utf8");
  } catch (error) {
    if (isNotFound(error)) return null;
    throw error;
  }
  const parsed: unknown = JSON.parse(data);
  if (!validRelease(parsed)) throw new Error("Invalid Android release");
  return {
    versionCode: parsed.versionCode,
    sha256: parsed.sha256,
    size: parsed.size,
  };
}

export function readAndroid(root: string, sha256: unknown, offset: unknown): string {
  const release = latestAndroid(root);
  if (!release) throw new Error("No Android release");
  if (
    typeof sha256 !== "string" ||
    release.sha256 !== sha256 ||
    !Number.isInteger(offset) ||
    (offset as number) < 0 ||
    (offset as number) >= release.size
  ) {
    throw new Error("Android release changed or invalid offset");
  }
  const start = offset as number;
  const path = join(root, `${release.sha256}.apk`);
  const fd = openSync(path, "r");
  try {
    if (statSync(path).size !== release.size) {
      throw new Error("Incomplete Android release");
    }
    const length = Math.min(CHUNK, release.size - start);
    const buf = Buffer.alloc(length);
    const n = readSync(fd, buf, 0, length, start);
    if (n !== length) throw new Error("Incomplete Android release");
    return buf.toString("base64");
  } finally {
    closeSync(fd);
  }
}
