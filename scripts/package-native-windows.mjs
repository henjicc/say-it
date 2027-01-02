import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { spawnCargo } from "./cargo-exec.mjs";
import { repairIncompleteSherpaCache } from "./rust-cache-guard.mjs";

const REPO_ROOT = path.resolve(fileURLToPath(new URL("..", import.meta.url)));

export const WINDOWS_REQUIRED_BINARIES = Object.freeze([
  "SayIt.exe",
  "sayit-mcp.exe",
  "sayit-llm.exe",
  "context-probe.exe",
]);

export const WINDOWS_REQUIRED_DLLS = Object.freeze([
  "onnxruntime.dll",
  "onnxruntime_providers_shared.dll",
  "sherpa-onnx-c-api.dll",
  "sherpa-onnx-cxx-api.dll",
  "transcribe.dll",
]);

export const WINDOWS_FORBIDDEN_FILES = Object.freeze([
  "sayit-sdk.exe",
  "WebView2Loader.dll",
  "say-it.exe",
]);
export const WINDOWS_INSTALL_DIR_NAME = "say-it";
export const WINDOWS_DEFAULT_INSTALL_DIR = `$LOCALAPPDATA\\${WINDOWS_INSTALL_DIR_NAME}`;
export const SAYIT_MCP_TAURI_CONFIG = JSON.stringify({
  bundle: {
    active: false,
    externalBin: [],
  },
});

/** 构造独立构建 `sayit-mcp` 的 Cargo 参数与环境：关闭默认 `custom-protocol` 特性并禁用 bundle 检查，避免依赖 `ui/dist`。 */
export function buildSayitMcpCargoSpec(baseEnv = process.env) {
  return {
    args: [
      "build",
      "--release",
      "--locked",
      "--no-default-features",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      "--bin",
      "sayit-mcp",
    ],
    env: {
      ...baseEnv,
      TAURI_CONFIG: SAYIT_MCP_TAURI_CONFIG,
    },
  };
}

function toPosixRel(relPath) {
  return relPath.replace(/\\/g, "/").replace(/^\/+/, "");
}

function toWinPath(filePath) {
  return filePath.replace(/\//g, "\\");
}

function isAllowedRuntimeDll(filename) {
  const lower = filename.toLowerCase();
  if (!lower.endsWith(".dll")) return false;
  return (
    lower === "onnxruntime.dll" ||
    lower === "onnxruntime_providers_shared.dll" ||
    lower === "sherpa-onnx-c-api.dll" ||
    lower === "sherpa-onnx-cxx-api.dll" ||
    lower === "transcribe.dll" ||
    lower.startsWith("ggml")
  );
}

/** 将语义化版本号转为 NSIS `VIProductVersion` 要求的四段纯数字形式（忽略预发布后缀）。 */
export function formatNsisFourPartVersion(version) {
  const match = /^(\d+)\.(\d+)\.(\d+)/.exec(String(version ?? "").trim());
  if (!match) {
    throw new Error(`无法将版本号转为 NSIS 四段数字版本：${version}`);
  }
  return `${match[1]}.${match[2]}.${match[3]}.0`;
}

/** 解析 Windows 原生打包脚本参数。 */
export function parseWindowsPackageArgs(argv = []) {
  let stageOnly = false;
  let skipBuild = false;
  let outputDir = null;
  let stageDir = null;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--stage-only") {
      stageOnly = true;
    } else if (arg === "--skip-build") {
      skipBuild = true;
    } else if (arg === "--output-dir") {
      outputDir = argv[++i] ?? null;
      if (!outputDir) throw new Error("--output-dir 缺少目录参数");
    } else if (arg.startsWith("--output-dir=")) {
      outputDir = arg.slice("--output-dir=".length) || null;
      if (!outputDir) throw new Error("--output-dir 缺少目录参数");
    } else if (arg === "--stage-dir") {
      stageDir = argv[++i] ?? null;
      if (!stageDir) throw new Error("--stage-dir 缺少目录参数");
    } else if (arg.startsWith("--stage-dir=")) {
      stageDir = arg.slice("--stage-dir=".length) || null;
      if (!stageDir) throw new Error("--stage-dir 缺少目录参数");
    } else {
      throw new Error(`未知参数：${arg}`);
    }
  }

  return { stageOnly, skipBuild, outputDir, stageDir };
}

/** 校验 Windows 打包暂存清单：禁止包含已废弃的 sayit-sdk.exe，且所有必需二进制与运行库必须齐全。 */
export function validateWindowsStageEntries(entries) {
  const forbiddenSet = new Set(WINDOWS_FORBIDDEN_FILES.map((name) => name.toLowerCase()));
  const rootFiles = new Set();

  for (const entry of entries) {
    const rel = toPosixRel(typeof entry === "string" ? entry : entry.destRel);
    const base = path.posix.basename(rel).toLowerCase();
    if (forbiddenSet.has(base)) {
      throw new Error(`Windows 原生安装包禁止包含废弃文件：${rel}`);
    }
    if (!rel.includes("/")) {
      rootFiles.add(base);
    }
  }

  const missing = [];
  for (const name of [...WINDOWS_REQUIRED_BINARIES, ...WINDOWS_REQUIRED_DLLS]) {
    if (!rootFiles.has(name.toLowerCase())) {
      missing.push(name);
    }
  }
  const hasGgmlDll = Array.from(rootFiles).some(
    (name) => name.startsWith("ggml") && name.endsWith(".dll"),
  );
  if (!hasGgmlDll) {
    missing.push("ggml*.dll");
  }
  if (missing.length > 0) {
    throw new Error(`Windows 原生安装包缺少必需文件：${missing.join(", ")}`);
  }
}

function collectFilesRecursive(rootDir, relPrefix, outFiles, outDirs) {
  if (!existsSync(rootDir)) return;
  outDirs.add(toPosixRel(relPrefix));
  for (const entry of readdirSync(rootDir, { withFileTypes: true }).sort((a, b) =>
    a.name.localeCompare(b.name),
  )) {
    const src = path.join(rootDir, entry.name);
    const destRel = toPosixRel(path.posix.join(relPrefix, entry.name));
    if (entry.isDirectory()) {
      collectFilesRecursive(src, destRel, outFiles, outDirs);
    } else if (entry.isFile()) {
      outFiles.push({ src, destRel });
    }
  }
}

function findFallbackTranscribeBinDir(profileDir) {
  const buildDir = path.join(profileDir, "build");
  if (!existsSync(buildDir)) return null;
  let newest = null;
  for (const entry of readdirSync(buildDir, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    if (entry.name.startsWith("transcribe-cpp-sys-")) {
      const binDir = path.join(buildDir, entry.name, "out", "bin");
      if (existsSync(binDir)) {
        const mtimeMs = statSync(binDir).mtimeMs;
        if (!newest || mtimeMs > newest.mtimeMs) newest = { dir: binDir, mtimeMs };
      }
    } else if (entry.name === "transcribe-cpp-sys") {
      const nestedRoot = path.join(buildDir, entry.name);
      for (const hashEntry of readdirSync(nestedRoot, { withFileTypes: true })) {
        if (!hashEntry.isDirectory()) continue;
        const binDir = path.join(nestedRoot, hashEntry.name, "out", "bin");
        if (existsSync(binDir)) {
          const mtimeMs = statSync(binDir).mtimeMs;
          if (!newest || mtimeMs > newest.mtimeMs) newest = { dir: binDir, mtimeMs };
        }
      }
    }
  }
  return newest?.dir ?? null;
}

/**
 * 收集并校验 Windows 原生版暂存清单（纯函数，可用于离线测试与实际打包）。
 */
export function collectWindowsStagePlan({
  repoRoot = REPO_ROOT,
  nativeExePath = path.join(repoRoot, "native/target/release/sayit-nsh.exe"),
  mcpExePath = path.join(repoRoot, "src-tauri/target/release/sayit-mcp.exe"),
  llmExePath = path.join(repoRoot, "src-tauri/binaries/sayit-llm-x86_64-pc-windows-msvc.exe"),
  contextProbeExePath = path.join(
    repoRoot,
    "src-tauri/binaries/context-probe-x86_64-pc-windows-msvc.exe",
  ),
  runtimeLibDirs = null,
  transcribeRuntimeDir = null,
  resourcesDir = path.join(repoRoot, "src-tauri/resources"),
  extraEntries = [],
} = {}) {
  const files = [];
  const directories = new Set();

  const binarySources = [
    { src: nativeExePath, destRel: "SayIt.exe" },
    { src: mcpExePath, destRel: "sayit-mcp.exe" },
    { src: llmExePath, destRel: "sayit-llm.exe" },
    { src: contextProbeExePath, destRel: "context-probe.exe" },
  ];
  for (const item of binarySources) {
    if (item.src && existsSync(item.src)) {
      files.push({ src: path.resolve(item.src), destRel: item.destRel });
    }
  }

  const resolvedRuntimeDirs =
    runtimeLibDirs ??
    [
      path.join(repoRoot, "native/target/release/runtime-libs"),
      transcribeRuntimeDir,
      path.join(repoRoot, "native/target/release"),
      findFallbackTranscribeBinDir(path.join(repoRoot, "native/target/release")),
    ].filter(Boolean);

  const seenDlls = new Set();
  for (const dir of resolvedRuntimeDirs) {
    if (!dir || !existsSync(dir)) continue;
    for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) =>
      a.name.localeCompare(b.name),
    )) {
      if (!entry.isFile()) continue;
      if (!isAllowedRuntimeDll(entry.name)) continue;
      const key = entry.name.toLowerCase();
      if (seenDlls.has(key)) continue;
      seenDlls.add(key);
      files.push({
        src: path.resolve(dir, entry.name),
        destRel: entry.name,
      });
    }
  }

  if (resourcesDir && existsSync(resourcesDir)) {
    for (const sub of ["ocr", "licenses"]) {
      const subPath = path.join(resourcesDir, sub);
      if (existsSync(subPath)) {
        directories.add("resources");
        collectFilesRecursive(subPath, `resources/${sub}`, files, directories);
      }
    }
  }

  for (const extra of extraEntries) {
    files.push({
      src: path.resolve(extra.src),
      destRel: toPosixRel(extra.destRel),
    });
  }

  validateWindowsStageEntries(files);

  const sortedDirs = Array.from(directories).sort((a, b) => {
    const depthDiff = a.split("/").length - b.split("/").length;
    return depthDiff !== 0 ? depthDiff : a.localeCompare(b);
  });

  return { files, directories: sortedDirs };
}

