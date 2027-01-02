import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import {
  buildMacNativeTestEnv,
  parseNativeTestArgs,
  resolveWindowsRuntimeCandidateDirs,
} from "./run-native-tests.mjs";
import {
  buildSayitMcpCargoSpec as buildWindowsSayitMcpCargoSpec,
  buildWindowsNsisScript,
  collectWindowsStagePlan,
  formatNsisFourPartVersion,
  parseWindowsPackageArgs,
  validateWindowsStageEntries,
} from "./package-native-windows.mjs";
import { LLM_ENGINE_BUILD_ARGS } from "./build-llm-engine.mjs";
import {
  buildMacInfoPlist,
  buildSayitMcpCargoSpec as buildMacSayitMcpCargoSpec,
  collectMacStagePlan,
  extractPlistUsageDescriptions,
  isAllowedMachORpath,
  parseMachORpaths,
  parseMacPackageArgs,
  resolveMacSigningMode,
  validateMacStageEntries,
} from "./package-native-macos.mjs";
import {
  isUnderNativeTarget,
  parseValidateMacBundleArgs,
  resolveDefaultBundleTarget,
  shouldValidateAsNative,
  validateNativeBundleRequirements,
} from "./validate-macos-bundle.mjs";

function touch(filePath, content = "stub") {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, "utf8");
}

function createFakeWindowsFixtures(root) {
  touch(path.join(root, "native/target/release/sayit-nsh.exe"));
  touch(path.join(root, "src-tauri/target/release/sayit-mcp.exe"));
  touch(path.join(root, "src-tauri/binaries/sayit-llm-x86_64-pc-windows-msvc.exe"));
  touch(path.join(root, "src-tauri/binaries/context-probe-x86_64-pc-windows-msvc.exe"));
  for (const dll of [
    "onnxruntime.dll",
    "onnxruntime_providers_shared.dll",
    "sherpa-onnx-c-api.dll",
    "sherpa-onnx-cxx-api.dll",
    "transcribe.dll",
    "ggml.dll",
    "ggml-base.dll",
    "ggml-cpu-x64.dll",
    "ggml-vulkan.dll",
  ]) {
    touch(path.join(root, "native/target/release/runtime-libs", dll));
  }
  touch(path.join(root, "src-tauri/resources/ocr/PP-OCRv6_tiny_det.mnn"));
  touch(path.join(root, "src-tauri/resources/licenses/GPL-3.0.txt"));
}

function createFakeMacFixtures(root) {
  touch(path.join(root, "native/target/release/sayit-nsh"));
  touch(path.join(root, "src-tauri/target/release/sayit-mcp"));
  touch(path.join(root, "src-tauri/binaries/sayit-llm-aarch64-apple-darwin"));
  touch(path.join(root, "src-tauri/binaries/sayit-apple-speech-aarch64-apple-darwin"));
  touch(path.join(root, "native/target/release/runtime-libs/libsherpa-onnx-c-api.dylib"));
  touch(path.join(root, "native/target/release/runtime-libs/libonnxruntime.dylib"));
  touch(path.join(root, "src-tauri/icons/icon.icns"));
  touch(path.join(root, "src-tauri/resources/licenses/GPL-3.0.txt"));
}

test("parseNativeTestArgs 默认附加 --test-threads=4 并正确拆分 Cargo 与 libtest 参数", () => {
  const empty = parseNativeTestArgs([]);
  assert.deepEqual(empty.cargoArgs, []);
  assert.deepEqual(empty.harnessArgs, ["--test-threads=4"]);
  assert.equal(empty.profile, "debug");
  assert.equal(empty.noRun, false);
  assert.deepEqual(empty.cargoTestArgs, [
    "test",
    "--manifest-path",
    "native/Cargo.toml",
    "--",
    "--test-threads=4",
  ]);

  const filtered = parseNativeTestArgs(["--features", "beta-isolated", "--release", "identity"]);
  assert.deepEqual(filtered.cargoArgs, ["--features", "beta-isolated", "--release"]);
  assert.deepEqual(filtered.harnessArgs, ["identity", "--test-threads=4"]);
  assert.equal(filtered.profile, "release");

  const customThreadsEq = parseNativeTestArgs(["--", "mcp", "--test-threads=1", "--nocapture"]);
  assert.deepEqual(customThreadsEq.harnessArgs, ["mcp", "--test-threads=1", "--nocapture"]);

  const customThreadsSplit = parseNativeTestArgs(["--", "--test-threads", "2"]);
  assert.deepEqual(customThreadsSplit.harnessArgs, ["--test-threads", "2"]);

  const noRun = parseNativeTestArgs(["--no-run", "--lib"]);
  assert.equal(noRun.noRun, true);
  assert.deepEqual(noRun.cargoTestArgs, [
    "test",
    "--manifest-path",
    "native/Cargo.toml",
    "--no-run",
    "--lib",
  ]);

  const doc = parseNativeTestArgs(["--doc"]);
  assert.equal(doc.noRun, false);
  assert.deepEqual(doc.cargoTestArgs, [
    "test",
    "--manifest-path",
    "native/Cargo.toml",
    "--doc",
    "--",
    "--test-threads=4",
  ]);
});

