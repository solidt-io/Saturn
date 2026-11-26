import { resolve } from "node:path";
import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

export default defineConfig({
  root: "src",
  base: "./",
  plugins: [solid()],
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    target: "safari16",
    rollupOptions: { input: { main: resolve(import.meta.dirname, "src/index.html"), overlay: resolve(import.meta.dirname, "src/overlay.html") } },
  },
  server: { port: 5199, strictPort: true },
});
