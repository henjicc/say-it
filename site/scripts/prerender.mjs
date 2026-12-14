#!/usr/bin/env node
/**
 * 「说吧!」官网构建后静态预渲染脚本：
 * 将 React <App /> 预渲染为真实首屏与 9 幕完整语义 HTML 写入 site/dist/index.html，
 * 使不执行客户端 JS 的国内搜索引擎与 AI 抓取器直接获取完整产品正文与下载链接。
 */
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "vite";

const repoRoot = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const distHtmlPath = resolve(repoRoot, "site/dist/index.html");
const ssrEntry = resolve(repoRoot, "site/src/entry-server.tsx");
const ssrOutDir = resolve(repoRoot, "site/dist/.ssr-tmp");
mkdirSync(ssrOutDir, { recursive: true });

try {
  await build({
    configFile: resolve(repoRoot, "vite.site.config.ts"),
    logLevel: "warn",
    build: {
      ssr: ssrEntry,
      outDir: ssrOutDir,
      emptyOutDir: true,
      rollupOptions: {
        output: {
          entryFileNames: "entry-server.mjs",
        },
      },
    },
    ssr: {
      noExternal: ["@henjicc/ai-sdk"],
    },
  });

  const ssrModule = await import(pathToFileURL(resolve(ssrOutDir, "entry-server.mjs")).href);
  const appHtml = ssrModule.render();
  if (typeof appHtml !== "string" || !appHtml.includes("说了，就写好了") || !appHtml.includes("SayIt-Polish")) {
    throw new Error("官网预渲染输出缺少预期核心文案，构建中止");
  }

  const template = readFileSync(distHtmlPath, "utf8");
  const placeholder = '<div id="root"></div>';
  if (!template.includes(placeholder)) {
    throw new Error(`在 ${distHtmlPath} 中未找到挂载点 ${placeholder}`);
  }

  const rendered = template.replace(placeholder, `<div id="root">${appHtml}</div>`);
  writeFileSync(distHtmlPath, rendered, "utf8");
  console.log(`Prerendered site/dist/index.html (${Math.round(Buffer.byteLength(rendered) / 1024)} KB)`);
} finally {
  rmSync(ssrOutDir, { recursive: true, force: true });
}
