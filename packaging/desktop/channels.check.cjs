const test = require("node:test");
const assert = require("node:assert/strict");
const { latest } = require("./channels.cjs");
const releases = [
  { tag_name: "android-220466789", prerelease: false },
  { tag_name: "nightly", prerelease: true },
  { tag_name: "v1.0.0", prerelease: false, draft: true },
  { tag_name: "v0.1.9", prerelease: false },
  { tag_name: "v0.1.10", prerelease: false },
  { tag_name: "nightly-v0.1.11-nightly.20261226.10", prerelease: true },
  { tag_name: "nightly-v0.1.11-nightly.20261226.2", prerelease: true },
];
test("stable selects the highest published desktop version", () => {
  assert.equal(latest(releases, "stable").version, "0.1.10");
});
test("nightly uses numeric prerelease order and never falls back to Android", () => {
  assert.equal(
    latest(releases, "nightly").version,
    "0.1.11-nightly.20261226.10",
  );
  assert.equal(latest(releases.slice(0, 2), "nightly"), undefined);
});
test("an older stable release is still visible after 100 nightly releases", async () => {
  const { findRelease } = require("./channels.cjs");
  const release = await findRelease("org/Saturn", "stable", async (url) => {
    const page = new URL(url).searchParams.get("page");
    return Response.json(
      page === "1" ? Array(100).fill(releases[5]) : releases,
    );
  });
  assert.equal(release.version, "0.1.10");
});