test("buildMacNativeTestEnv 与 resolveWindowsRuntimeCandidateDirs 按 profile 隔离查找 runtime-libs", () => {
  const env = buildMacNativeTestEnv(
    { DYLD_LIBRARY_PATH: "/custom/lib" },
    { repoRoot: "/tmp/example-repo", profile: "debug" },
  );
  const entries = env.DYLD_LIBRARY_PATH.split(":");
  assert.equal(entries[0], "/tmp/example-repo/native/target/debug/runtime-libs");
  assert.ok(entries.includes("/tmp/example-repo/native/target/debug"));
  assert.ok(!entries.includes("/tmp/example-repo/native/target/runtime-libs"));
  assert.equal(entries.at(-1), "/custom/lib");

  const fakeRepo = path.join(os.tmpdir(), "example-repo");
  const fakeTranscribe = path.join(fakeRepo, "transcribe-out");
  const winDirs = resolveWindowsRuntimeCandidateDirs({
    repoRoot: fakeRepo,
    nativeTargetRoot: path.join(fakeRepo, "native", "target"),
    profile: "release",
    transcribeRuntimeDir: fakeTranscribe,
  });
  assert.equal(winDirs[0], path.join(fakeRepo, "native/target/release/runtime-libs"));
  assert.equal(winDirs[1], fakeTranscribe);
  assert.equal(winDirs[2], path.join(fakeRepo, "native/target/release"));
  assert.equal(winDirs[3], path.join(fakeRepo, "src-tauri/target/runtime-libs"));
  assert.ok(!winDirs.includes(path.join(fakeRepo, "native/target/runtime-libs")));
});

test("双平台 sayit-mcp 构建规格禁用默认 custom-protocol 并清除 Tauri bundle 校验", () => {
  for (const buildSpec of [buildWindowsSayitMcpCargoSpec, buildMacSayitMcpCargoSpec]) {
    const spec = buildSpec({ PATH: "/usr/bin" });
    assert.ok(spec.args.includes("--no-default-features"));
    assert.ok(spec.args.includes("--release"));
    assert.ok(spec.args.includes("--locked"));
    assert.ok(spec.args.includes("sayit-mcp"));
    assert.deepEqual(JSON.parse(spec.env.TAURI_CONFIG), {
      bundle: { active: false, externalBin: [] },
    });
    assert.equal(spec.env.PATH, "/usr/bin");
  }
});

test("collectWindowsStagePlan 校验必需二进制与运行库并拒绝 sayit-sdk.exe", () => {
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "sayit-win-stage-"));
  try {
    createFakeWindowsFixtures(tmpRoot);
    const plan = collectWindowsStagePlan({ repoRoot: tmpRoot });
    const dests = plan.files.map((item) => item.destRel);
    assert.ok(dests.includes("SayIt.exe"));
    assert.ok(dests.includes("sayit-mcp.exe"));
    assert.ok(dests.includes("sayit-llm.exe"));
    assert.ok(dests.includes("context-probe.exe"));
    assert.ok(dests.includes("onnxruntime.dll"));
    assert.ok(dests.includes("onnxruntime_providers_shared.dll"));
    assert.ok(dests.includes("sherpa-onnx-c-api.dll"));
    assert.ok(dests.includes("sherpa-onnx-cxx-api.dll"));
    assert.ok(dests.includes("transcribe.dll"));
    assert.ok(dests.includes("ggml.dll"));
    assert.ok(dests.includes("resources/ocr/PP-OCRv6_tiny_det.mnn"));
    assert.ok(dests.includes("resources/licenses/GPL-3.0.txt"));
    assert.ok(!dests.some((name) => name.toLowerCase().includes("sayit-sdk")));

    // 显式注入 sayit-sdk.exe 时必须报错拒绝
    const fakeSdk = path.join(tmpRoot, "sayit-sdk.exe");
    touch(fakeSdk);
    assert.throws(
      () =>
        collectWindowsStagePlan({
          repoRoot: tmpRoot,
          extraEntries: [{ src: fakeSdk, destRel: "sayit-sdk.exe" }],
        }),
      /sayit-sdk\.exe/i,
    );

    // 缺少任一必需二进制或运行库时必须报错，且不得回退到 debug 或未隔离的 target/runtime-libs
    fs.rmSync(path.join(tmpRoot, "native/target/release/runtime-libs/transcribe.dll"));
    touch(path.join(tmpRoot, "native/target/runtime-libs/transcribe.dll"));
    touch(path.join(tmpRoot, "native/target/debug/runtime-libs/transcribe.dll"));
    assert.throws(() => collectWindowsStagePlan({ repoRoot: tmpRoot }), /transcribe\.dll/);

    // release/runtime-libs 应优先于 release 根目录中的同名 DLL
    touch(path.join(tmpRoot, "native/target/release/transcribe.dll"), "from-release-root");
    touch(path.join(tmpRoot, "native/target/release/runtime-libs/transcribe.dll"), "from-release-runtime-libs");
    const priorityPlan = collectWindowsStagePlan({ repoRoot: tmpRoot });
    const stagedTranscribe = priorityPlan.files.find((item) => item.destRel === "transcribe.dll");
    assert.equal(
      stagedTranscribe.src,
      path.resolve(tmpRoot, "native/target/release/runtime-libs/transcribe.dll"),
    );

    fs.rmSync(path.join(tmpRoot, "src-tauri/target/release/sayit-mcp.exe"));
    assert.throws(() => collectWindowsStagePlan({ repoRoot: tmpRoot }), /sayit-mcp\.exe/);
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
});