/**
 * 生成自包含 NSIS 安装脚本（仅依赖 NSIS 标准库与内置插件），与既有 Tauri 正式版保持原地覆盖升级兼容：
 * - 默认 per-user 安装目录 `$LOCALAPPDATA\say-it`，升级时沿用注册表已保存路径；
 * - 检测并静默卸载极早期 WiX MSI 安装（扫描 HKLM 64/32 位视图），避免与当前安装并存；
 * - 兼容清理旧版 `installed-files.txt`（含 WebView 版 `target\release\` 前缀）及旧全角产品名痕迹；
 * - 为桌面与开始菜单快捷方式写入 `AppUserModelId`（`com.henjicc.sayit`），`/UPDATE` 不重建已删除的桌面快捷方式；
 * - 注册 `.sayit` 扩展包关联与图标并刷新外壳缓存；
 * - 真实卸载时保留 TSF 输入法注销钩子。
 */
export function buildWindowsNsisScript({
  version,
  productName = "说吧!",
  mainBinaryName = "SayIt",
  publisher = "痕继痕迹",
  bundleId = "com.henjicc.sayit",
  installDirName = WINDOWS_INSTALL_DIR_NAME,
  stageDir,
  outFile,
  iconPath = "",
  stagedFiles,
  stagedDirs = [],
}) {
  if (!version) throw new Error("生成 NSIS 脚本缺少 version");
  if (!stageDir) throw new Error("生成 NSIS 脚本缺少 stageDir");
  if (!outFile) throw new Error("生成 NSIS 脚本缺少 outFile");
  validateWindowsStageEntries(stagedFiles);

  const fourPartVersion = formatNsisFourPartVersion(version);
  const winStageDir = toWinPath(stageDir);
  const winOutFile = toWinPath(outFile);
  const winIconPath = iconPath ? toWinPath(iconPath) : "";

  const normalizedFiles = stagedFiles.map((item) => {
    const rel = toPosixRel(typeof item === "string" ? item : item.destRel);
    return {
      relPosix: rel,
      relWin: toWinPath(rel),
      srcWin: toWinPath(path.join(winStageDir, rel)),
    };
  });

  const dirSet = new Set(stagedDirs.map((d) => toPosixRel(d)));
  for (const file of normalizedFiles) {
    let parent = path.posix.dirname(file.relPosix);
    while (parent && parent !== ".") {
      dirSet.add(parent);
      parent = path.posix.dirname(parent);
    }
  }
  const createDirs = Array.from(dirSet).sort((a, b) => {
    const depthDiff = a.split("/").length - b.split("/").length;
    return depthDiff !== 0 ? depthDiff : a.localeCompare(b);
  });
  const removeDirs = [...createDirs].reverse();

  const lines = [
    "; 说吧! 原生版 Windows NSIS 安装脚本（自动生成，不依赖 Tauri 私有插件）",
    "Unicode true",
    "ManifestDPIAware true",
    "ManifestDPIAwareness PerMonitorV2",
    "SetCompressor /SOLID lzma",
    "",
    '!include "MUI2.nsh"',
    '!include "nsDialogs.nsh"',
    '!include "LogicLib.nsh"',
    '!include "FileFunc.nsh"',
    '!include "TextFunc.nsh"',
    '!include "WinMessages.nsh"',
    '!include "StrFunc.nsh"',
    '!include "Win\\COM.nsh"',
    '!include "Win\\Propkey.nsh"',
    "${StrCase}",
    "${StrLoc}",
    "",
    `!define PRODUCTNAME "${productName}"`,
    `!define MAINBINARYNAME "${mainBinaryName}"`,
    `!define MANUFACTURER "${publisher}"`,
    `!define BUNDLEID "${bundleId}"`,
    `!define VERSION "${version}"`,
    `!define VERSIONWITHBUILD "${fourPartVersion}"`,
    `!define INSTALLDIRNAME "${installDirName}"`,
    '!define DEFAULT_INSTALL_DIR "$LOCALAPPDATA\\${INSTALLDIRNAME}"',
    '!define UNINSTKEY "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${PRODUCTNAME}"',
    '!define MANUKEY "Software\\${MANUFACTURER}"',
    '!define MANUPRODUCTKEY "${MANUKEY}\\${PRODUCTNAME}"',
    '!define STARTUP_APPROVED_KEY "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"',
    '!define INSTALLEDFILES "installed-files.txt"',
    '!define FILEASSOC_PROGID "说吧! 扩展包"',
    '!define FILEASSOC_DESC "说吧! 供应商插件或本地模型包"',
    '!define FILEASSOC_MIME "application/x-sayit-package"',
    "",
    'Name "${PRODUCTNAME}"',
    `OutFile "${winOutFile}"`,
    'InstallDir "${DEFAULT_INSTALL_DIR}"',
    "RequestExecutionLevel user",
    "",
    'VIProductVersion "${VERSIONWITHBUILD}"',
    'VIAddVersionKey "ProductName" "${PRODUCTNAME}"',
    'VIAddVersionKey "FileDescription" "${PRODUCTNAME}"',
    'VIAddVersionKey "CompanyName" "${MANUFACTURER}"',
    'VIAddVersionKey "FileVersion" "${VERSION}"',
    'VIAddVersionKey "ProductVersion" "${VERSION}"',
    "",
    ...(winIconPath
      ? [`!define MUI_ICON "${winIconPath}"`, `!define MUI_UNICON "${winIconPath}"`, ""]
      : []),
    "Var PassiveMode",
    "Var UpdateMode",
    "Var NoShortcutMode",
    "Var UpgradeInPlace",
    "Var HadDesktopShortcut",
    "Var WixMode",
    "Var WixUninstallKey",
    "Var WixProductCode",
    "Var WixRegView",
    "Var DeleteAppDataCheckbox",
    "Var DeleteAppDataCheckboxState",
    "",
    "!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive",
    "!insertmacro MUI_PAGE_WELCOME",
    "!define MUI_PAGE_CUSTOMFUNCTION_PRE PrepareInstallDirectoryPage",
    "!define MUI_PAGE_CUSTOMFUNCTION_LEAVE LeaveInstallDirectory",
    "!insertmacro MUI_PAGE_DIRECTORY",
    "!insertmacro MUI_PAGE_INSTFILES",
    "!define MUI_FINISHPAGE_NOAUTOCLOSE",
    "!define MUI_FINISHPAGE_SHOWREADME",
    '!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DESC_CREATE_DESKTOP)"',
    "!define MUI_FINISHPAGE_SHOWREADME_FUNCTION WriteDesktopShortcut",
    '!define MUI_FINISHPAGE_RUN "$INSTDIR\\${MAINBINARYNAME}.exe"',
    "!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive",
    "!define MUI_PAGE_CUSTOMFUNCTION_SHOW ShowFinishPage",
    "!insertmacro MUI_PAGE_FINISH",
    "",
    "!define /ifndef WS_EX_LAYOUTRTL 0x00400000",
    "!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive",
    "!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow",
    "!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave",
    "!insertmacro MUI_UNPAGE_CONFIRM",
    "!insertmacro MUI_UNPAGE_INSTFILES",
    "",
    '!insertmacro MUI_LANGUAGE "SimpChinese"',
    '!insertmacro MUI_LANGUAGE "English"',
    "",
    'LangString DESC_CREATE_DESKTOP ${LANG_SIMPCHINESE} "创建桌面快捷方式"',
    'LangString DESC_CREATE_DESKTOP ${LANG_ENGLISH} "Create Desktop Shortcut"',
    'LangString DESC_INSTALL_DIR_NON_EMPTY ${LANG_SIMPCHINESE} "所选文件夹非空，为避免文件混杂已自动补充子目录 ${INSTALLDIRNAME}，请确认安装位置后继续。"',
    'LangString DESC_INSTALL_DIR_NON_EMPTY ${LANG_ENGLISH} "The selected folder is not empty. Appended \'${INSTALLDIRNAME}\' subfolder to keep files isolated—please review and continue."',
    'LangString DESC_UNINSTALLING_WIX ${LANG_SIMPCHINESE} "正在卸载旧版 MSI 安装..."',
    'LangString DESC_UNINSTALLING_WIX ${LANG_ENGLISH} "Uninstalling previous MSI installation..."',
    'LangString DESC_WIX_UNINSTALL_FAILED ${LANG_SIMPCHINESE} "未能卸载旧版 MSI 安装（可能已取消管理员授权或卸载失败）。请先在系统「应用和功能」中手动卸载旧版后重试。"',
    'LangString DESC_WIX_UNINSTALL_FAILED ${LANG_ENGLISH} "Failed to uninstall the previous MSI installation (administrator permission may have been declined or uninstallation failed). Please uninstall the previous version from Windows Settings and try again."',
    'LangString DESC_TSF_UNREG_FAILED ${LANG_SIMPCHINESE} "未能注销说吧系统输入法（可能已取消管理员授权或注销失败）。若继续卸载将删除主程序导致输入法残留。$\\r$\\n$\\r$\\n点击「重试」重新尝试注销，或点击「取消」中止卸载。"',
    'LangString DESC_TSF_UNREG_FAILED ${LANG_ENGLISH} "Failed to unregister the SayIt system input method (administrator permission may have been declined or unregistration failed). Continuing would delete SayIt.exe and leave a broken input method behind.$\\r$\\n$\\r$\\nClick Retry to try again, or Cancel to abort uninstallation."',
    'LangString DESC_APP_STILL_RUNNING ${LANG_SIMPCHINESE} "检测到 ${PRODUCTNAME} 仍在运行且无法自动关闭（可能正以管理员身份运行）。请先手动退出程序；如果 AI 工具正在使用说吧的 MCP 服务，请一并退出，然后点击「重试」继续，或点击「取消」中止操作。"',
    'LangString DESC_APP_STILL_RUNNING ${LANG_ENGLISH} "${PRODUCTNAME} is still running and could not be closed automatically (it may be running as administrator). Please exit it manually (and close any AI tools using the SayIt MCP service), then click Retry to continue or Cancel to abort."',
    'LangString DESC_DELETE_APP_DATA ${LANG_SIMPCHINESE} "删除应用数据"',
    'LangString DESC_DELETE_APP_DATA ${LANG_ENGLISH} "Delete app data"',
    "",
    "!macro CHECK_IMAGE_RUNNING exeName outVar",
    '  nsExec::ExecToStack \'cmd.exe /C tasklist /FI "IMAGENAME eq ${exeName}" /NH | find /I "${exeName}"\'',
    "  Pop $0",
    "  Pop $1",
    "  ${If} $0 = 0",
    '    StrCpy ${outVar} "1"',
    "  ${EndIf}",
    "!macroend",
    "",
    "!macro ENSURE_APP_CLOSED tag",
    "  ensure_closed_retry_${tag}:",
    `  nsExec::ExecToStack 'cmd.exe /C tasklist /FI "IMAGENAME eq \${MAINBINARYNAME}.exe" /NH | find /I "\${MAINBINARYNAME}.exe"'`,
    "  Pop $0",
    "  Pop $1",
    "  ${If} $0 = 0",
    '    nsExec::ExecToLog \'taskkill /IM "${MAINBINARYNAME}.exe"\'',
    "    Pop $0",
    "    Sleep 1500",
    `    nsExec::ExecToStack 'cmd.exe /C tasklist /FI "IMAGENAME eq \${MAINBINARYNAME}.exe" /NH | find /I "\${MAINBINARYNAME}.exe"'`,
    "    Pop $0",
    "    Pop $1",
    "    ${If} $0 = 0",
    '      nsExec::ExecToLog \'taskkill /F /T /IM "${MAINBINARYNAME}.exe"\'',
    "      Pop $0",
    "      Sleep 500",
    "    ${EndIf}",
    "  ${EndIf}",
    '  nsExec::ExecToStack \'cmd.exe /C tasklist /FI "IMAGENAME eq say-it.exe" /NH | find /I "say-it.exe"\'',
    "  Pop $0",
    "  Pop $1",
    "  ${If} $0 = 0",
    '    nsExec::ExecToLog \'taskkill /IM "say-it.exe"\'',
    "    Pop $0",
    "    Sleep 1500",
    '    nsExec::ExecToStack \'cmd.exe /C tasklist /FI "IMAGENAME eq say-it.exe" /NH | find /I "say-it.exe"\'',
    "    Pop $0",
    "    Pop $1",
    "    ${If} $0 = 0",
    '      nsExec::ExecToLog \'taskkill /F /T /IM "say-it.exe"\'',
    "      Pop $0",
    "      Sleep 500",
    "    ${EndIf}",
    "  ${EndIf}",
    '  nsExec::Exec \'taskkill /F /T /IM "sayit-sdk.exe"\'',
    "  Pop $0",
    '  nsExec::Exec \'taskkill /F /T /IM "sayit-llm.exe"\'',
    "  Pop $0",
    '  nsExec::Exec \'taskkill /F /T /IM "context-probe.exe"\'',
    "  Pop $0",
    '  nsExec::Exec \'taskkill /F /T /IM "sayit-mcp.exe"\'',
    "  Pop $0",
    "  Sleep 300",
    '  StrCpy $R9 "0"',
    '  !insertmacro CHECK_IMAGE_RUNNING "${MAINBINARYNAME}.exe" $R9',
    '  !insertmacro CHECK_IMAGE_RUNNING "say-it.exe" $R9',
    '  !insertmacro CHECK_IMAGE_RUNNING "sayit-sdk.exe" $R9',
    '  !insertmacro CHECK_IMAGE_RUNNING "sayit-llm.exe" $R9',
    '  !insertmacro CHECK_IMAGE_RUNNING "context-probe.exe" $R9',
    '  !insertmacro CHECK_IMAGE_RUNNING "sayit-mcp.exe" $R9',
    '  ${If} $R9 == "1"',
    "    ${If} ${Silent}",
    "      SetErrorLevel 1",
    "      Abort",
    "    ${EndIf}",
    '    MessageBox MB_ICONEXCLAMATION|MB_RETRYCANCEL "$(DESC_APP_STILL_RUNNING)" /SD IDCANCEL IDRETRY ensure_closed_retry_${tag}',
    "    SetErrorLevel 1",
    "    Abort",
    "  ${EndIf}",
    "!macroend",
    "",
    "!macro CHECK_TSF_REGISTERED outVar",
    '  StrCpy ${outVar} ""',
    "  SetRegView 64",
    '  ReadRegStr $R2 HKLM "SOFTWARE\\Classes\\CLSID\\{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}\\InprocServer32" ""',
    '  ${If} $R2 != ""',
    '    StrCpy ${outVar} "1"',
    "  ${EndIf}",
    '  EnumRegKey $R3 HKLM "SOFTWARE\\Microsoft\\CTF\\TIP\\{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}" 0',
    '  ${If} $R3 != ""',
    '    StrCpy ${outVar} "1"',
    "  ${EndIf}",
    "  SetRegView 32",
    '  ReadRegStr $R4 HKLM "SOFTWARE\\Classes\\CLSID\\{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}\\InprocServer32" ""',
    '  ${If} $R4 != ""',
    '    StrCpy ${outVar} "1"',
    "  ${EndIf}",
    "  SetRegView default",
    "!macroend",
    "",
    "!macro REFRESH_SHELL_ASSOC",
    "  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'",
    "!macroend",
    "",
    "!macro SetLnkAppUserModelId shortcut",
    '  Push "${shortcut}"',
    "  Call SetShortcutAppUserModelId",
    "!macroend",
    "",
    "Function SetShortcutAppUserModelId",
    "  Exch $R0",
    "  Push $0",
    "  Push $1",
    "  Push $2",
    "  Push $3",
    "  Push $4",
    "  Push $5",
    "  Push $6",
    "  StrCpy $0 0",
    "  StrCpy $1 0",
    "  StrCpy $2 0",
    "  StrCpy $3 0",
    "  StrCpy $4 0",
    "  StrCpy $5 0",
    "  StrCpy $6 -1",
    '  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""',
    "  ${If} $0 P<> 0",
    '    ${IUnknown::QueryInterface} $0 \'("${IID_IPersistFile}",.r1)\'',
    "    ${If} $1 P<> 0",
    '      ${IPersistFile::Load} $1 \'("$R0", ${STGM_READWRITE}).r6\'',
    "      ${If} $6 = 0",
    '        ${IUnknown::QueryInterface} $0 \'("${IID_IPropertyStore}",.r2)\'',
    "        ${If} $2 P<> 0",
    "          StrCpy $6 0",
    '          System::Call \'Oleaut32::SysAllocString(w "${BUNDLEID}") p.r3\'',
    "          ${If} $3 P<> 0",
    "            System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'",
    "            System::Alloc ${SYSSIZEOF_PROPVARIANT}",
    "            Pop $5",
    "            ${If} $4 P<> 0",
    "            ${AndIf} $5 P<> 0",
    "              ${V_SetPointer} $5 ${VT_BSTR} r3",
    "              ${IPropertyStore::SetValue} $2 '($4,$5)'",
    '              ${IPropertyStore::Commit} $2 ""',
    "              StrCpy $6 1",
    "            ${EndIf}",
    "            ${If} $4 P<> 0",
    "              System::Free $4",
    "            ${EndIf}",
    "            ${If} $5 P<> 0",
    "              System::Free $5",
    "            ${EndIf}",
    "            System::Call 'Oleaut32::SysFreeString(p r3)'",
    "          ${EndIf}",
    '          ${IUnknown::Release} $2 ""',
    "          ${If} $6 = 1",
    '            ${IPersistFile::Save} $1 \'("$R0",1)\'',
    "          ${EndIf}",
    "        ${EndIf}",
    "      ${EndIf}",
    '      ${IUnknown::Release} $1 ""',
    "    ${EndIf}",
    '    ${IUnknown::Release} $0 ""',
    "  ${EndIf}",
    "  Pop $6",
    "  Pop $5",
    "  Pop $4",
    "  Pop $3",
    "  Pop $2",
    "  Pop $1",
    "  Pop $0",
    "  Pop $R0",
    "FunctionEnd",
    "",
    "Function FindWixInCurrentRegView",
    "  Push $0",
    "  Push $1",
    "  Push $R0",
    "  Push $R1",
    "  Push $R2",
    "  Push $R3",
    "  Push $R4",
    "  StrCpy $0 0",
    "  ${Do}",
    '    EnumRegKey $1 HKLM "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall" $0',
    '    ${If} $1 == ""',
    "      ${ExitDo}",
    "    ${EndIf}",
    "    IntOp $0 $0 + 1",
    '    ReadRegStr $R0 HKLM "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\$1" "DisplayName"',
    '    ReadRegStr $R1 HKLM "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\$1" "Publisher"',
    '    ${If} $R1 == "${MANUFACTURER}"',
    '      ${If} $R0 == "${PRODUCTNAME}"',
    '      ${OrIf} $R0 == "说吧！"',
    '      ${OrIf} $R0 == "${MAINBINARYNAME}"',
    '        ReadRegStr $R2 HKLM "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\$1" "UninstallString"',
    '        ${If} $R2 != ""',
    '          ${StrCase} $R3 $R2 "L"',
    '          ${StrLoc} $R4 $R3 "msiexec" ">"',
    '          ${If} $R4 != ""',
    "            StrCpy $WixMode 1",
    '            StrCpy $WixUninstallKey "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\$1"',
    '            StrCpy $WixProductCode "$1"',
    "            ${ExitDo}",
    "          ${EndIf}",
    "        ${EndIf}",
    "      ${EndIf}",
    "    ${EndIf}",
    "  ${Loop}",
    "  Pop $R4",
    "  Pop $R3",
    "  Pop $R2",
    "  Pop $R1",
    "  Pop $R0",
    "  Pop $1",
    "  Pop $0",
    "FunctionEnd",
    "",
    "Function DetectWixInstallation",
    "  StrCpy $WixMode 0",
    '  StrCpy $WixUninstallKey ""',
    '  StrCpy $WixProductCode ""',
    '  StrCpy $WixRegView ""',
    "  SetRegView 64",
    "  Call FindWixInCurrentRegView",
    "  ${If} $WixMode = 1",
    '    StrCpy $WixRegView "64"',
    "  ${Else}",
    "    SetRegView 32",
    "    Call FindWixInCurrentRegView",
    "    ${If} $WixMode = 1",
    '      StrCpy $WixRegView "32"',
    "    ${EndIf}",
    "  ${EndIf}",
    "  SetRegView default",
    "FunctionEnd",
    "",
    "Function UninstallWixVersion",
    "  ${If} $WixMode <> 1",
    "    Return",
    "  ${EndIf}",
    '  DetailPrint "$(DESC_UNINSTALLING_WIX)"',
    "  Push $0",
    "  Push $1",
    "  Push $R0",
    "  Push $R1",
    "  StrCpy $0 $WixProductCode 1",
    "  StrCpy $1 $WixProductCode 1 -1",
    "  ClearErrors",
    '  ${If} $0 == "{"',
    '  ${AndIf} $1 == "}"',
    '    ExecShellWait "runas" "msiexec.exe" "/x $WixProductCode /qn /norestart" SW_HIDE',
    "  ${Else}",
    '    ${If} $WixRegView == "64"',
    "      SetRegView 64",
    "    ${Else}",
    "      SetRegView 32",
    "    ${EndIf}",
    '    ReadRegStr $R1 HKLM "$WixUninstallKey" "UninstallString"',
    "    SetRegView default",
    "    ExecWait '$R1' $R0",
    "    ${If} $R0 <> 0",
    "      SetErrors",
    "    ${EndIf}",
    "  ${EndIf}",
    '  StrCpy $R0 "0"',
    "  ${If} ${Errors}",
    '    StrCpy $R0 "1"',
    "  ${Else}",
    '    ${If} $WixRegView == "64"',
    "      SetRegView 64",
    "    ${Else}",
    "      SetRegView 32",
    "    ${EndIf}",
    '    ReadRegStr $R1 HKLM "$WixUninstallKey" "UninstallString"',
    "    SetRegView default",
    '    ${If} $R1 != ""',
    '      StrCpy $R0 "1"',
    "    ${EndIf}",
    "  ${EndIf}",
    '  ${If} $R0 == "1"',
    "    Pop $R1",
    "    Pop $R0",
    "    Pop $1",
    "    Pop $0",
    '    MessageBox MB_ICONEXCLAMATION|MB_OK "$(DESC_WIX_UNINSTALL_FAILED)" /SD IDOK',
    "    Abort",
    "  ${EndIf}",
    "  Pop $R1",
    "  Pop $R0",
    "  Pop $1",
    "  Pop $0",
    "FunctionEnd",
    "",
    "Function .onInit",
    "  SetShellVarContext current",
    '  ${GetOptions} $CMDLINE "/P" $PassiveMode',
    "  ${IfNot} ${Errors}",
    "    StrCpy $PassiveMode 1",
    "  ${EndIf}",
    '  ${GetOptions} $CMDLINE "/NS" $NoShortcutMode',
    "  ${IfNot} ${Errors}",
    "    StrCpy $NoShortcutMode 1",
    "  ${EndIf}",
    '  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode',
    "  ${IfNot} ${Errors}",
    "    StrCpy $UpdateMode 1",
    "  ${EndIf}",
    "",
    '  ${If} $INSTDIR == "${DEFAULT_INSTALL_DIR}"',
    '    ReadRegStr $4 HKCU "${MANUPRODUCTKEY}" ""',
    '    ${If} $4 == ""',
    '      ReadRegStr $4 HKCU "${MANUKEY}\\说吧！" ""',
    "    ${EndIf}",
    '    ${If} $4 != ""',
    "      StrCpy $INSTDIR $4",
    "    ${EndIf}",
    "  ${EndIf}",
    "",
    '  ReadRegStr $5 HKCU "${UNINSTKEY}" "UninstallString"',
    '  ${If} $5 == ""',
    '    ReadRegStr $5 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\说吧！" "UninstallString"',
    "  ${EndIf}",
    '  ${If} $5 != ""',
    "    StrCpy $UpgradeInPlace 1",
    "  ${EndIf}",
    "",
    "  Call DetectWixInstallation",
    "",
    "  StrCpy $HadDesktopShortcut 0",
    '  ${If} ${FileExists} "$DESKTOP\\${PRODUCTNAME}.lnk"',
    '  ${OrIf} ${FileExists} "$DESKTOP\\说吧！.lnk"',
    "    StrCpy $HadDesktopShortcut 1",
    "  ${ElseIf} $WixMode = 1",
    "    SetShellVarContext all",
    '    ${If} ${FileExists} "$DESKTOP\\${PRODUCTNAME}.lnk"',
    '    ${OrIf} ${FileExists} "$DESKTOP\\说吧！.lnk"',
    "      StrCpy $HadDesktopShortcut 1",
    "    ${EndIf}",
    "    SetShellVarContext current",
    "  ${EndIf}",
    "FunctionEnd",
    "",
    "Function SkipIfPassive",
    "  ${If} $PassiveMode = 1",
    "    Abort",
    "  ${EndIf}",
    "FunctionEnd",
    "",
    "Function ShowFinishPage",
    '  ${If} $mui.FinishPage.ShowReadme != ""',
    "    ${If} $NoShortcutMode = 1",
    "      SendMessage $mui.FinishPage.ShowReadme ${BM_SETCHECK} ${BST_UNCHECKED} 0",
    "    ${ElseIf} $HadDesktopShortcut <> 1",
    "      ${If} $UpdateMode = 1",
    "      ${OrIf} $UpgradeInPlace = 1",
    "        SendMessage $mui.FinishPage.ShowReadme ${BM_SETCHECK} ${BST_UNCHECKED} 0",
    "      ${EndIf}",
    "    ${EndIf}",
    "  ${EndIf}",
    "FunctionEnd",
    "",
    "Function PrepareInstallDirectoryPage",
    '  StrCpy $mui.DirectoryPage.Directory ""',
    "  ${If} $PassiveMode = 1",
    "  ${OrIf} $UpgradeInPlace = 1",
    "    Abort",
    "  ${EndIf}",
    "FunctionEnd",
    "",
    "Function TrimTrailingSlash",
    "  Exch $0",
    "  Push $1",
    "  Push $2",
    '  ${GetRoot} "$0" $2',
    "  ${Do}",
    '    ${If} $0 == ""',
    '    ${OrIf} $0 == "$2"',
    '    ${OrIf} $0 == "$2\\"',
    "      ${ExitDo}",
    "    ${EndIf}",
    "    StrCpy $1 $0 1 -1",
    '    ${If} $1 != "\\"',
    "      ${ExitDo}",
    "    ${EndIf}",
    "    StrCpy $0 $0 -1",
    "  ${Loop}",
    "  Pop $2",
    "  Pop $1",
    "  Exch $0",
    "FunctionEnd",
    "",
    "Function IsDirEmpty",
    "  Exch $0",
    "  Push $1",
    "  Push $2",
    "  Push $3",
    "  StrCpy $2 1",
    "  StrCpy $3 $0 1 -1",
    '  ${If} $3 == "\\"',
    '    StrCpy $3 "$0*.*"',
    "  ${Else}",
    '    StrCpy $3 "$0\\*.*"',
    "  ${EndIf}",
    "  ClearErrors",
    '  FindFirst $1 $0 "$3"',
    "  ${IfNot} ${Errors}",
    "    ${Do}",
    '      ${If} $0 != "."',
    '      ${AndIf} $0 != ".."',
    "        StrCpy $2 0",
    "        ${ExitDo}",
    "      ${EndIf}",
    "      ClearErrors",
    "      FindNext $1 $0",
    "    ${LoopUntil} ${Errors}",
    "    FindClose $1",
    "  ${EndIf}",
    "  ClearErrors",
    "  StrCpy $0 $2",
    "  Pop $3",
    "  Pop $2",
    "  Pop $1",
    "  Exch $0",
    "FunctionEnd",
    "",
    "; 离开目录选择页前保护已有其他文件的非空公共目录（仅全新安装且无旧安装标记时提示拦截）。",
    "Function LeaveInstallDirectory",
    "  ${If} $UpgradeInPlace = 1",
    "    Return",
    "  ${EndIf}",
    "  Push $0",
    "  Push $1",
    "  Push $2",
    "  Push $INSTDIR",
    "  Call TrimTrailingSlash",
    "  Pop $0",
    "",
    "  StrCpy $1 $0 1 -1",
    '  ${If} $1 == "\\"',
    '    StrCpy $2 "$0"',
    "  ${Else}",
    '    StrCpy $2 "$0\\"',
    "  ${EndIf}",
    "",
    '  ${If} ${FileExists} "$2*.*"',
    '  ${AndIfNot} ${FileExists} "$2${MAINBINARYNAME}.exe"',
    '  ${AndIfNot} ${FileExists} "$2say-it.exe"',
    '  ${AndIfNot} ${FileExists} "$2${INSTALLEDFILES}"',
    "    Push $0",
    "    Call IsDirEmpty",
    "    Pop $1",
    "    ${If} $1 = 0",
    '      StrCpy $INSTDIR "$2${INSTALLDIRNAME}"',
    '      ${If} $mui.DirectoryPage.Directory != ""',
    '        SendMessage $mui.DirectoryPage.Directory ${WM_SETTEXT} 0 "STR:$INSTDIR"',
    "      ${EndIf}",
    "      Pop $2",
    "      Pop $1",
    "      Pop $0",
    '      MessageBox MB_ICONINFORMATION|MB_OK "$(DESC_INSTALL_DIR_NON_EMPTY)"',
    "      Abort",
    "    ${EndIf}",
    "  ${EndIf}",
    "",
    '  StrCpy $INSTDIR "$0"',
    "  Pop $2",
    "  Pop $1",
    "  Pop $0",
    "FunctionEnd",
    "",
    "; 将旧键名 $0 的 StartupApproved 状态安全迁移到 ${PRODUCTNAME}；通过栈返回 \"1\" 表示可继续，\"0\" 表示读写异常需保留旧项不动。",
    "Function MigrateStartupApproved",
    "  Exch $0",
    "  Push $1",
    "  Push $2",
    "  Push $3",
    "  Push $4",
    '  StrCpy $3 "0"',
    "  System::Alloc 64",
    "  Pop $1",
    "  ${If} $1 <> 0",
    `    System::Call 'advapi32::RegGetValueW(p 0x80000001, w "\${STARTUP_APPROVED_KEY}", w "$0", i 0x00000008, p 0, p r1, *i 64 r2) i .r4'`,
    "    ${If} $4 = 0",
    "    ${AndIf} $2 > 0",
    `      System::Call 'advapi32::RegSetKeyValueW(p 0x80000001, w "\${STARTUP_APPROVED_KEY}", w "\${PRODUCTNAME}", i 3, p r1, i r2) i .r4'`,
    "      ${If} $4 = 0",
    '        StrCpy $3 "1"',
    "      ${EndIf}",
    "    ${ElseIf} $4 = 2",
    "    ${OrIf} $4 = 3",
    `      System::Call 'advapi32::RegGetValueW(p 0x80000001, w "\${STARTUP_APPROVED_KEY}", w "\${PRODUCTNAME}", i 0x00000008, p 0, p 0, *i 0 r2) i .r4'`,
    "      ${If} $4 = 2",
    "      ${OrIf} $4 = 3",
    '        StrCpy $3 "1"',
    "      ${ElseIf} $4 = 0",
    "        ClearErrors",
    '        DeleteRegValue HKCU "${STARTUP_APPROVED_KEY}" "${PRODUCTNAME}"',
    "        ${IfNot} ${Errors}",
    '          StrCpy $3 "1"',
    "        ${EndIf}",
    "      ${EndIf}",
    "    ${EndIf}",
    "    System::Free $1",
    "  ${EndIf}",
    "  StrCpy $0 $3",
    "  Pop $4",
    "  Pop $3",
    "  Pop $2",
    "  Pop $1",
    "  Exch $0",
    "FunctionEnd",
    "",
    "Function RemovePreviousFiles",
    "  ClearErrors",
    '  FileOpen $R9 "$INSTDIR\\${INSTALLEDFILES}" r',
    "  ${If} ${Errors}",
    "    Return",
    "  ${EndIf}",
    "  ${Do}",
    "    ClearErrors",
    "    FileRead $R9 $R8",
    "    ${If} ${Errors}",
    "      ${ExitDo}",
    "    ${EndIf}",
    "    ${TrimNewLines} $R8 $R8",
    '    ${If} $R8 != ""',
    "      StrCpy $R7 $R8 15",
    '      ${If} $R7 == "target\\release\\"',
    '        StrCpy $R8 $R8 "" 15',
    "      ${EndIf}",
    '      Delete "$INSTDIR\\$R8"',
    '      ${GetParent} "$INSTDIR\\$R8" $R7',
    "      ${If} $R7 != $INSTDIR",
    "        RMDir $R7",
    "      ${EndIf}",
    "    ${EndIf}",
    "  ${Loop}",
    "  FileClose $R9",
    '  Delete "$INSTDIR\\${INSTALLEDFILES}"',
    "FunctionEnd",
    "",
    "Function WriteDesktopShortcut",
    '  CreateShortcut "$DESKTOP\\${PRODUCTNAME}.lnk" "$INSTDIR\\${MAINBINARYNAME}.exe" "" "$INSTDIR\\${MAINBINARYNAME}.exe" 0',
    '  !insertmacro SetLnkAppUserModelId "$DESKTOP\\${PRODUCTNAME}.lnk"',
    "FunctionEnd",
    "",
    "Function WriteStartMenuShortcut",
    '  CreateShortcut "$SMPROGRAMS\\${PRODUCTNAME}.lnk" "$INSTDIR\\${MAINBINARYNAME}.exe" "" "$INSTDIR\\${MAINBINARYNAME}.exe" 0',
    '  !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\\${PRODUCTNAME}.lnk"',
    "FunctionEnd",
    "",
    "Function CreateOrUpdateDesktopShortcut",
    "  ${If} $NoShortcutMode = 1",
    "    Return",
    "  ${EndIf}",
    "  ${If} $UpdateMode = 1",
    "  ${AndIf} $HadDesktopShortcut <> 1",
    "    Return",
    "  ${EndIf}",
    "  Call WriteDesktopShortcut",
    "FunctionEnd",
    "",
    "Section Install",
    "  SetOutPath $INSTDIR",
    "  !insertmacro ENSURE_APP_CLOSED install",
    "  Call UninstallWixVersion",
    "",
    '  Delete "$INSTDIR\\onnxruntime.dll"',
    '  Delete "$INSTDIR\\onnxruntime_providers_shared.dll"',
    '  Delete "$INSTDIR\\sherpa-onnx-c-api.dll"',
    '  Delete "$INSTDIR\\sherpa-onnx-cxx-api.dll"',
    '  Delete "$INSTDIR\\transcribe.dll"',
    '  Delete "$INSTDIR\\ggml*.dll"',
    '  Delete "$INSTDIR\\say-it.exe"',
    '  Delete "$INSTDIR\\WebView2Loader.dll"',
    '  Delete "$INSTDIR\\sayit-sdk.exe"',
    "  Call RemovePreviousFiles",
    "  SetOutPath $INSTDIR",
    "",
    ...createDirs.map((dir) => `  CreateDirectory "$INSTDIR\\${toWinPath(dir)}"`),
    ...normalizedFiles.map(
      (file) => `  File /a "/oname=${file.relWin}" "${file.srcWin}"`,
    ),
    "",
    '  WriteRegStr HKCU "Software\\Classes\\.sayit" "" "${FILEASSOC_PROGID}"',
    '  WriteRegStr HKCU "Software\\Classes\\.sayit" "Content Type" "${FILEASSOC_MIME}"',
    '  WriteRegStr HKCU "Software\\Classes\\${FILEASSOC_PROGID}" "" "${FILEASSOC_DESC}"',
    '  WriteRegStr HKCU "Software\\Classes\\${FILEASSOC_PROGID}\\DefaultIcon" "" "$\\"$INSTDIR\\${MAINBINARYNAME}.exe$\\",0"',
    '  WriteRegStr HKCU "Software\\Classes\\${FILEASSOC_PROGID}\\shell\\open" "" "Open with ${PRODUCTNAME}"',
    '  WriteRegStr HKCU "Software\\Classes\\${FILEASSOC_PROGID}\\shell\\open\\command" "" "$\\"$INSTDIR\\${MAINBINARYNAME}.exe$\\" $\\"%1$\\""',
    "",
    '  DeleteRegKey HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\说吧！"',
    '  DeleteRegKey HKCU "${MANUKEY}\\说吧！"',
    '  DeleteRegKey HKCU "Software\\Classes\\说吧！扩展包"',
    '  StrCpy $R5 "0"',
    '  StrCpy $R6 "0"',
    '  StrCpy $R4 ""',
    "  ClearErrors",
    '  ReadRegStr $R0 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${PRODUCTNAME}"',
    "  ${IfNot} ${Errors}",
    '    ${If} $R0 != ""',
    '      StrCpy $R5 "1"',
    '      StrCpy $R6 "1"',
    "    ${EndIf}",
    "  ${EndIf}",
    "  ClearErrors",
    '  ReadRegStr $R1 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${MAINBINARYNAME}"',
    "  ${IfNot} ${Errors}",
    '    ${If} $R1 != ""',
    '    ${AndIf} $R4 == ""',
    '      StrCpy $R4 "${MAINBINARYNAME}"',
    "    ${EndIf}",
    "  ${EndIf}",
    "  ClearErrors",
    '  ReadRegStr $R1 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "说吧！"',
    "  ${IfNot} ${Errors}",
    '    ${If} $R1 != ""',
    '    ${AndIf} $R4 == ""',
    '      StrCpy $R4 "说吧！"',
    "    ${EndIf}",
    "  ${EndIf}",
    '  ${If} $R5 == "1"',
    '    WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${PRODUCTNAME}" "$\\"$INSTDIR\\${MAINBINARYNAME}.exe$\\" --autostarted"',
    '  ${ElseIf} $R4 != ""',
    "    Push $R4",
    "    Call MigrateStartupApproved",
    "    Pop $R7",
    '    ${If} $R7 == "1"',
    "      ClearErrors",
    '      WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${PRODUCTNAME}" "$\\"$INSTDIR\\${MAINBINARYNAME}.exe$\\" --autostarted"',
    "      ${IfNot} ${Errors}",
    "        ClearErrors",
    '        ReadRegStr $R0 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${PRODUCTNAME}"',
    "        ${IfNot} ${Errors}",
    '        ${AndIf} $R0 != ""',
    '          StrCpy $R6 "1"',
    "        ${EndIf}",
    "      ${EndIf}",
    "    ${EndIf}",
    "  ${Else}",
    '    StrCpy $R6 "1"',
    "  ${EndIf}",
    '  ${If} $R6 == "1"',
    '    DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${MAINBINARYNAME}"',
    '    DeleteRegValue HKCU "${STARTUP_APPROVED_KEY}" "${MAINBINARYNAME}"',
    '    DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "说吧！"',
    '    DeleteRegValue HKCU "${STARTUP_APPROVED_KEY}" "说吧！"',
    "  ${EndIf}",
    '  ${If} ${FileExists} "$DESKTOP\\说吧！.lnk"',
    '    Delete "$DESKTOP\\说吧！.lnk"',
    '    ${IfNot} ${FileExists} "$DESKTOP\\${PRODUCTNAME}.lnk"',
    '      CreateShortcut "$DESKTOP\\${PRODUCTNAME}.lnk" "$INSTDIR\\${MAINBINARYNAME}.exe" "" "$INSTDIR\\${MAINBINARYNAME}.exe" 0',
    '      !insertmacro SetLnkAppUserModelId "$DESKTOP\\${PRODUCTNAME}.lnk"',
    "    ${EndIf}",
    "  ${EndIf}",
    '  ${If} ${FileExists} "$SMPROGRAMS\\说吧！.lnk"',
    '    Delete "$SMPROGRAMS\\说吧！.lnk"',
    '    ${IfNot} ${FileExists} "$SMPROGRAMS\\${PRODUCTNAME}.lnk"',
    '      CreateShortcut "$SMPROGRAMS\\${PRODUCTNAME}.lnk" "$INSTDIR\\${MAINBINARYNAME}.exe" "" "$INSTDIR\\${MAINBINARYNAME}.exe" 0',
    '      !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\\${PRODUCTNAME}.lnk"',
    "    ${EndIf}",
    "  ${EndIf}",
    "",
    '  WriteUninstaller "$INSTDIR\\uninstall.exe"',
    '  WriteRegStr HKCU "${MANUPRODUCTKEY}" "" "$INSTDIR"',
    '  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"',
    '  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\\"$INSTDIR\\${MAINBINARYNAME}.exe$\\""',
    '  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"',
    '  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"',
    '  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$\\"$INSTDIR$\\""',
    '  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\\"$INSTDIR\\uninstall.exe$\\""',
    '  WriteRegStr HKCU "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"',
    '  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1',
    '  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1',
    '  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2',
    '  IntFmt $0 "0x%08X" $0',
    '  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "$0"',
    "",
    "  ${If} $NoShortcutMode <> 1",
    "    ${If} $UpdateMode <> 1",
    "    ${OrIf} $WixMode = 1",
    '    ${OrIf} ${FileExists} "$SMPROGRAMS\\${PRODUCTNAME}.lnk"',
    "      Call WriteStartMenuShortcut",
    "    ${EndIf}",
    "  ${EndIf}",
    "  ${If} $NoShortcutMode <> 1",
    "    ${If} $HadDesktopShortcut = 1",
    "      Call WriteDesktopShortcut",
    "    ${ElseIf} $PassiveMode = 1",
    "    ${OrIf} ${Silent}",
    "      Call CreateOrUpdateDesktopShortcut",
    "    ${EndIf}",
    "  ${EndIf}",
    "",
    '  FileOpen $R9 "$INSTDIR\\${INSTALLEDFILES}" w',
    ...normalizedFiles.map((file) => `  FileWrite $R9 "${file.relWin}$\\r$\\n"`),
    "  FileClose $R9",
    "",
    "  !insertmacro REFRESH_SHELL_ASSOC",
    "",
    "  ${If} $PassiveMode = 1",
    "    SetAutoClose true",
    "  ${EndIf}",
    "SectionEnd",
    "",
    "Function .onInstSuccess",
    "  ${If} $PassiveMode = 1",
    "  ${OrIf} ${Silent}",
    '    ${GetOptions} $CMDLINE "/R" $R0',
    "    ${IfNot} ${Errors}",
    '      Exec "$\\"$INSTDIR\\${MAINBINARYNAME}.exe$\\""',
    "    ${EndIf}",
    "  ${EndIf}",
    "FunctionEnd",
    "",
    "Function un.onInit",
    "  SetShellVarContext current",
    "  StrCpy $DeleteAppDataCheckboxState 0",
    '  ${GetOptions} $CMDLINE "/P" $PassiveMode',
    "  ${IfNot} ${Errors}",
    "    StrCpy $PassiveMode 1",
    "  ${EndIf}",
    '  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode',
    "  ${IfNot} ${Errors}",
    "    StrCpy $UpdateMode 1",
    "  ${EndIf}",
    "FunctionEnd",
    "",
    "Function un.SkipIfPassive",
    "  ${If} $PassiveMode = 1",
    "    Abort",
    "  ${EndIf}",
    "FunctionEnd",
    "",
    "Function un.ConfirmShow",
    '  FindWindow $1 "#32770" "" $HWNDPARENT',
    '  System::Call "user32::GetDpiForWindow(p r1) i .r2"',
    "  ${If} $2 <= 0",
    "    StrCpy $2 96",
    "  ${EndIf}",
    "  ${If} $(^RTL) = 1",
    "    IntOp $3 ${__NSD_CheckBox_EXSTYLE} | ${WS_EX_LAYOUTRTL}",
    "    IntOp $4 50 * $2",
    "  ${Else}",
    '    StrCpy $3 "${__NSD_CheckBox_EXSTYLE}"',
    "    IntOp $4 0 * $2",
    "  ${EndIf}",
    "  IntOp $5 100 * $2",
    "  IntOp $6 400 * $2",
    "  IntOp $7 25 * $2",
    "  IntOp $4 $4 / 96",
    "  IntOp $5 $5 / 96",
    "  IntOp $6 $6 / 96",
    "  IntOp $7 $7 / 96",
    '  System::Call \'user32::CreateWindowEx(i r3, w "${__NSD_CheckBox_CLASS}", w "$(DESC_DELETE_APP_DATA)", i ${__NSD_CheckBox_STYLE}, i r4, i r5, i r6, i r7, p r1, i0, i0, i0) i .s\'',
    "  Pop $DeleteAppDataCheckbox",
    "  SendMessage $HWNDPARENT ${WM_GETFONT} 0 0 $1",
    "  SendMessage $DeleteAppDataCheckbox ${WM_SETFONT} $1 1",
    "FunctionEnd",
    "",
    "Function un.ConfirmLeave",
    "  SendMessage $DeleteAppDataCheckbox ${BM_GETCHECK} 0 0 $DeleteAppDataCheckboxState",
    "FunctionEnd",
    "",
    "; 递归删除应用数据目录，遇到重解析点（联接点/符号链接，FILE_ATTRIBUTE_REPARSE_POINT=0x0400）绝不跟进删除其目标内容。",
    "Function un.SafeRemoveDir",
    "  Exch $R0",
    "  Push $R1",
    "  Push $R2",
    "  Push $R3",
    "  Push $R4",
    "  Push $R5",
    '  ${If} $R0 == ""',
    "    Goto safe_rm_done",
    "  ${EndIf}",
    "  System::Call 'kernel32::GetFileAttributesW(w R0) i .R3'",
    "  ${If} $R3 = -1",
    "    Goto safe_rm_done",
    "  ${EndIf}",
    "  IntOp $R4 $R3 & 0x0400",
    "  ${If} $R4 <> 0",
    "    Goto safe_rm_done",
    "  ${EndIf}",
    "  IntOp $R4 $R3 & 0x0010",
    "  ${If} $R4 = 0",
    "    Goto safe_rm_done",
    "  ${EndIf}",
    "  ClearErrors",
    '  FindFirst $R1 $R2 "$R0\\*.*"',
    "  ${IfNot} ${Errors}",
    '    ${DoWhile} $R2 != ""',
    '      ${If} $R2 != "."',
    '      ${AndIf} $R2 != ".."',
    '        StrCpy $R5 "$R0\\$R2"',
    "        System::Call 'kernel32::GetFileAttributesW(w R5) i .R3'",
    "        ${If} $R3 <> -1",
    "          IntOp $R4 $R3 & 0x0400",
    "          ${If} $R4 <> 0",
    "            IntOp $R4 $R3 & 0x0010",
    "            ${If} $R4 <> 0",
    "              System::Call 'kernel32::RemoveDirectoryW(w R5)'",
    "            ${Else}",
    "              System::Call 'kernel32::DeleteFileW(w R5)'",
    "            ${EndIf}",
    "          ${Else}",
    "            IntOp $R4 $R3 & 0x0010",
    "            ${If} $R4 <> 0",
    "              Push $R5",
    "              Call un.SafeRemoveDir",
    "            ${Else}",
    "              SetFileAttributes $R5 NORMAL",
    "              Delete $R5",
    "            ${EndIf}",
    "          ${EndIf}",
    "        ${EndIf}",
    "      ${EndIf}",
    "      ClearErrors",
    "      FindNext $R1 $R2",
    "      ${If} ${Errors}",
    "        ${ExitDo}",
    "      ${EndIf}",
    "    ${Loop}",
    "    FindClose $R1",
    "  ${EndIf}",
    "  SetFileAttributes $R0 NORMAL",
    "  RMDir $R0",
    "  safe_rm_done:",
    "  Pop $R5",
    "  Pop $R4",
    "  Pop $R3",
    "  Pop $R2",
    "  Pop $R1",
    "  Pop $R0",
    "FunctionEnd",
    "",
    "Section Uninstall",
    "  !insertmacro ENSURE_APP_CLOSED uninstall",
    "",
    "  ; 真实卸载时检测并注销系统 TSF 输入法，避免残留无效文本服务项；注销失败或取消提权时明确提示并中止，不静默删除 SayIt.exe。",
    "  ${If} $UpdateMode <> 1",
    "    !insertmacro CHECK_TSF_REGISTERED $R1",
    '    ${If} $R1 != ""',
    '      ${If} ${FileExists} "$INSTDIR\\${MAINBINARYNAME}.exe"',
    "        tsf_unreg_retry:",
    "        ClearErrors",
    '        ExecShellWait "runas" "$INSTDIR\\${MAINBINARYNAME}.exe" "--ime-unregister" SW_HIDE',
    '        StrCpy $R5 "0"',
    "        ${If} ${Errors}",
    '          StrCpy $R5 "1"',
    "        ${Else}",
    "          !insertmacro CHECK_TSF_REGISTERED $R1",
    '          ${If} $R1 != ""',
    '            StrCpy $R5 "1"',
    "          ${EndIf}",
    "        ${EndIf}",
    '        ${If} $R5 == "1"',
    '          MessageBox MB_ICONEXCLAMATION|MB_RETRYCANCEL "$(DESC_TSF_UNREG_FAILED)" /SD IDCANCEL IDRETRY tsf_unreg_retry',
    "          Abort",
    "        ${EndIf}",
    "      ${EndIf}",
    "    ${EndIf}",
    "  ${EndIf}",
    "",
    '  Delete "$INSTDIR\\onnxruntime.dll"',
    '  Delete "$INSTDIR\\onnxruntime_providers_shared.dll"',
    '  Delete "$INSTDIR\\sherpa-onnx-c-api.dll"',
    '  Delete "$INSTDIR\\sherpa-onnx-cxx-api.dll"',
    '  Delete "$INSTDIR\\transcribe.dll"',
    '  Delete "$INSTDIR\\ggml*.dll"',
    ...normalizedFiles.map((file) => `  Delete "$INSTDIR\\${file.relWin}"`),
    '  Delete "$INSTDIR\\uninstall.exe"',
    '  Delete "$INSTDIR\\${INSTALLEDFILES}"',
    ...removeDirs.map((dir) => `  RMDir "$INSTDIR\\${toWinPath(dir)}"`),
    '  RMDir "$INSTDIR"',
    "",
    `  DeleteRegKey HKCU "Software\\Classes\\${bundleId}.1"`,
    `  DeleteRegValue HKCU "Software\\Classes\\.sayit\\OpenWithProgids" "${bundleId}.1"`,
    '  DeleteRegKey /ifempty HKCU "Software\\Classes\\.sayit\\OpenWithProgids"',
    '  ReadRegStr $R0 HKCU "Software\\Classes\\.sayit" ""',
    '  ${If} $R0 == "${FILEASSOC_PROGID}"',
    '    DeleteRegKey HKCU "Software\\Classes\\.sayit"',
    "  ${EndIf}",
    '  DeleteRegKey HKCU "Software\\Classes\\${FILEASSOC_PROGID}"',
    "  !insertmacro REFRESH_SHELL_ASSOC",
    "",
    "  ${If} $UpdateMode <> 1",
    '    Delete "$SMPROGRAMS\\${PRODUCTNAME}.lnk"',
    '    Delete "$DESKTOP\\${PRODUCTNAME}.lnk"',
    '    DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "说吧！"',
    '    DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${PRODUCTNAME}"',
    '    DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${MAINBINARYNAME}"',
    '    DeleteRegValue HKCU "${STARTUP_APPROVED_KEY}" "说吧！"',
    '    DeleteRegValue HKCU "${STARTUP_APPROVED_KEY}" "${PRODUCTNAME}"',
    '    DeleteRegValue HKCU "${STARTUP_APPROVED_KEY}" "${MAINBINARYNAME}"',
    '    DeleteRegKey HKCU "${MANUPRODUCTKEY}"',
    '    DeleteRegKey /ifempty HKCU "${MANUKEY}"',
    "  ${EndIf}",
    '  DeleteRegKey HKCU "${UNINSTKEY}"',
    "",
    "  ${If} $DeleteAppDataCheckboxState = 1",
    "  ${AndIf} $UpdateMode <> 1",
    "  ${AndIf} $PassiveMode <> 1",
    "  ${AndIfNot} ${Silent}",
    '  ${AndIf} "${BUNDLEID}" != ""',
    "    SetShellVarContext current",
    '    Push "$APPDATA\\${BUNDLEID}"',
    "    Call un.SafeRemoveDir",
    '    Push "$LOCALAPPDATA\\${BUNDLEID}"',
    "    Call un.SafeRemoveDir",
    "  ${EndIf}",
    "",
    "  ${If} $PassiveMode = 1",
    "  ${OrIf} $UpdateMode = 1",
    "    SetAutoClose true",
    "  ${EndIf}",
    "SectionEnd",
    "",
  ];

  return lines.join("\r\n");
}

