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