test("buildWindowsNsisScript 生成完整自包含安装脚本且不含 sayit-sdk.exe", () => {
  const stagedFiles = [
    "SayIt.exe",
    "sayit-mcp.exe",
    "sayit-llm.exe",
    "context-probe.exe",
    "onnxruntime.dll",
    "onnxruntime_providers_shared.dll",
    "sherpa-onnx-c-api.dll",
    "sherpa-onnx-cxx-api.dll",
    "transcribe.dll",
    "ggml.dll",
    "ggml-base.dll",
    "resources/ocr/PP-OCRv6_tiny_det.mnn",
  ];
  const script = buildWindowsNsisScript({
    version: "2.3.0-beta.1",
    stageDir: "C:\\Users\\example\\stage",
    outFile: "C:\\Users\\example\\out\\SayIt_2.3.0-beta.1_x64-setup.exe",
    iconPath: "C:\\Users\\example\\icon.ico",
    stagedFiles,
  });

  assert.equal(formatNsisFourPartVersion("2.3.0-beta.1"), "2.3.0.0");
  assert.ok(script.includes('!define INSTALLDIRNAME "say-it"'));
  assert.ok(script.includes('!define DEFAULT_INSTALL_DIR "$LOCALAPPDATA\\${INSTALLDIRNAME}"'));
  assert.ok(script.includes('InstallDir "${DEFAULT_INSTALL_DIR}"'));
  assert.ok(script.includes('!define MAINBINARYNAME "SayIt"'));
  assert.ok(script.includes('"/oname=SayIt.exe"'));
  assert.ok(script.includes('"/oname=sayit-mcp.exe"'));
  assert.ok(script.includes('"/oname=sayit-llm.exe"'));
  assert.ok(script.includes('"/oname=context-probe.exe"'));
  assert.ok(script.includes('VIProductVersion "${VERSIONWITHBUILD}"'));
  assert.ok(script.includes('!define VERSIONWITHBUILD "2.3.0.0"'));
  assert.ok(script.includes('Software\\Classes\\.sayit'));
  assert.ok(script.includes("SHChangeNotify"));
  assert.ok(script.includes('WriteUninstaller "$INSTDIR\\uninstall.exe"'));
  assert.ok(script.includes("Section Uninstall"));
  assert.ok(script.includes("--ime-unregister"));
  assert.ok(script.includes("target\\release\\"));
  // 安装打包指令绝不包含已淘汰的旧版文件，但覆盖安装清理段需显式删除旧版遗留文件。
  assert.ok(!script.toLowerCase().includes('"/oname=sayit-sdk.exe"'));
  assert.ok(!script.toLowerCase().includes('"/oname=webview2loader.dll"'));
  assert.ok(!script.toLowerCase().includes('"/oname=say-it.exe"'));
  assert.ok(script.includes('Delete "$INSTDIR\\sayit-sdk.exe"'));
  assert.ok(script.includes('Delete "$INSTDIR\\WebView2Loader.dll"'));
  assert.ok(script.includes('Delete "$INSTDIR\\say-it.exe"'));

  // 进程树与辅助进程强制清理（含旧版 say-it.exe 与 sayit-sdk.exe），且杀不掉时静默失败退出、交互提示重试
  assert.ok(script.includes('taskkill /F /T /IM "${MAINBINARYNAME}.exe"'));
  assert.ok(script.includes('taskkill /F /T /IM "say-it.exe"'));
  assert.ok(script.includes('taskkill /F /T /IM "sayit-sdk.exe"'));
  assert.ok(script.includes('taskkill /F /T /IM "sayit-llm.exe"'));
  assert.ok(script.includes('taskkill /F /T /IM "context-probe.exe"'));
  assert.ok(script.includes('taskkill /F /T /IM "sayit-mcp.exe"'));
  assert.ok(script.includes("!insertmacro ENSURE_APP_CLOSED install"));
  assert.ok(script.includes("!insertmacro ENSURE_APP_CLOSED uninstall"));
  assert.ok(script.includes('!insertmacro CHECK_IMAGE_RUNNING "${MAINBINARYNAME}.exe" $R9'));
  assert.ok(script.includes('!insertmacro CHECK_IMAGE_RUNNING "say-it.exe" $R9'));
  assert.ok(
    script.includes(
      '${If} $R9 == "1"\r\n    ${If} ${Silent}\r\n      SetErrorLevel 1\r\n      Abort\r\n    ${EndIf}\r\n    MessageBox MB_ICONEXCLAMATION|MB_RETRYCANCEL "$(DESC_APP_STILL_RUNNING)" /SD IDCANCEL IDRETRY ensure_closed_retry_${tag}\r\n    SetErrorLevel 1\r\n    Abort\r\n  ${EndIf}',
    ),
  );
  assert.ok(script.includes("如果 AI 工具正在使用说吧的 MCP 服务，请一并退出"));
  assert.ok(script.includes("SayIt MCP service"));

  // 卸载确认页「删除应用数据」复选框（默认不勾选），/UPDATE 与静默模式绝不删除，且安全避开联接点/符号链接
  assert.ok(script.includes('!include "nsDialogs.nsh"'));
  assert.ok(script.includes("Var DeleteAppDataCheckbox"));
  assert.ok(script.includes("Var DeleteAppDataCheckboxState"));
  assert.ok(script.includes("!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow"));
  assert.ok(script.includes("!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave"));
  assert.ok(script.includes("StrCpy $DeleteAppDataCheckboxState 0"));
  assert.ok(script.includes('LangString DESC_DELETE_APP_DATA ${LANG_SIMPCHINESE} "删除应用数据"'));
  assert.ok(script.includes('LangString DESC_DELETE_APP_DATA ${LANG_ENGLISH} "Delete app data"'));
  assert.ok(
    script.includes(
      '${If} $DeleteAppDataCheckboxState = 1\r\n  ${AndIf} $UpdateMode <> 1\r\n  ${AndIf} $PassiveMode <> 1\r\n  ${AndIfNot} ${Silent}\r\n  ${AndIf} "${BUNDLEID}" != ""\r\n    SetShellVarContext current\r\n    Push "$APPDATA\\${BUNDLEID}"\r\n    Call un.SafeRemoveDir\r\n    Push "$LOCALAPPDATA\\${BUNDLEID}"\r\n    Call un.SafeRemoveDir\r\n  ${EndIf}',
    ),
  );
  assert.ok(script.includes("Function un.SafeRemoveDir"));
  assert.ok(script.includes("IntOp $R4 $R3 & 0x0400"));
  assert.ok(script.includes("kernel32::RemoveDirectoryW(w R5)"));
  assert.ok(script.includes("kernel32::DeleteFileW(w R5)"));
  assert.ok(!/RMDir\s+\/r/i.test(script), "卸载脚本绝不可使用会跟随联接点的 RMDir /r");

  // 保留 /D= 显式目录，且仅在 UninstallString 非空时跳过目录选择页
  assert.ok(script.includes('${If} $INSTDIR == "${DEFAULT_INSTALL_DIR}"'));
  assert.ok(script.includes('ReadRegStr $5 HKCU "${UNINSTKEY}" "UninstallString"'));
  assert.ok(
    script.includes(
      'ReadRegStr $5 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\说吧！" "UninstallString"',
    ),
  );
  assert.ok(script.includes("StrCpy $UpgradeInPlace 1"));
  assert.doesNotMatch(
    script,
    /StrCpy \$INSTDIR \$4\r?\n\s*StrCpy \$UpgradeInPlace 1/,
  );

  // 迁移「SayIt」与全角「说吧！」自启项到统一名称 "${PRODUCTNAME}"（「说吧!」，含 StartupApproved）：
  // 先安全读取/写入 StartupApproved，再写并回读确认新 Run 项，最后才删旧项；卸载时三者全清
  assert.ok(
    script.includes(
      'ReadRegStr $R0 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${PRODUCTNAME}"',
    ),
  );
  assert.ok(
    script.includes(
      'ReadRegStr $R1 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${MAINBINARYNAME}"',
    ),
  );
  assert.ok(
    script.includes(
      'ReadRegStr $R1 HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "说吧！"',
    ),
  );
  assert.ok(script.includes("StartupApproved\\Run"));
  assert.ok(
    script.includes(
      'advapi32::RegSetKeyValueW(p 0x80000001, w "${STARTUP_APPROVED_KEY}", w "${PRODUCTNAME}", i 3, p r1, i r2)',
    ),
  );
  assert.ok(script.includes("${ElseIf} $4 = 2\r\n    ${OrIf} $4 = 3"));
  assert.ok(script.includes("Call MigrateStartupApproved\r\n    Pop $R7\r\n    ${If} $R7 == \"1\""));
  const installIdx = script.indexOf("Section Install");
  const uninstallIdx = script.indexOf("Section Uninstall");
  const installScript = script.slice(installIdx, uninstallIdx);
  const writeNewRunIdx = installScript.indexOf(
    'WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${PRODUCTNAME}" "$\\"$INSTDIR\\${MAINBINARYNAME}.exe$\\" --autostarted"',
  );
  const deleteMainRunIdx = installScript.indexOf(
    'DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${MAINBINARYNAME}"',
  );
  const deleteFullwidthRunIdx = installScript.indexOf(
    'DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "说吧！"',
  );
  assert.ok(writeNewRunIdx > 0 && deleteMainRunIdx > writeNewRunIdx && deleteFullwidthRunIdx > writeNewRunIdx);
  assert.ok(
    installScript.includes(
      '${If} $R6 == "1"\r\n    DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${MAINBINARYNAME}"',
    ),
  );
  const uninstallScript = script.slice(uninstallIdx);
  for (const name of ["说吧！", "${PRODUCTNAME}", "${MAINBINARYNAME}"]) {
    assert.ok(
      uninstallScript.includes(
        `DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${name}"`,
      ),
    );
    assert.ok(
      uninstallScript.includes(
        `DeleteRegValue HKCU "\${STARTUP_APPROVED_KEY}" "${name}"`,
      ),
    );
  }

  // 删除旧全角快捷方式时就地补建新版快捷方式，避免 /UPDATE 丢失入口
  assert.ok(
    script.includes(
      'Delete "$DESKTOP\\说吧！.lnk"\r\n    ${IfNot} ${FileExists} "$DESKTOP\\${PRODUCTNAME}.lnk"\r\n      CreateShortcut "$DESKTOP\\${PRODUCTNAME}.lnk"',
    ),
  );
  assert.ok(
    script.includes(
      'Delete "$SMPROGRAMS\\说吧！.lnk"\r\n    ${IfNot} ${FileExists} "$SMPROGRAMS\\${PRODUCTNAME}.lnk"\r\n      CreateShortcut "$SMPROGRAMS\\${PRODUCTNAME}.lnk"',
    ),
  );

  // 卸载注册表视图恢复使用 default，而非回切到 64 位的 lastused
  assert.ok(script.includes("SetRegView default"));
  assert.ok(!script.includes("SetRegView lastused"));

  // 扫描 HKLM（64/32 视图）检测旧版 WiX MSI 并在覆盖安装前静默卸载
  assert.ok(script.includes('!include "StrFunc.nsh"'));
  assert.ok(script.includes("${StrCase}"));
  assert.ok(script.includes("${StrLoc}"));
  assert.ok(script.includes("Function DetectWixInstallation"));
  assert.ok(script.includes("Call DetectWixInstallation"));
  assert.ok(script.includes('EnumRegKey $1 HKLM "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall" $0'));
  assert.ok(script.includes('${StrLoc} $R4 $R3 "msiexec" ">"'));
  assert.ok(
    script.includes(
      'ExecShellWait "runas" "msiexec.exe" "/x $WixProductCode /qn /norestart" SW_HIDE',
    ),
  );
  const wixUninstallIdx = script.indexOf("Call UninstallWixVersion");
  const removePrevIdx = script.indexOf("Call RemovePreviousFiles");
  assert.ok(wixUninstallIdx > 0 && removePrevIdx > wixUninstallIdx);

  // 通过标准 NSIS 内置 COM 头文件为桌面与开始菜单快捷方式写入 AppUserModelId（不依赖第三方插件）
  assert.ok(script.includes('!define BUNDLEID "com.henjicc.sayit"'));
  assert.ok(script.includes('!include "Win\\COM.nsh"'));
  assert.ok(script.includes('!include "Win\\Propkey.nsh"'));
  assert.ok(script.includes("${PKEY_AppUserModel_ID}"));
  assert.ok(script.includes('Oleaut32::SysAllocString(w "${BUNDLEID}")'));
  assert.ok(script.includes('!insertmacro SetLnkAppUserModelId "$DESKTOP\\${PRODUCTNAME}.lnk"'));
  assert.ok(script.includes('!insertmacro SetLnkAppUserModelId "$SMPROGRAMS\\${PRODUCTNAME}.lnk"'));
  assert.ok(!script.includes("nsis_tauri_utils::"));

  // /UPDATE 在线更新不默认勾选也不擅自重建用户已删除的桌面快捷方式，仅在首次安装或原本存在时创建/刷新
  assert.ok(script.includes("Var HadDesktopShortcut"));
  assert.ok(script.includes('!define MUI_PAGE_CUSTOMFUNCTION_SHOW ShowFinishPage'));
  assert.ok(
    script.includes(
      '${If} ${FileExists} "$DESKTOP\\${PRODUCTNAME}.lnk"\r\n  ${OrIf} ${FileExists} "$DESKTOP\\说吧！.lnk"\r\n    StrCpy $HadDesktopShortcut 1',
    ),
  );
  assert.ok(
    script.includes(
      "${ElseIf} $HadDesktopShortcut <> 1\r\n      ${If} $UpdateMode = 1\r\n      ${OrIf} $UpgradeInPlace = 1\r\n        SendMessage $mui.FinishPage.ShowReadme ${BM_SETCHECK} ${BST_UNCHECKED} 0",
    ),
  );
  assert.ok(
    script.includes(
      "${If} $UpdateMode = 1\r\n  ${AndIf} $HadDesktopShortcut <> 1\r\n    Return",
    ),
  );
  assert.ok(
    script.includes(
      "${If} $HadDesktopShortcut = 1\r\n      Call WriteDesktopShortcut",
    ),
  );
  assert.ok(
    script.includes(
      "${OrIf} $WixMode = 1\r\n    ${OrIf} ${FileExists} \"$SMPROGRAMS\\${PRODUCTNAME}.lnk\"\r\n      Call WriteStartMenuShortcut",
    ),
  );

  assert.throws(
    () =>
      validateWindowsStageEntries([
        ...stagedFiles,
        "sayit-sdk.exe",
      ]),
    /sayit-sdk\.exe/i,
  );
});

