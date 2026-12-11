import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { resolve } from "path";
import { fileURLToPath } from "url";

const dirname = fileURLToPath(new URL(".", import.meta.url));

// Vite 6 对非组件 .ts 模块做 HMR softInvalidate 时，可能让部分导入方带上 ?t=... 而另一部分仍用无参 URL，
// 导致 modelRegistry / store 等模块单例在浏览器中分裂成两份实例（出现「模型目录尚未加载」）。
// 仅对纯 .ts 模块改动清零时间戳并整页刷新；.tsx 与 .css 仍走正常热更新。
function fullReloadOnNonComponentTs(): Plugin {
  return {
    name: "sayit-full-reload-non-component-ts",
    handleHotUpdate({ file, server }) {
      const normalized = file.replace(/\\/g, "/");
      if (!normalized.endsWith(".ts") || normalized.endsWith(".d.ts")) return;
      for (const mod of server.moduleGraph.idToModuleMap.values()) {
        mod.lastHMRTimestamp = 0;
      }
      server.moduleGraph.invalidateAll();
      server.ws.send({ type: "full-reload", path: "*" });
      return [];
    },
  };
}

// Vite 以 ui/ 为根，同时打包主窗、听写指示器与上下文调试窗三个入口。
// 输出到 ui/dist，对应 tauri.conf.json 的 frontendDist。
// root 必须与 alias 共用同一份 dirname，避免 Windows 下 cwd 盘符小写（d:\）与
// import.meta.url 盘符大写（D:\）不一致导致 Vite 把 @/ 与相对路径拆成两份独立模块实例。
export default defineConfig({
  root: resolve(dirname, "ui"),
  plugins: [react(), tailwindcss(), fullReloadOnNonComponentTs()],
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
      output: {
        manualChunks(id) {
          if (id.includes("node_modules/react/") || id.includes("node_modules/react-dom/") || id.includes("node_modules/scheduler/")) {
            return "vendor-react";
          }
          if (id.includes("node_modules/react-markdown/") || id.includes("node_modules/remark-") || id.includes("node_modules/micromark") || id.includes("node_modules/mdast") || id.includes("node_modules/hast") || id.includes("node_modules/unified")) {
            return "vendor-markdown";
          }
          if (id.includes("node_modules/@dnd-kit/")) {
            return "vendor-dnd";
          }
          if (id.includes("node_modules/@henjicc/ai-sdk/")) {
            return "vendor-ai-icons";
          }
          return undefined;
        },
      },
    },
  },
});
