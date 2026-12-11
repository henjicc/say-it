import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { resolve } from "path";
import { fileURLToPath } from "url";

const dirname = fileURLToPath(new URL(".", import.meta.url));

// Vite 以 ui/ 为根，同时打包主窗、听写指示器与上下文调试窗三个入口。
// 输出到 ui/dist，对应 tauri.conf.json 的 frontendDist。
// root 必须与 alias 共用同一份 dirname，避免 Windows 下 cwd 盘符小写（d:\）与
// import.meta.url 盘符大写（D:\）不一致导致 Vite 把 @/ 与相对路径拆成两份独立模块实例。
export default defineConfig({
  root: resolve(dirname, "ui"),
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": resolve(dirname, "ui/src"),
      "~shared": resolve(dirname, "shared"),
    },
  },
  clearScreen: false,
  server: {
    port: 5155,
    strictPort: true,
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    rollupOptions: {
      input: {
        main: resolve(dirname, "ui/index.html"),
        indicator: resolve(dirname, "ui/indicator.html"),
        floatingOrb: resolve(dirname, "ui/floating-orb.html"),
        floatingOrbMenu: resolve(dirname, "ui/floating-orb-menu.html"),
        contextDebug: resolve(dirname, "ui/context-debug.html"),
        assistant: resolve(dirname, "ui/assistant.html"),
      },
    },
  },
});
