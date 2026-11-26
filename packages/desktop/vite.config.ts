import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

export default defineConfig({
  root: "src",
  base: "./",
  plugins: [solid()],
  build: { outDir: "../dist", emptyOutDir: true, target: "safari16" },
  server: { port: 5199, strictPort: true },
});