test("parseWindowsPackageArgs 解析打包参数并拦截未知参数", () => {
  const parsed = parseWindowsPackageArgs([
    "--stage-only",
    "--skip-build",
    "--output-dir",
    "out/nsis",
    "--stage-dir=out/stage",
  ]);
  assert.deepEqual(parsed, {
    stageOnly: true,
    skipBuild: true,
    outputDir: "out/nsis",
    stageDir: "out/stage",
  });
  assert.throws(() => parseWindowsPackageArgs(["--unknown"]), /未知参数/);
});

test("buildMacInfoPlist 输出完整正式元数据、权限说明与 .sayit UTI", () => {
  const usage = extractPlistUsageDescriptions(`
    <plist><dict>
      <key>NSMicrophoneUsageDescription</key>
      <string>自定义麦克风说明</string>
    </dict></plist>
  `);
  assert.equal(usage.NSMicrophoneUsageDescription, "自定义麦克风说明");
  assert.ok(usage.NSScreenCaptureUsageDescription.includes("说吧!"));

  const plist = buildMacInfoPlist({
    version: "2.3.0",
    usageDescriptions: usage,
  });
  assert.ok(plist.includes("<key>CFBundleIdentifier</key>\n  <string>com.henjicc.sayit</string>"));
  assert.ok(plist.includes("<key>CFBundleName</key>\n  <string>SayIt</string>"));
  assert.ok(plist.includes("<key>CFBundleDisplayName</key>\n  <string>说吧!</string>"));
  assert.ok(plist.includes("<key>CFBundleExecutable</key>\n  <string>SayIt</string>"));
  assert.ok(plist.includes("<key>CFBundleShortVersionString</key>\n  <string>2.3.0</string>"));
  assert.ok(plist.includes("<key>LSMinimumSystemVersion</key>\n  <string>15.5</string>"));
  assert.ok(plist.includes("<key>NSMicrophoneUsageDescription</key>"));
  assert.ok(plist.includes("<key>NSSpeechRecognitionUsageDescription</key>"));
  assert.ok(plist.includes("<key>NSScreenCaptureUsageDescription</key>"));
  assert.ok(plist.includes("<key>CFBundleDocumentTypes</key>"));
  assert.ok(plist.includes("<key>UTExportedTypeDeclarations</key>"));
  assert.ok(plist.includes("<string>com.henjicc.sayit.sayit</string>"));
  assert.ok(plist.includes("<string>application/x-sayit-package</string>"));
});

