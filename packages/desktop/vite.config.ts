import { resolve } from "node:path";
import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

export default defineConfig({
  root: "src",
  base: "./",
  plugins: [solid()],
  resolve: { alias: { "electrobun/view": resolve(import.meta.dirname, ".hutch/devkit/api/browser/index.ts") } },
  build: { outDir: "../dist", emptyOutDir: true, target: "safari16" },
  server: { port: 5199, strictPort: true },
});
