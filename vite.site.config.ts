import { readFileSync } from "node:fs";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { resolve } from "path";
import { fileURLToPath } from "url";

const dirname = fileURLToPath(new URL(".", import.meta.url));
const pkgVersion = (JSON.parse(readFileSync(resolve(dirname, "package.json"), "utf8")) as { version: string }).version;

export default defineConfig({
  root: resolve(dirname, "site"),
  base: "/t/sayit/",
  plugins: [
    react(),
    tailwindcss(),
    {
      name: "sayit-site-version-html",
      transformIndexHtml(html) {
        return html.replaceAll("%SAYIT_VERSION%", pkgVersion);
      },
    },
  ],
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