test("collectMacStagePlan 校验全部二进制与 Frameworks dylib 并拒绝 sayit-sdk", () => {
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "sayit-mac-stage-"));
  try {
    createFakeMacFixtures(tmpRoot);
    const plan = collectMacStagePlan({ repoRoot: tmpRoot });
    const dests = plan.files.map((item) => item.destRel);
    assert.ok(dests.includes("Contents/MacOS/SayIt"));
    assert.ok(dests.includes("Contents/MacOS/sayit-mcp"));
    assert.ok(dests.includes("Contents/MacOS/sayit-llm"));
    assert.ok(dests.includes("Contents/MacOS/sayit-apple-speech"));
    assert.ok(dests.includes("Contents/Frameworks/libsherpa-onnx-c-api.dylib"));
    assert.ok(dests.includes("Contents/Frameworks/libonnxruntime.dylib"));
    assert.ok(dests.includes("Contents/Resources/icon.icns"));
    assert.ok(dests.includes("Contents/Resources/resources/licenses/GPL-3.0.txt"));
    assert.ok(!dests.some((name) => name.toLowerCase().includes("sayit-sdk")));

    const fakeSdk = path.join(tmpRoot, "sayit-sdk");
    touch(fakeSdk);
    assert.throws(
      () =>
        collectMacStagePlan({
          repoRoot: tmpRoot,
          extraEntries: [{ src: fakeSdk, destRel: "Contents/MacOS/sayit-sdk", executable: true }],
        }),
      /sayit-sdk/i,
    );

    assert.throws(
      () => validateMacStageEntries(["Contents/MacOS/SayIt", "Contents/MacOS/sayit-sdk"]),
      /sayit-sdk/i,
    );

    // 仅从 release profile 隔离目录读取 dylib，不回退到未隔离 target/runtime-libs 或 debug 目录
    fs.rmSync(path.join(tmpRoot, "native/target/release/runtime-libs/libonnxruntime.dylib"));
    touch(path.join(tmpRoot, "native/target/runtime-libs/libonnxruntime.dylib"));
    touch(path.join(tmpRoot, "native/target/debug/runtime-libs/libonnxruntime.dylib"));
    assert.throws(() => collectMacStagePlan({ repoRoot: tmpRoot }), /libonnxruntime\.dylib/);

    touch(path.join(tmpRoot, "native/target/release/libonnxruntime.dylib"), "from-release-root");
    touch(
      path.join(tmpRoot, "native/target/release/runtime-libs/libonnxruntime.dylib"),
      "from-release-runtime-libs",
    );
    const priorityPlan = collectMacStagePlan({ repoRoot: tmpRoot });
    const stagedOrt = priorityPlan.files.find(
      (item) => item.destRel === "Contents/Frameworks/libonnxruntime.dylib",
    );
    assert.equal(
      stagedOrt.src,
      path.resolve(tmpRoot, "native/target/release/runtime-libs/libonnxruntime.dylib"),
    );

    fs.rmSync(path.join(tmpRoot, "src-tauri/binaries/sayit-apple-speech-aarch64-apple-darwin"));
    assert.throws(() => collectMacStagePlan({ repoRoot: tmpRoot }), /sayit-apple-speech/);
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
});