/** 定位系统或缓存中的 NSIS `makensis.exe`。 */
export function findMakensis(env = process.env) {
  const candidates = [
    env.MAKENSIS_BIN?.trim(),
    "makensis.exe",
    "makensis",
    "C:\\Program Files (x86)\\NSIS\\makensis.exe",
    "C:\\Program Files\\NSIS\\makensis.exe",
    env["ProgramFiles(x86)"] ? path.join(env["ProgramFiles(x86)"], "NSIS", "makensis.exe") : null,
    env.ProgramFiles ? path.join(env.ProgramFiles, "NSIS", "makensis.exe") : null,
    "C:\\ProgramData\\chocolatey\\bin\\makensis.exe",
    env.LOCALAPPDATA ? path.join(env.LOCALAPPDATA, "tauri", "NSIS", "makensis.exe") : null,
  ].filter(Boolean);

  for (const candidate of Array.from(new Set(candidates))) {
    const check = spawnSync(candidate, ["/VERSION"], { stdio: "ignore" });
    if (!check.error && check.status === 0) {
      return candidate;
    }
  }
  throw new Error(
    "未找到 makensis.exe。请安装 NSIS 或通过环境变量 MAKENSIS_BIN 指定路径。",
  );
}

function runCheckedNode(scriptArgs) {
  const result = spawnSync(process.execPath, scriptArgs, {
    cwd: REPO_ROOT,
    stdio: "inherit",
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

function buildWindowsArtifacts() {
  runCheckedNode(["scripts/build-context-probe.mjs", "--force"]);
  runCheckedNode(["scripts/build-llm-engine.mjs", "--force"]);

  const tauriTargetDir = path.resolve(
    process.env.CARGO_TARGET_DIR || path.join(REPO_ROOT, "src-tauri/target"),
  );
  repairIncompleteSherpaCache({ profile: "release", targetRoot: tauriTargetDir });
  const mcpSpec = buildSayitMcpCargoSpec(process.env);
  const mcpBuild = spawnCargo(mcpSpec.args, {
    cwd: REPO_ROOT,
    stdio: "inherit",
    env: mcpSpec.env,
  });
  if (mcpBuild.error) throw mcpBuild.error;
  if (mcpBuild.status !== 0) process.exit(mcpBuild.status ?? 1);
  const mcpExePath = path.join(tauriTargetDir, "release", "sayit-mcp.exe");

  const nativeTargetDir = path.resolve(
    process.env.CARGO_TARGET_DIR || path.join(REPO_ROOT, "native/target"),
  );
  repairIncompleteSherpaCache({ profile: "release", targetRoot: nativeTargetDir });
  const nativeBuild = spawnCargo(
    [
      "build",
      "--release",
      "--locked",
      "--manifest-path",
      "native/Cargo.toml",
      "--message-format=json-render-diagnostics",
    ],
    {
      cwd: REPO_ROOT,
      stdio: ["inherit", "pipe", "inherit"],
      encoding: "utf8",
      maxBuffer: 256 * 1024 * 1024,
    },
  );
  if (nativeBuild.error) throw nativeBuild.error;
  if (nativeBuild.status !== 0) process.exit(nativeBuild.status ?? 1);

  let nativeExePath = null;
  let transcribeRuntimeDir = null;
  for (const line of nativeBuild.stdout.split(/\r?\n/)) {
    if (!line.startsWith("{")) continue;
    const message = JSON.parse(line);
    if (
      message.reason === "build-script-executed" &&
      typeof message.package_id === "string" &&
      message.package_id.includes("transcribe-cpp-sys") &&
      typeof message.out_dir === "string"
    ) {
      const candidate = path.join(message.out_dir, "bin");
      if (existsSync(candidate)) transcribeRuntimeDir = candidate;
    } else if (
      message.reason === "compiler-artifact" &&
      message.target?.name === "sayit-nsh" &&
      message.executable &&
      message.profile?.test !== true
    ) {
      nativeExePath = message.executable;
    }
  }
  return { nativeExePath, mcpExePath, nativeTargetDir, transcribeRuntimeDir };
}

function listFilesUnder(dir, prefix = "") {
  const results = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...listFilesUnder(full, rel));
    } else if (entry.isFile()) {
      results.push(rel);
    }
  }
  return results;
}

