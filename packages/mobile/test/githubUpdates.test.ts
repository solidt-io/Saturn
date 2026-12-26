import { expect, test } from "bun:test";
import { githubRelease } from "../src/githubUpdates.ts";

const signer = "a".repeat(64);
const asset = { name: "Saturn-arm64-v8a-" + signer.slice(0, 16) + ".apk", state: "uploaded", digest: "sha256:" + "b".repeat(64), size: 1024 };
const stable = { tag_name: "android-123", prerelease: false, assets: [asset] };
const nightly = { ...stable, tag_name: "android-124", prerelease: true };

test("stable finds older APKs across nightly and desktop release pages", async () => {
  const request = async (url: string) => {
    const first = new URL(url).searchParams.get("page") === "1";
    return Response.json(first ? Array(100).fill(nightly) : [{ tag_name: "v1.0.0" }, stable]);
  };
  expect((await githubRelease(signer, false, request))?.versionCode).toBe(123);
  expect((await githubRelease(signer, true, request))?.versionCode).toBe(124);
});

test("rejects a different signer and missing digest", async () => {
  await expect(githubRelease("c".repeat(64), false, async () => Response.json([stable]))).rejects.toThrow("another signing key");
  const invalid = { ...stable, assets: [{ ...asset, digest: null }] };
  await expect(githubRelease(signer, false, async () => Response.json([invalid]))).rejects.toThrow("checksum");
});