test("parseMacPackageArgs 解析打包参数并拦截未知参数", () => {
  const parsed = parseMacPackageArgs([
    "--stage-only",
    "--skip-build",
    "--require-actool",
    "--output-dir",
    "out/dmg",
    "--app-dir=out/macos",
  ]);
  assert.deepEqual(parsed, {
    stageOnly: true,
    skipBuild: true,
    requireActool: true,
    devSign: false,
    adHoc: false,
    outputDir: "out/dmg",
    appDir: "out/macos",
  });
  assert.equal(parseMacPackageArgs(["--dev-sign"]).devSign, true);
  assert.equal(parseMacPackageArgs(["--ad-hoc"]).adHoc, true);
  assert.throws(() => parseMacPackageArgs(["--unknown"]), /未知参数/);
});

test("resolveMacSigningMode 按 P12 > 本机开发证书 > CI ad-hoc 路由并拦截冲突或半配置", () => {
  const emptyEnv = {};
  const p12Env = {
    SAYIT_MAC_SIGNING_P12_BASE64: "ZmFrZQ==",
    SAYIT_MAC_SIGNING_P12_PASSWORD: "secret",
  };
  assert.equal(resolveMacSigningMode({ ci: false, env: emptyEnv }), "dev");
  assert.equal(resolveMacSigningMode({ ci: true, env: emptyEnv }), "adhoc");
  assert.equal(resolveMacSigningMode({ ci: true, env: p12Env }), "p12");
  assert.equal(resolveMacSigningMode({ ci: false, env: p12Env }), "p12");
  assert.equal(resolveMacSigningMode({ devSign: true, ci: false, env: p12Env }), "dev");
  assert.equal(resolveMacSigningMode({ adHoc: true, ci: false, env: p12Env }), "adhoc");
  assert.throws(
    () => resolveMacSigningMode({ devSign: true, adHoc: true, ci: false, env: emptyEnv }),
    /不能同时使用/,
  );
  assert.throws(
    () => resolveMacSigningMode({ devSign: true, ci: true, env: emptyEnv }),
    /CI 构建禁止使用 --dev-sign/,
  );
  assert.throws(
    () => resolveMacSigningMode({ ci: true, env: { SAYIT_MAC_SIGNING_P12_BASE64: "ZmFrZQ==" } }),
    /禁止半配置静默回退/,
  );
});

