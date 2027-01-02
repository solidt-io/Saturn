import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

export default defineConfig({
  root: "src",
  base: "./",
  plugins: [
    solid(),
    {
      name: "saturn-license",
      generateBundle() {
        this.emitFile({ type: "asset", fileName: "LICENSE", source: readFileSync(resolve(import.meta.dirname, "../../LICENSE")) });
      },
    },
  ],
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    target: "safari16",
    rollupOptions: { input: { recorder: resolve(import.meta.dirname, "src/recorder.html"), main: resolve(import.meta.dirname, "src/index.html"), overlay: resolve(import.meta.dirname, "src/overlay.html") } },
  },
  server: { port: 5199, strictPort: true },
});
