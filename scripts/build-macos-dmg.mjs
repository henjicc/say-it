import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));

function readJson(relativePath) {
  return JSON.parse(readFileSync(resolve(repoRoot, relativePath), "utf8"));
}

function resolveDmgbuildBinary() {
  const configured = process.env.DMGBUILD_BIN?.trim();
  if (configured) {
    const check = spawnSync(configured, ["--help"], { stdio: "ignore" });
    if (!check.error && check.status === 0) return configured;
    throw new Error(`DMGBUILD_BIN 指向的 dmgbuild 不可用：${configured}`);
  }

  for (const candidate of [resolve(repoRoot, ".local/tmp/dmgbuild-venv/bin/dmgbuild"), "dmgbuild"]) {
    const check = spawnSync(candidate, ["--help"], { stdio: "ignore" });
    if (!check.error && check.status === 0) return candidate;
  }

  throw new Error(
    "未找到 dmgbuild。请先安装：python3 -m venv .local/tmp/dmgbuild-venv && .local/tmp/dmgbuild-venv/bin/pip install dmgbuild==1.6.5 ds-store==1.3.1 mac-alias==2.2.2",
  );
}

if (process.platform !== "darwin") {
  throw new Error("build-macos-dmg.mjs 仅支持在 macOS 上运行。");
}

const packageJson = readJson("package.json");
const tauriConfig = readJson("src-tauri/tauri.conf.json");
const productName = tauriConfig.productName;
const version = packageJson.version;

const appPath = resolve(
  process.argv[2] || resolve(repoRoot, `src-tauri/target/release/bundle/macos/${productName}.app`),
);
const outputPath = resolve(
  process.argv[3] || resolve(repoRoot, `src-tauri/target/release/bundle/dmg/SayIt_${version}_arm64.dmg`),
);

if (!existsSync(appPath)) {
  throw new Error(`macOS 应用包不存在，请先构建 .app：${appPath}`);
}

const settingsPath = resolve(repoRoot, "scripts/dmg-settings.py");
const backgroundPath = resolve(repoRoot, "src-tauri/icons/dmg-background.png");
const volumeIconPath = resolve(repoRoot, "src-tauri/icons/icon.icns");
const dmgbuild = resolveDmgbuildBinary();

mkdirSync(dirname(outputPath), { recursive: true });
rmSync(outputPath, { force: true });

const build = spawnSync(
  dmgbuild,
  [
    "-s",
    settingsPath,
    "-D",
    `app_path=${appPath}`,
    "-D",
    `background=${backgroundPath}`,
    "-D",
    `volume_icon=${volumeIconPath}`,
    productName,
    outputPath,
  ],
  { stdio: "inherit" },
);

if (build.error) throw build.error;
if (build.status !== 0) process.exit(build.status ?? 1);

console.log(`已生成 macOS 安装映像：${outputPath}`);