test("parseMachORpaths 与 isAllowedMachORpath 保留包内与系统 rpath 并识别构建机泄露路径", () => {
  const sample = [
    "Load command 20",
    "          cmd LC_RPATH",
    "      cmdsize 48",
    "         path @executable_path/../Frameworks (offset 12)",
    "Load command 21",
    "          cmd LC_RPATH",
    "      cmdsize 32",
    "         path @loader_path (offset 12)",
    "Load command 22",
    "          cmd LC_RPATH",
    "      cmdsize 32",
    "         path /usr/lib/swift (offset 12)",
    "Load command 23",
    "          cmd LC_RPATH",
    "      cmdsize 88",
    "         path /Users/example/work/say-it/native/target/release/build/sherpa-onnx-sys-123/out/lib (offset 12)",
    "Load command 24",
    "          cmd LC_RPATH",
    "      cmdsize 48",
    "         path /Users/example/My Build/opt/lib (offset 12)",
    "Load command 25",
    "          cmd LC_LOAD_DYLIB",
    "      cmdsize 56",
    "         name /usr/lib/libSystem.B.dylib (offset 24)",
  ].join("\n");

  const rpaths = parseMachORpaths(sample);
  assert.deepEqual(rpaths, [
    "@executable_path/../Frameworks",
    "@loader_path",
    "/usr/lib/swift",
    "/Users/example/work/say-it/native/target/release/build/sherpa-onnx-sys-123/out/lib",
    "/Users/example/My Build/opt/lib",
  ]);
  assert.deepEqual(
    rpaths.filter((entry) => !isAllowedMachORpath(entry)),
    [
      "/Users/example/work/say-it/native/target/release/build/sherpa-onnx-sys-123/out/lib",
      "/Users/example/My Build/opt/lib",
    ],
  );
  assert.equal(isAllowedMachORpath("@loader_path/../Frameworks"), true);
  assert.equal(isAllowedMachORpath("/System/Library/Frameworks"), true);
  assert.equal(isAllowedMachORpath("/opt/homebrew/lib"), false);

  // 重复出现的构建机 LC_RPATH 必须保留全部出现次数，供 install_name_tool -delete_rpath 逐条删除
  const duplicateSample = [
    "Load command 20",
    "          cmd LC_RPATH",
    "      cmdsize 48",
    "         path @executable_path/../Frameworks (offset 12)",
    "Load command 21",
    "          cmd LC_RPATH",
    "      cmdsize 88",
    "         path /Users/example/work/say-it/native/target/release/deps (offset 12)",
    "Load command 22",
    "          cmd LC_RPATH",
    "      cmdsize 88",
    "         path /Users/example/work/say-it/native/target/release/deps (offset 12)",
    "Load command 23",
    "          cmd LC_RPATH",
    "      cmdsize 48",
    "         path @executable_path/../Frameworks (offset 12)",
  ].join("\n");
  const dupRpaths = parseMachORpaths(duplicateSample);
  assert.deepEqual(dupRpaths, [
    "@executable_path/../Frameworks",
    "/Users/example/work/say-it/native/target/release/deps",
    "/Users/example/work/say-it/native/target/release/deps",
    "@executable_path/../Frameworks",
  ]);
  assert.deepEqual(
    dupRpaths.filter((entry) => !isAllowedMachORpath(entry)),
    [
      "/Users/example/work/say-it/native/target/release/deps",
      "/Users/example/work/say-it/native/target/release/deps",
    ],
  );
});

