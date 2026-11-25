import { resolve } from "node:path";
import type { ElectrobunConfig } from "electrobun";

export default {
  app: { name: "Saturn", identifier: "dev.saturn.desktop", version: "0.1.0" },
  build: {
    bun: {
      entrypoint: "host/main.ts",
      define: { SATURN_DAEMON: JSON.stringify(resolve(import.meta.dirname, "../daemon/src/main.ts")) },
    },
    copy: { dist: "views/app" },
    linux: { bundleCEF: false },
    mac: { bundleCEF: false },
    win: { bundleCEF: false },
  },
} satisfies ElectrobunConfig;