function main() {
  if (process.platform !== "win32") {
    throw new Error("package-native-windows.mjs 仅支持在 Windows 上运行。");
  }

  const options = parseWindowsPackageArgs(process.argv.slice(2));
  const pkg = JSON.parse(readFileSync(path.join(REPO_ROOT, "package.json"), "utf8"));
  const tauriConf = JSON.parse(readFileSync(path.join(REPO_ROOT, "src-tauri/tauri.conf.json"), "utf8"));
  const version = pkg.version;

  const defaultTauriTargetDir = path.resolve(
    process.env.CARGO_TARGET_DIR || path.join(REPO_ROOT, "src-tauri/target"),
  );
  const defaultNativeTargetDir = path.resolve(
    process.env.CARGO_TARGET_DIR || path.join(REPO_ROOT, "native/target"),
  );
  let built = {
    nativeExePath: path.join(defaultNativeTargetDir, "release", "sayit-nsh.exe"),
    mcpExePath: path.join(defaultTauriTargetDir, "release", "sayit-mcp.exe"),
    nativeTargetDir: defaultNativeTargetDir,
    transcribeRuntimeDir: null,
  };
  if (!options.skipBuild) {
    built = buildWindowsArtifacts();
  }

  const runtimeLibDirs = Array.from(
    new Set(
      [
        path.join(REPO_ROOT, "native/target/release/runtime-libs"),
        path.join(built.nativeTargetDir, "release/runtime-libs"),
        built.transcribeRuntimeDir,
        path.join(built.nativeTargetDir, "release"),
        path.join(REPO_ROOT, "native/target/release"),
        findFallbackTranscribeBinDir(path.join(built.nativeTargetDir, "release")),
      ].filter(Boolean),
    ),
  );

  const plan = collectWindowsStagePlan({
    repoRoot: REPO_ROOT,
    nativeExePath:
      built.nativeExePath || path.join(built.nativeTargetDir, "release", "sayit-nsh.exe"),
    mcpExePath: built.mcpExePath,
    runtimeLibDirs,
  });

  const outputDir = path.resolve(
    options.outputDir || path.join(REPO_ROOT, "native/target/release/bundle/nsis"),
  );
  const stageDir = path.resolve(
    options.stageDir || path.join(REPO_ROOT, "native/target/release/bundle/nsis-stage"),
  );
  rmSync(stageDir, { recursive: true, force: true });
  mkdirSync(stageDir, { recursive: true });
  mkdirSync(outputDir, { recursive: true });

  for (const dir of plan.directories) {
    mkdirSync(path.join(stageDir, dir), { recursive: true });
  }
  for (const file of plan.files) {
    const dest = path.join(stageDir, file.destRel);
    mkdirSync(path.dirname(dest), { recursive: true });
    copyFileSync(file.src, dest);
  }

  // 二次核验磁盘暂存目录：确认零 sayit-sdk.exe 且所有二进制与运行库均已落盘。
  validateWindowsStageEntries(listFilesUnder(stageDir));

  const installerPath = path.join(outputDir, `SayIt_${version}_x64-setup.exe`);
  const iconCandidate = path.join(REPO_ROOT, "src-tauri/icons/icon.ico");
  const nsiScript = buildWindowsNsisScript({
    version,
    productName: tauriConf.productName || "说吧!",
    mainBinaryName: tauriConf.mainBinaryName || "SayIt",
    publisher: tauriConf.bundle?.publisher || "痕继痕迹",
    bundleId: tauriConf.identifier || "com.henjicc.sayit",
    stageDir,
    outFile: installerPath,
    iconPath: existsSync(iconCandidate) ? iconCandidate : "",
    stagedFiles: plan.files,
    stagedDirs: plan.directories,
  });
  const nsiPath = path.join(stageDir, "installer.nsi");
  writeFileSync(nsiPath, nsiScript, "utf8");

  if (options.stageOnly) {
    console.log(`Windows 原生版暂存与 NSIS 脚本已就绪（--stage-only）：${stageDir}`);
    return;
  }

  rmSync(installerPath, { force: true });
  const makensis = findMakensis(process.env);
  const nsisResult = spawnSync(makensis, ["/INPUTCHARSET", "UTF8", nsiPath], {
    cwd: REPO_ROOT,
    stdio: "inherit",
  });
  if (nsisResult.error) throw nsisResult.error;
  if (nsisResult.status !== 0) process.exit(nsisResult.status ?? 1);
  if (!existsSync(installerPath)) {
    throw new Error(`makensis 未生成预期安装包：${installerPath}`);
  }
  console.log(`已生成 Windows 原生安装包：${installerPath}`);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntrypoint) {
  main();
}
