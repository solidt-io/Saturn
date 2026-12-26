const version = process.env.SATURN_VERSION || require("./package.json").version;
const repository = process.env.GITHUB_REPOSITORY || "solidt-io/Saturn";
const nightly = version.includes("-nightly.");
module.exports = {
  appId: "dev.saturn.desktop",
  productName: "Saturn",
  artifactName: "Saturn-${version}-${os}-${arch}.${ext}",
  directories: { output: "release" },
  extraMetadata: { version, saturnRepository: repository },
  files: ["*.cjs", "!spaces-*.cjs", "!builder.cjs", "!*.check.cjs", "ui/**"],
  extraResources: [{ from: "bin", to: "bin" }],
  npmRebuild: false,
  detectUpdateChannel: false,
  publish: {
    provider: "generic",
    url: "https://github.com/" + repository + "/releases/download/",
    channel: nightly ? "nightly" : "latest",
  },
  linux: {
    executableName: "saturn-desktop",
    target: ["AppImage"],
    category: "Development",
  },
  mac: {
    target: ["dmg"],
    category: "public.app-category.developer-tools",
    identity: "-",
  },
  win: { target: ["nsis"] },
  nsis: {
    oneClick: false,
    perMachine: false,
    allowToChangeInstallationDirectory: true,
  },
};
