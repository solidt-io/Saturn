// The public GitHub API supplies the asset digest. Android still verifies the
// complete signing certificate against the installed package before installing.
export const repository = process.env.EXPO_PUBLIC_SATURN_REPOSITORY || "solidt-io/Saturn";

type Asset = { name: string; state: string; size: number; digest: string };
type Release = { tag_name: string; draft: boolean; prerelease: boolean; assets: Asset[] };

export async function githubRelease(signer: string, nightly = false) {
  if (!/^[\w.-]+\/[\w.-]+$/.test(repository)) throw new Error("Invalid GitHub repository");
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 20000);
  try {
    const response = await fetch("https://api.github.com/repos/" + repository + "/releases?per_page=100", {
      signal: controller.signal,
      credentials: "omit",
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!response.ok) throw new Error("GitHub Releases returned HTTP " + response.status);
    const releases: Release[] = await response.json();
    if (!Array.isArray(releases)) throw new Error("Invalid GitHub release list");
    const candidates = releases.filter((r) => !r.draft && (nightly || !r.prerelease) && /^android-[1-9]\d{0,9}$/.test(r.tag_name));
    const build = (r: Release) => Number(r.tag_name.slice(8));
    const latest = candidates.sort((a, b) => build(b) - build(a))[0];
    if (!latest) return null;
    const asset = latest.assets.find((a) => a.state === "uploaded" && /^Saturn-arm64-v8a-[a-f0-9]{16}\.apk$/.test(a.name));
    if (!asset || !/^sha256:[a-f0-9]{64}$/.test(asset.digest)) throw new Error("Missing Android package or checksum");
    if (asset.name !== "Saturn-arm64-v8a-" + signer.slice(0, 16) + ".apk")
      throw new Error("This app uses another signing key. Choose a paired update server for this installation.");
    return { versionCode: build(latest), size: asset.size, sha256: asset.digest.slice(7) };
  } finally {
    clearTimeout(timer);
  }
}
