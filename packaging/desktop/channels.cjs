const semver = require("semver");

// Android, preview and desktop releases share a GitHub repository.
function latest(releases, channel) {
  const nightly = channel === "nightly";
  const tag = nightly
    ? /^nightly-v(\d+\.\d+\.\d+-nightly\.\d{8}\.\d+)$/
    : /^v(\d+\.\d+\.\d+)$/;
  return releases
    .flatMap((r) => {
      const version = tag.exec(r.tag_name)?.[1];
      if (
        !version ||
        r.draft ||
        r.prerelease !== nightly ||
        !semver.valid(version)
      )
        return [];
      return [{ tag: r.tag_name, version }];
    })
    .sort((a, b) => semver.rcompare(a.version, b.version))[0];
}
// Both platforms publish nightlies. A stable release can be several pages back.
async function findRelease(repo, channel, request = fetch) {
  const signal = AbortSignal.timeout(20000);
  for (let page = 1; ; page++) {
    const response = await request(
      "https://api.github.com/repos/" +
        repo +
        "/releases?per_page=100&page=" +
        page,
      { signal },
    );
    if (!response.ok) throw Error("GitHub returned HTTP " + response.status);
    const releases = await response.json();
    const found = latest(releases, channel);
    if (found || releases.length < 100) return found;
  }
}
module.exports = { latest, findRelease };
