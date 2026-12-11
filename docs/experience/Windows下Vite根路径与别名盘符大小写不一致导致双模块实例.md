# Windows 下 Vite 根路径与别名盘符大小写不一致导致双模块实例

## 现象

Windows 开发模式（`npm run tauri:dev` / `npm run ui:dev`）下，主界面启动时偶尔或持续出现：

- 顶部报错：`应用设置加载失败 ... Error: 模型目录尚未加载`
- 控制台堆栈同时出现 `/@fs/D:/...`（大写盘符）与 `/@fs/d:/...` 或 `/src/...`（小写盘符）两套 URL

## 根因

`vite.config.ts` 原本写的是：

```ts
const dirname = fileURLToPath(new URL(".", import.meta.url)); // D:\repo\（大写盘符）
export default defineConfig({
  root: "ui",                               // 相对路径，按 process.cwd() 解析
  resolve: {
    alias: { "@": resolve(dirname, "ui/src") }, // 按 dirname 解析
  },
});
```

当外部终端、脚本或 `cmd /c cd /d "d:\repo"` 以**小写盘符**启动 Vite 时：

1. Vite 的 `config.root` 按 `process.cwd()` 解析为 `d:/repo/ui`（小写 `d:`）；
2. `alias["@"]` 按 `import.meta.url` 解析为 `D:/repo/ui/src`（大写 `D:`）；
3. Vite 判断模块是否在 `root` 内时按字符串前缀**区分大小写**匹配，因此所有 `@/...` 导入都被当成根外文件改写成 `/@fs/D:/repo/ui/src/...`，而同目录相对导入（如 `modelOptions.ts` 里的 `./modelRegistry`）仍按 `/src/...` 加载；
4. 同一文件在浏览器中被执行为两份独立 ES 模块实例，各自持有独立的模块级状态（例如 `settingsBridge.ts` 写入实例 A 的 `catalog`，下一行 `hydrateModelOptions()` 读实例 B 的 `catalog` 仍为 `null`）。

## 规避规则

1. 所有 Vite / Vitest 配置文件（`vite.config.ts`、`vite.site.config.ts`、`vitest.config.ts`）中，`root` 必须与 `resolve.alias` 共用同一份 `dirname = fileURLToPath(new URL(".", import.meta.url))`，使用 `resolve(dirname, "...")` 显式构造绝对路径，禁止混用相对字符串 `root` 与 `fileURLToPath` 绝对路径 `alias`。
2. Vite 6 对非组件 `.ts` 模块（如 `lib/tauri.ts`、`store/*`、`modelRegistry.ts`）做 HMR `softInvalidate` 时，也会出现部分导入方带 `?t=<timestamp>`、另一部分（如 `modelOptions.ts`、`useDictPrefs.ts`）仍保留无参 URL 的分裂现象，同样会导致 `modelRegistry` 与 Zustand store 出现双模块实例。`vite.config.ts` 中的 `fullReloadOnNonComponentTs` 插件在纯 `.ts` 改动时清零 `lastHMRTimestamp`、全量失效模块图并触发整页刷新（`.tsx` 与 `.css` 仍保留热更新）。

