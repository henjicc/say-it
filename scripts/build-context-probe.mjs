import { spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { canReuseSidecar, writeSidecarStamp } from "./sidecar-stamp.mjs";

if (process.platform !== "win32") {
  console.log("context-probe: non-Windows platform, skipped.");
  process.exit(0);
}

const targetRoot = path.resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
const outputPath = path.resolve("src-tauri/binaries/context-probe-x86_64-pc-windows-msvc.exe");
const stampPath = path.join(targetRoot, "sidecar-stamps", "context-probe-win32.json");
const reuse = canReuseSidecar({
  name: "context-probe",
  outputPath,
  stampPath,
  inputs: [
    "src-tauri/context-probe",
    "scripts/build-context-probe.mjs",
    "scripts/构建上下文探针.ps1",
  ],
});
if (reuse.skip) {
  console.log(`context-probe: 源码未变动，复用已有二进制 ${outputPath}`);
  process.exit(0);
}

const script = fileURLToPath(new URL("./构建上下文探针.ps1", import.meta.url));
const passArgs = process.argv.slice(2).filter((arg) => arg !== "--force");
const result = spawnSync(
  "pwsh",
  ["-NoLogo", "-NoProfile", "-NonInteractive", "-File", script, ...passArgs],
  { stdio: "inherit" },
);
if (result.error) throw result.error;
if ((result.status ?? 1) === 0) {
  writeSidecarStamp(stampPath, { name: "context-probe", fingerprint: reuse.fingerprint });
}
process.exit(result.status ?? 1);
