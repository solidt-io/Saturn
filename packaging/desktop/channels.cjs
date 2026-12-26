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
module.exports = { latest };
