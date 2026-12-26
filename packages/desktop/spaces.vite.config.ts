import { defineConfig } from "vite";
import solid from "vite-plugin-solid";
export default defineConfig({
  root: "src/spaces",
  base: "./",
  plugins: [solid()],
  build: {
    outDir: "../../dist-spaces",
    emptyOutDir: true,
    target: "safari16",
    rollupOptions: { output: { entryFileNames: "spaces.js", assetFileNames: "spaces.[ext]" } },
  },
});
