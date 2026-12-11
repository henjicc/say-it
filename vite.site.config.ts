import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { resolve } from "path";
import { fileURLToPath } from "url";

const dirname = fileURLToPath(new URL(".", import.meta.url));

export default defineConfig({
  root: resolve(dirname, "site"),
  base: "./",
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@site": resolve(dirname, "site/src"),
    },
  },
  clearScreen: false,
  server: {
    port: 5160,
    strictPort: true,
  },
  preview: {
    port: 5160,
    strictPort: true,
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
});
