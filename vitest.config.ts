import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL(".", import.meta.url));

export default defineConfig({
  root,
  plugins: [react()],
  resolve: { alias: { "@": resolve(root, "ui/src"), "~shared": resolve(root, "shared") } },
  test: {
    environment: "jsdom",
    setupFiles: ["ui/src/test/setup.ts"],
    include: ["ui/src/**/*.test.{ts,tsx}"],
    clearMocks: true,
  },
});