test("build-llm-engine 使用 --locked 锁定依赖构建", () => {
  assert.ok(LLM_ENGINE_BUILD_ARGS.includes("--release"));
  assert.ok(LLM_ENGINE_BUILD_ARGS.includes("--locked"));
  assert.ok(LLM_ENGINE_BUILD_ARGS.includes("sayit-llm-engine"));
});

test("validate-macos-bundle 默认优先探测 native 产物、支持 --native 并拦截缺失 nsh/app.json 或 sayit-mcp", () => {
  assert.deepEqual(parseValidateMacBundleArgs([]), { native: false, targetPath: null });
  assert.deepEqual(parseValidateMacBundleArgs(["--native", "foo.dmg"]), {
    native: true,
    targetPath: "foo.dmg",
  });
  assert.throws(() => parseValidateMacBundleArgs(["--unknown"]), /未知参数/);
  assert.throws(() => parseValidateMacBundleArgs(["a.dmg", "b.dmg"]), /多余的路径参数/);

  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "sayit-validate-mac-"));
  try {
    const nativeApp = path.join(tmpRoot, "native/target/release/bundle/macos/说吧!.app");
    const nativeDmg = path.join(tmpRoot, "native/target/release/bundle/dmg/SayIt_2.3.0_arm64.dmg");
    const tauriApp = path.join(tmpRoot, "src-tauri/target/release/bundle/macos/说吧!.app");
    const tauriDmg = path.join(tmpRoot, "src-tauri/target/release/bundle/dmg/SayIt_2.3.0_arm64.dmg");

    // 全部不存在时指向 native 默认路径
    assert.equal(
      resolveDefaultBundleTarget({ repoRoot: tmpRoot, productName: "说吧!" }),
      path.resolve(nativeApp),
    );
    // 仅有 src-tauri dmg 时回退 src-tauri
    touch(tauriDmg);
    assert.equal(
      resolveDefaultBundleTarget({ repoRoot: tmpRoot, productName: "说吧!" }),
      path.resolve(tauriDmg),
    );
    // 存在 src-tauri .app 时优先于 src-tauri dmg
    fs.mkdirSync(tauriApp, { recursive: true });
    assert.equal(
      resolveDefaultBundleTarget({ repoRoot: tmpRoot, productName: "说吧!" }),
      path.resolve(tauriApp),
    );
    // 存在 native dmg 时优先于 src-tauri .app
    touch(nativeDmg);
    assert.equal(
      resolveDefaultBundleTarget({ repoRoot: tmpRoot, productName: "说吧!" }),
      path.resolve(nativeDmg),
    );
    // 存在 native .app 时优先级最高
    fs.mkdirSync(nativeApp, { recursive: true });
    assert.equal(
      resolveDefaultBundleTarget({ repoRoot: tmpRoot, productName: "说吧!" }),
      path.resolve(nativeApp),
    );

    assert.equal(isUnderNativeTarget(nativeApp, tmpRoot), true);
    assert.equal(isUnderNativeTarget(nativeDmg, tmpRoot), true);
    assert.equal(isUnderNativeTarget(tauriApp, tmpRoot), false);
    assert.equal(
      shouldValidateAsNative({ targetPath: tauriApp, appPath: tauriApp, repoRoot: tmpRoot }),
      false,
    );
    assert.equal(
      shouldValidateAsNative({
        targetPath: tauriApp,
        appPath: tauriApp,
        forceNative: true,
        repoRoot: tmpRoot,
      }),
      true,
    );
    assert.equal(
      shouldValidateAsNative({ targetPath: nativeDmg, appPath: tauriApp, repoRoot: tmpRoot }),
      true,
    );

    // 校验原生专属防退化约束
    const nshJson = path.join(nativeApp, "Contents/Resources/nsh/app.json");
    const mcpBin = path.join(nativeApp, "Contents/MacOS/sayit-mcp");
    const sdkBin = path.join(nativeApp, "Contents/MacOS/sayit-sdk");

    assert.throws(() => validateNativeBundleRequirements(nativeApp), /nsh\/app\.json/);

    touch(nshJson, JSON.stringify({ id: "com.longbridge.nsh.host", name: "说吧!" }));
    assert.throws(() => validateNativeBundleRequirements(nativeApp), /com\.henjicc\.sayit/);

    touch(nshJson, JSON.stringify({ id: "com.henjicc.sayit", name: "   " }));
    assert.throws(() => validateNativeBundleRequirements(nativeApp), /name/);

    touch(nshJson, JSON.stringify({ id: "com.henjicc.sayit", name: "说吧!" }));
    assert.throws(() => validateNativeBundleRequirements(nativeApp), /sayit-mcp/);

    touch(mcpBin, "#!/bin/sh\n");
    if (process.platform !== "win32") {
      fs.chmodSync(mcpBin, 0o644);
      assert.throws(() => validateNativeBundleRequirements(nativeApp), /可执行权限/);
      fs.chmodSync(mcpBin, 0o755);
    }

    // 齐全时通过
    validateNativeBundleRequirements(nativeApp);

    // 含废弃 sayit-sdk 时必须拒绝
    touch(sdkBin, "legacy");
    assert.throws(() => validateNativeBundleRequirements(nativeApp), /sayit-sdk/);
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
});
