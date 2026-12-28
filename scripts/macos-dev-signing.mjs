import { randomBytes } from "node:crypto";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const DEV_SIGNING_IDENTITY = "SayIt Development";
export const RELEASE_SIGNING_IDENTITY = "SayIt Release";
export const DEV_BUNDLE_IDENTIFIER = "com.henjicc.sayit.dev";
export const APP_BUNDLE_IDENTIFIER = "com.henjicc.sayit";
export const MAC_SIGNING_P12_BASE64_ENV = "SAYIT_MAC_SIGNING_P12_BASE64";
export const MAC_SIGNING_P12_PASSWORD_ENV = "SAYIT_MAC_SIGNING_P12_PASSWORD";
const LEGACY_KEYCHAIN_PASSWORD = "sayit-dev";
const KEYCHAIN_PASSWORD_FILENAME = "keychain-password";

const scriptDir = dirname(fileURLToPath(import.meta.url));
const defaultRepoRoot = resolve(scriptDir, "..");

function runTool(command, args, label) {
  const result = spawnSync(command, args, { encoding: "utf8" });
  if (result.error) {
    throw new Error(`${label}失败：${result.error.message}`);
  }
  if (result.status !== 0) {
    const detail = `${result.stderr || ""}\n${result.stdout || ""}`.trim();
    throw new Error(`${label}失败（退出码 ${result.status}）${detail ? `：\n${detail}` : ""}`);
  }
  return result.stdout || "";
}

export function resolveSigningDir(options = {}) {
  const configured = options.signingDir ?? process.env.SAYIT_DEV_SIGNING_DIR;
  if (configured && configured.trim()) {
    return resolve(configured.trim());
  }
  return join(homedir(), ".config", "sayit-dev-signing");
}

function legacyKeychainPath(repoRoot) {
  return resolve(repoRoot, ".local-data/dev-signing/dev-signing.keychain-db");
}

function readCertificateFingerprint(keychain, identity) {
  const output = runTool(
    "/usr/bin/security",
    ["find-certificate", "-a", "-c", identity, "-Z", keychain],
    "读取本地开发签名证书指纹",
  );
  const match = output.match(/SHA-1 hash:\s*([0-9A-Fa-f]{40})/);
  if (!match) {
    throw new Error(`开发签名钥匙串缺少证书 ${identity}：${keychain}`);
  }
  return match[1].toLowerCase();
}

function readSingleCertificateFingerprint(keychain) {
  const output = runTool(
    "/usr/bin/security",
    ["find-certificate", "-a", "-Z", keychain],
    "读取自签名证书指纹",
  );
  const hashes = Array.from(output.matchAll(/SHA-1 hash:\s*([0-9A-Fa-f]{40})/g)).map((m) =>
    m[1].toLowerCase(),
  );
  if (hashes.length !== 1) {
    throw new Error(`自签名 .p12 必须恰好包含 1 张代码签名证书，实际找到 ${hashes.length} 张`);
  }
  return hashes[0];
}

/** 读取环境变量中的固定自签名 .p12 凭据；仅配置一半时直接报错，防止静默退回 ad-hoc。 */
export function readSigningP12Env(env = process.env) {
  const p12Base64 = String(env?.[MAC_SIGNING_P12_BASE64_ENV] ?? "").trim();
  const p12Password = String(env?.[MAC_SIGNING_P12_PASSWORD_ENV] ?? "").trim();
  if (!p12Base64 && !p12Password) {
    return null;
  }
  if (!p12Base64 || !p12Password) {
    throw new Error(
      `请同时配置 ${MAC_SIGNING_P12_BASE64_ENV} 与 ${MAC_SIGNING_P12_PASSWORD_ENV}，禁止半配置静默回退 ad-hoc 签名。`,
    );
  }
  return { p12Base64, p12Password };
}

/** 生成用于跨版本保留 macOS TCC 权限的免费长期自签名代码签名证书（PKCS#12）。 */
export function generateSelfSignedP12({
  commonName = RELEASE_SIGNING_IDENTITY,
  days = 7300,
  password = null,
} = {}) {
  if (process.platform !== "darwin") {
    throw new Error("生成 macOS 自签名证书仅支持在 macOS 上运行");
  }
  const normalizedName = String(commonName ?? "").trim();
  if (!normalizedName) {
    throw new Error("自签名证书缺少名称（commonName）");
  }
  const resolvedPassword =
    password && String(password).trim()
      ? String(password).trim()
      : randomBytes(24).toString("base64url");
  const work = mkdtempSync(join(tmpdir(), "sayit-p12-gen-"));
  try {
    chmodSync(work, 0o700);
    const configPath = join(work, "cert.cnf");
    const keyPath = join(work, "key.pem");
    const certPath = join(work, "cert.pem");
    const p12Path = join(work, "identity.p12");
    const passFilePath = join(work, "p12.pass");
    writeFileSync(passFilePath, `${resolvedPassword}\n`, { mode: 0o600 });
    writeFileSync(
      configPath,
      [
        "[req]",
        "distinguished_name = dn",
        "x509_extensions = ext",
        "prompt = no",
        "[dn]",
        `CN = ${normalizedName}`,
        "[ext]",
        "basicConstraints = critical,CA:false",
        "keyUsage = critical,digitalSignature",
        "extendedKeyUsage = critical,codeSigning",
        "",
      ].join("\n"),
    );
    runTool(
      "/usr/bin/openssl",
      [
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-days",
        String(days),
        "-config",
        configPath,
        "-keyout",
        keyPath,
        "-out",
        certPath,
      ],
      "生成免费自签名代码签名证书",
    );
    runTool(
      "/usr/bin/openssl",
      [
        "pkcs12",
        "-export",
        "-inkey",
        keyPath,
        "-in",
        certPath,
        "-out",
        p12Path,
        "-passout",
        `file:${passFilePath}`,
      ],
      "导出自签名 PKCS#12 证书包",
    );
    const fpOut = runTool(
      "/usr/bin/openssl",
      ["x509", "-in", certPath, "-noout", "-fingerprint", "-sha1"],
      "读取自签名证书 SHA-1 指纹",
    );
    const fpMatch = fpOut.match(/=([0-9A-Fa-f:]{59})/);
    if (!fpMatch) {
      throw new Error(`无法解析证书 SHA-1 指纹：${fpOut.trim()}`);
    }
    const fingerprint = fpMatch[1].replace(/:/g, "").toLowerCase();
    const p12Buffer = readFileSync(p12Path);
    return {
      commonName: normalizedName,
      fingerprint,
      password: resolvedPassword,
      p12Buffer,
      p12Base64: p12Buffer.toString("base64"),
    };
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

function loadOrCreateKeychainPassword(dir, keychainExists) {
  const passwordFile = join(dir, KEYCHAIN_PASSWORD_FILENAME);
  if (existsSync(passwordFile)) {
    const stored = readFileSync(passwordFile, "utf8").trim();
    if (stored) return stored;
  }
  if (keychainExists) {
    // 兼容已存在的旧版开发钥匙串，避免迁移期破坏既有签名指纹与 TCC 授权。
    return LEGACY_KEYCHAIN_PASSWORD;
  }
  const generated = randomBytes(24).toString("base64url");
  writeFileSync(passwordFile, `${generated}\n`, { mode: 0o600 });
  try {
    chmodSync(passwordFile, 0o600);
  } catch {
    // 忽略非 POSIX 文件系统权限错误
  }
  return generated;
}

export function ensureDevSigningIdentity(options = {}) {
  if (process.platform !== "darwin") {
    throw new Error("本地开发签名仅支持 macOS");
  }
  const repoRoot = resolve(options.repoRoot || defaultRepoRoot);
  const dir = resolveSigningDir(options);
  const keychain = join(dir, "dev-signing.keychain-db");
  const identity = DEV_SIGNING_IDENTITY;
  let migrated = false;
  let created = false;

  mkdirSync(dir, { recursive: true, mode: 0o700 });
  try {
    chmodSync(dir, 0o700);
  } catch {
    // 忽略非 POSIX 文件系统权限错误
  }
  const legacy = legacyKeychainPath(repoRoot);
  if (!existsSync(keychain) && existsSync(legacy)) {
    const legacyPassword = join(dirname(legacy), KEYCHAIN_PASSWORD_FILENAME);
    const passwordFile = join(dir, KEYCHAIN_PASSWORD_FILENAME);
    if (existsSync(legacyPassword)) {
      copyFileSync(legacyPassword, passwordFile);
      try {
        chmodSync(passwordFile, 0o600);
      } catch {
        // 忽略非 POSIX 文件系统权限错误
      }
    } else {
      rmSync(passwordFile, { force: true });
    }
    copyFileSync(legacy, keychain);
    migrated = true;
    console.error(`dev-signing: 已将本地开发签名钥匙串迁移到 ${keychain}（保留原证书指纹）。`);
  }
  const password = loadOrCreateKeychainPassword(dir, existsSync(keychain));
  if (!existsSync(keychain)) {
    const work = mkdtempSync(join(tmpdir(), "sayit-dev-signing-"));
    try {
      chmodSync(work, 0o700);
      const generated = generateSelfSignedP12({ commonName: identity, days: 3650, password });
      const p12Path = join(work, "identity.p12");
      writeFileSync(p12Path, generated.p12Buffer, { mode: 0o600 });
      runTool(
        "/usr/bin/security",
        ["create-keychain", "-p", password, keychain],
        "创建本地开发签名钥匙串",
      );
      runTool(
        "/usr/bin/security",
        ["import", p12Path, "-k", keychain, "-P", password, "-f", "pkcs12", "-T", "/usr/bin/codesign"],
        "导入本地开发签名证书",
      );
      created = true;
      console.error(`dev-signing: 已在 ${keychain} 生成开发签名证书，首次运行需授权一次系统权限。`);
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  }

  runTool("/usr/bin/security", ["unlock-keychain", "-p", password, keychain], "解锁开发签名钥匙串");
  runTool(
    "/usr/bin/security",
    ["set-keychain-settings", "-u", keychain],
    "关闭开发签名钥匙串自动锁定",
  );
  runTool(
    "/usr/bin/security",
    ["set-key-partition-list", "-S", "apple-tool:,apple:,codesign:", "-s", "-k", password, keychain],
    "配置开发签名钥匙串访问权限",
  );
  const fingerprint = readCertificateFingerprint(keychain, identity);
  return { dir, keychain, identity, password, fingerprint, migrated, created };
}

function listUserKeychains() {
  const output = runTool(
    "/usr/bin/security",
    ["list-keychains", "-d", "user"],
    "读取用户钥匙串搜索列表",
  );
  return output
    .split(/\r?\n/)
    .map((line) => line.trim().replace(/^"(.*)"$/, "$1"))
    .filter(Boolean);
}

function canonicalPath(targetPath) {
  const resolved = resolve(targetPath);
  try {
    return realpathSync(resolved);
  } catch {
    return resolved;
  }
}

function withKeychainInSearchList(keychain, fn) {
  const resolved = canonicalPath(keychain);
  const previous = listUserKeychains();
  const alreadyPresent = previous.some((entry) => canonicalPath(entry) === resolved);
  if (alreadyPresent) return fn();
  runTool(
    "/usr/bin/security",
    ["list-keychains", "-d", "user", "-s", resolved, ...previous],
    "临时注册签名钥匙串",
  );
  try {
    return fn();
  } finally {
    spawnSync("/usr/bin/security", ["list-keychains", "-d", "user", "-s", ...previous], {
      stdio: "ignore",
    });
  }
}

export function signWithDevIdentity(targetPath, options = {}) {
  const signing = options.signing || ensureDevSigningIdentity(options);
  const args = [
    "--force",
    "--sign",
    signing.fingerprint.toUpperCase(),
    "--keychain",
    signing.keychain,
  ];
  if (options.identifier) {
    args.push("--identifier", options.identifier);
  }
  args.push(targetPath);
  withKeychainInSearchList(signing.keychain, () => {
    runTool("/usr/bin/codesign", args, `使用自签名证书签名 ${basename(targetPath)}`);
  });
  return signing;
}

function hasExpectedDesignatedRequirement(targetPath, { identifier, fingerprint }) {
  if (!existsSync(targetPath)) return false;
  const req = spawnSync("/usr/bin/codesign", ["-d", "-r-", targetPath], { encoding: "utf8" });
  if (req.error || req.status !== 0) return false;
  const output = `${req.stdout || ""}\n${req.stderr || ""}`;
  if (!output.includes(`certificate leaf = H"${fingerprint.toLowerCase()}"`)) return false;
  if (identifier && !output.includes(`identifier "${identifier}"`)) return false;
  return true;
}

export function hasExpectedDevSignature(targetPath, { identifier, fingerprint, deep = false }) {
  if (!hasExpectedDesignatedRequirement(targetPath, { identifier, fingerprint })) return false;
  const verifyArgs = ["--verify", "--strict"];
  if (deep) verifyArgs.push("--deep");
  verifyArgs.push(targetPath);
  const verify = spawnSync("/usr/bin/codesign", verifyArgs, { encoding: "utf8" });
  return !verify.error && verify.status === 0;
}

function cloneOrCopyFile(source, destination) {
  mkdirSync(dirname(destination), { recursive: true });
  const srcStat = statSync(source);
  // 删除旧文件保证生成新 inode，避免 macOS 内核 vnode 代码签名缓存错乱触发 SIGKILL。
  rmSync(destination, { force: true });
  const cloned = spawnSync("/bin/cp", ["-cp", source, destination], { stdio: "ignore" });
  if (cloned.error || cloned.status !== 0) {
    copyFileSync(source, destination);
    utimesSync(destination, srcStat.atime, srcStat.mtime);
  }
}

function fileMatchesStamp(path, stamp) {
  if (!stamp || !existsSync(path)) return false;
  const stat = statSync(path);
  return stat.size === stamp.size && Math.trunc(stat.mtimeMs) === stamp.mtimeMs;
}

function fileStamp(path) {
  const stat = statSync(path);
  return { size: stat.size, mtimeMs: Math.trunc(stat.mtimeMs) };
}

function syncFileIfChanged(source, destination) {
  if (!existsSync(source)) return false;
  if (existsSync(destination)) {
    const srcStat = statSync(source);
    const dstStat = statSync(destination);
    if (
      srcStat.size === dstStat.size &&
      Math.abs(srcStat.mtimeMs - dstStat.mtimeMs) < 10
    ) {
      return false;
    }
  }
  cloneOrCopyFile(source, destination);
  return true;
}

function syncDirectory(sourceDir, destinationDir, filter = null) {
  let changed = false;
  if (!existsSync(sourceDir)) {
    if (existsSync(destinationDir)) {
      rmSync(destinationDir, { recursive: true, force: true });
      return true;
    }
    return false;
  }
  mkdirSync(destinationDir, { recursive: true });
  const sourceEntries = readdirSync(sourceDir).filter((name) => !filter || filter(name));
  const expected = new Set(sourceEntries);
  for (const name of readdirSync(destinationDir)) {
    if (!expected.has(name)) {
      rmSync(join(destinationDir, name), { recursive: true, force: true });
      changed = true;
    }
  }
  for (const name of sourceEntries) {
    const src = join(sourceDir, name);
    const dst = join(destinationDir, name);
    const stat = lstatSync(src);
    if (stat.isDirectory()) {
      if (syncDirectory(src, dst)) changed = true;
    } else if (stat.isFile()) {
      if (syncFileIfChanged(src, dst)) changed = true;
    }
  }
  return changed;
}

function buildDevInfoPlist(repoRoot, executableName) {
  const tauriConfig = JSON.parse(readFileSync(resolve(repoRoot, "src-tauri/tauri.conf.json"), "utf8"));
  const macConfig = JSON.parse(readFileSync(resolve(repoRoot, "src-tauri/tauri.macos.conf.json"), "utf8"));
  const baseInfoPlist = readFileSync(resolve(repoRoot, "src-tauri/Info.plist"), "utf8");
  const dictMatch = baseInfoPlist.match(/<dict>([\s\S]*?)<\/dict>/);
  const usageEntries = dictMatch ? dictMatch[1].trim() : "";
  const version = tauriConfig.version || "0.0.0";
  const minSystemVersion = macConfig.bundle?.macOS?.minimumSystemVersion || "15.5";

  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
    '<plist version="1.0">',
    "<dict>",
    "  <key>CFBundleDevelopmentRegion</key>",
    "  <string>zh_CN</string>",
    "  <key>CFBundleDisplayName</key>",
    "  <string>说吧!开发版</string>",
    "  <key>CFBundleExecutable</key>",
    `  <string>${executableName}</string>`,
    "  <key>CFBundleIconFile</key>",
    "  <string>icon.icns</string>",
    "  <key>CFBundleIdentifier</key>",
    `  <string>${DEV_BUNDLE_IDENTIFIER}</string>`,
    "  <key>CFBundleInfoDictionaryVersion</key>",
    "  <string>6.0</string>",
    "  <key>CFBundleName</key>",
    "  <string>说吧!开发版</string>",
    "  <key>CFBundlePackageType</key>",
    "  <string>APPL</string>",
    "  <key>CFBundleShortVersionString</key>",
    `  <string>${version}</string>`,
    "  <key>CFBundleVersion</key>",
    `  <string>${version}</string>`,
    "  <key>LSMinimumSystemVersion</key>",
    `  <string>${minSystemVersion}</string>`,
    "  <key>NSHighResolutionCapable</key>",
    "  <true/>",
    ...(usageEntries ? [`  ${usageEntries}`] : []),
    "</dict>",
    "</plist>",
    "",
  ].join("\n");
}

function ensureDevLauncher(signingDir, repoRoot) {
  const launcherPath = join(signingDir, "sayit-dev-launcher");
  const launcherSource = resolve(repoRoot, "scripts/macos-dev-launcher.c");
  const needsCompile =
    !existsSync(launcherPath) ||
    statSync(launcherSource).mtimeMs > statSync(launcherPath).mtimeMs;
  if (needsCompile) {
    runTool("/usr/bin/cc", ["-O2", "-o", launcherPath, launcherSource], "编译开发态免责启动器");
  }
  return launcherPath;
}

function resolveRuntimeLibsDir(repoRoot, binaryPath) {
  const candidates = [
    resolve(repoRoot, "src-tauri/target/runtime-libs"),
    resolve(dirname(binaryPath), "Frameworks"),
  ];
  for (const candidate of candidates) {
    if (existsSync(candidate) && readdirSync(candidate).some((name) => name.endsWith(".dylib"))) {
      return candidate;
    }
  }
  return null;
}

function collectFrameworksStamp(runtimeLibsDir) {
  if (!runtimeLibsDir || !existsSync(runtimeLibsDir)) return {};
  const entries = readdirSync(runtimeLibsDir)
    .filter((name) => name.endsWith(".dylib"))
    .sort();
  const stamps = {};
  for (const name of entries) {
    stamps[name] = fileStamp(join(runtimeLibsDir, name));
  }
  return stamps;
}

function frameworksStampEqual(current, previous, frameworksDir) {
  if (!previous || typeof previous !== "object") return false;
  const currentNames = Object.keys(current);
  const previousNames = Object.keys(previous);
  if (currentNames.length !== previousNames.length) return false;
  for (const name of currentNames) {
    const cur = current[name];
    const prev = previous[name];
    if (!prev || cur.size !== prev.size || cur.mtimeMs !== prev.mtimeMs) return false;
    if (!existsSync(join(frameworksDir, name))) return false;
  }
  return true;
}

/**
 * 将 Cargo 编译出的开发态二进制装入固定位置的 SayItDev.app 并用本地开发证书签名，
 * 使 TCC 按 Bundle ID（client_type = 0）而非路径绑定权限，跨重编与 worktree 持久保留。
 */
export function prepareDevAppBundle(binaryPath, options = {}) {
  const repoRoot = resolve(options.repoRoot || defaultRepoRoot);
  const resolvedBinary = resolve(binaryPath);
  if (!existsSync(resolvedBinary)) {
    throw new Error(`开发版可执行文件不存在：${resolvedBinary}`);
  }
  const signing = ensureDevSigningIdentity({ repoRoot, signingDir: options.signingDir });
  const launcherPath = ensureDevLauncher(signing.dir, repoRoot);

  const appPath = join(signing.dir, "SayItDev.app");
  const contentsDir = join(appPath, "Contents");
  const macosDir = join(contentsDir, "MacOS");
  const frameworksDir = join(contentsDir, "Frameworks");
  const resourcesDir = join(contentsDir, "Resources");
  const executableName = basename(resolvedBinary);
  const executablePath = join(macosDir, executableName);
  const stampPath = join(signing.dir, "sayit-dev-app.stamp.json");

  mkdirSync(macosDir, { recursive: true });
  mkdirSync(resourcesDir, { recursive: true });

  let previousStamp = {};
  if (existsSync(stampPath)) {
    try {
      previousStamp = JSON.parse(readFileSync(stampPath, "utf8"));
    } catch {
      previousStamp = {};
    }
  }

  let changed = false;

  const infoPlistPath = join(contentsDir, "Info.plist");
  const expectedPlist = buildDevInfoPlist(repoRoot, executableName);
  if (!existsSync(infoPlistPath) || readFileSync(infoPlistPath, "utf8") !== expectedPlist) {
    writeFileSync(infoPlistPath, expectedPlist);
    changed = true;
  }

  const iconSource = resolve(repoRoot, "src-tauri/icons/icon.icns");
  if (syncFileIfChanged(iconSource, join(resourcesDir, "icon.icns"))) {
    changed = true;
  }

  const resourcesSource = resolve(repoRoot, "src-tauri/resources");
  if (syncDirectory(resourcesSource, join(resourcesDir, "resources"))) {
    changed = true;
  }

  const runtimeLibsDir = resolveRuntimeLibsDir(repoRoot, resolvedBinary);
  const currentFrameworksStamp = collectFrameworksStamp(runtimeLibsDir);
  // dylib 在拷贝进 Frameworks 后会被签名而改变目标 size/mtime，只能按源 dylib stamp 判断是否需要重同步。
  const frameworksChanged = !frameworksStampEqual(
    currentFrameworksStamp,
    previousStamp.sourceFrameworks,
    frameworksDir,
  );
  if (frameworksChanged) {
    if (runtimeLibsDir) {
      syncDirectory(runtimeLibsDir, frameworksDir, (name) => name.endsWith(".dylib"));
    } else if (existsSync(frameworksDir)) {
      rmSync(frameworksDir, { recursive: true, force: true });
    }
    changed = true;
  }

  // 清理历史上其他可执行名残留，避免 bundle 内出现多余未签名 Mach-O。
  for (const entry of readdirSync(macosDir)) {
    if (entry !== executableName) {
      rmSync(join(macosDir, entry), { recursive: true, force: true });
      changed = true;
    }
  }

  const currentBinaryStamp = fileStamp(resolvedBinary);
  const binaryChanged =
    !existsSync(executablePath) ||
    previousStamp.sourceBinaryPath !== resolvedBinary ||
    !fileMatchesStamp(resolvedBinary, previousStamp.sourceBinaryStamp);
  if (binaryChanged) {
    cloneOrCopyFile(resolvedBinary, executablePath);
    chmodSync(executablePath, 0o755);
    changed = true;
  }

  const signatureValid =
    !changed &&
    previousStamp.fingerprint === signing.fingerprint &&
    hasExpectedDevSignature(appPath, {
      identifier: DEV_BUNDLE_IDENTIFIER,
      fingerprint: signing.fingerprint,
      deep: true,
    });

  if (!signatureValid) {
    if (existsSync(frameworksDir)) {
      for (const name of readdirSync(frameworksDir).filter((item) => item.endsWith(".dylib"))) {
        const dylibPath = join(frameworksDir, name);
        if (
          frameworksChanged ||
          !hasExpectedDevSignature(dylibPath, { fingerprint: signing.fingerprint })
        ) {
          signWithDevIdentity(dylibPath, { signing });
        }
      }
    }
    signWithDevIdentity(appPath, { signing, identifier: DEV_BUNDLE_IDENTIFIER });
    writeFileSync(
      stampPath,
      `${JSON.stringify(
        {
          fingerprint: signing.fingerprint,
          sourceBinaryPath: resolvedBinary,
          sourceBinaryStamp: currentBinaryStamp,
          sourceFrameworks: currentFrameworksStamp,
        },
        null,
        2,
      )}\n`,
    );
  }

  return {
    appPath,
    executablePath,
    launcherPath,
    fingerprint: signing.fingerprint,
    resigned: !signatureValid,
  };
}

function signAppBundleWithIdentity(appPath, signing) {
  const resolvedApp = resolve(appPath);
  if (!existsSync(resolvedApp)) {
    throw new Error(`待签名的 macOS 应用包不存在：${resolvedApp}`);
  }
  const infoPlist = join(resolvedApp, "Contents/Info.plist");
  const mainExecutable = runTool(
    "/usr/bin/plutil",
    ["-extract", "CFBundleExecutable", "raw", "-o", "-", infoPlist],
    "读取应用包主程序名",
  ).trim();
  const bundleIdentifier = runTool(
    "/usr/bin/plutil",
    ["-extract", "CFBundleIdentifier", "raw", "-o", "-", infoPlist],
    "读取应用包标识",
  ).trim();

  withKeychainInSearchList(signing.keychain, () => {
    const frameworksDir = join(resolvedApp, "Contents/Frameworks");
    if (existsSync(frameworksDir)) {
      for (const name of readdirSync(frameworksDir).sort()) {
        const target = join(frameworksDir, name);
        if (lstatSync(target).isFile()) {
          signWithDevIdentity(target, { signing });
        }
      }
    }

    const macosDir = join(resolvedApp, "Contents/MacOS");
    if (existsSync(macosDir)) {
      for (const name of readdirSync(macosDir).sort()) {
        if (name === mainExecutable) continue;
        const target = join(macosDir, name);
        if (!lstatSync(target).isFile()) continue;
        // Apple 语音识别助手必须沿用主应用标识（validate-macos-bundle.mjs 会校验）。
        const identifier = name === "sayit-apple-speech" ? bundleIdentifier : undefined;
        signWithDevIdentity(target, { signing, identifier });
      }
    }

    signWithDevIdentity(resolvedApp, { signing, identifier: bundleIdentifier });
  });

  runTool(
    "/usr/bin/codesign",
    ["--verify", "--deep", "--strict", resolvedApp],
    "校验应用包代码签名",
  );
  if (
    !hasExpectedDesignatedRequirement(resolvedApp, {
      identifier: bundleIdentifier,
      fingerprint: signing.fingerprint,
    })
  ) {
    throw new Error(`应用包签名未绑定固定证书指纹（预期 ${signing.fingerprint}）：${resolvedApp}`);
  }
  return signing;
}

/**
 * 为本地打包产出的应用包做由内到外的自签名，保持固定证书指纹以保留本机权限。
 */
export function signLocalAppBundle(appPath, options = {}) {
  const signing = ensureDevSigningIdentity(options);
  return signAppBundleWithIdentity(appPath, signing);
}

/**
 * 导入一次性临时钥匙串中的免费固定自签名 .p12 证书，由内到外签署应用包并在结束后彻底清理钥匙串，
 * 使正式版跨版本更新保留 macOS TCC 权限且用户端无需信任证书。
 */
export function signAppBundleWithP12(appPath, { p12Base64, p12Password } = {}) {
  if (process.platform !== "darwin") {
    throw new Error("macOS 应用包签名仅支持在 macOS 上运行");
  }
  const encoded = String(p12Base64 ?? "").replace(/\s+/g, "");
  const password = String(p12Password ?? "").trim();
  if (!encoded || !password) {
    throw new Error("使用 .p12 签名必须提供非空的 p12Base64 与 p12Password");
  }
  const p12Bytes = Buffer.from(encoded, "base64");
  if (p12Bytes.length === 0) {
    throw new Error("无法解码自签名 .p12 内容");
  }

  const workDir = mkdtempSync(join(tmpdir(), "sayit-p12-signing-"));
  const keychain = join(workDir, "ephemeral.keychain-db");
  let keychainCreated = false;
  try {
    chmodSync(workDir, 0o700);
    const p12Path = join(workDir, "identity.p12");
    writeFileSync(p12Path, p12Bytes, { mode: 0o600 });
    const keychainPassword = randomBytes(24).toString("base64url");

    runTool(
      "/usr/bin/security",
      ["create-keychain", "-p", keychainPassword, keychain],
      "创建临时签名钥匙串",
    );
    keychainCreated = true;
    runTool(
      "/usr/bin/security",
      ["unlock-keychain", "-p", keychainPassword, keychain],
      "解锁临时签名钥匙串",
    );
    runTool(
      "/usr/bin/security",
      ["set-keychain-settings", "-u", keychain],
      "关闭临时签名钥匙串自动锁定",
    );
    runTool(
      "/usr/bin/security",
      ["import", p12Path, "-k", keychain, "-P", password, "-f", "pkcs12", "-T", "/usr/bin/codesign"],
      "导入固定自签名证书",
    );
    runTool(
      "/usr/bin/security",
      [
        "set-key-partition-list",
        "-S",
        "apple-tool:,apple:,codesign:",
        "-s",
        "-k",
        keychainPassword,
        keychain,
      ],
      "配置临时签名钥匙串访问权限",
    );

    const fingerprint = readSingleCertificateFingerprint(keychain);
    signAppBundleWithIdentity(appPath, { keychain, fingerprint });
    console.error(`mac-signing: 已使用固定自签名证书签名 ${basename(resolve(appPath))}（指纹 ${fingerprint}）。`);
    return { fingerprint };
  } finally {
    if (keychainCreated) {
      spawnSync("/usr/bin/security", ["delete-keychain", keychain], { stdio: "ignore" });
    }
    rmSync(workDir, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [subcommand, target] = process.argv.slice(2);
  if (subcommand === "prepare-dev-app") {
    if (!target) {
      console.error("用法：node scripts/macos-dev-signing.mjs prepare-dev-app <二进制路径>");
      process.exit(64);
    }
    const prepared = prepareDevAppBundle(target);
    process.stdout.write(`${prepared.launcherPath}\n${prepared.executablePath}\n`);
  } else if (subcommand === "sign-app") {
    if (!target) {
      console.error("用法：node scripts/macos-dev-signing.mjs sign-app <应用包路径>");
      process.exit(64);
    }
    signLocalAppBundle(target);
  } else if (subcommand === "generate-release-p12") {
    if (!target) {
      console.error("用法：node scripts/macos-dev-signing.mjs generate-release-p12 <输出目录>");
      process.exit(64);
    }
    const outDir = resolve(target);
    const p12Path = join(outDir, "sayit-mac-signing.p12");
    if (existsSync(p12Path)) {
      console.error(`拒绝覆盖已有发布证书：${p12Path}`);
      process.exit(1);
    }
    mkdirSync(outDir, { recursive: true, mode: 0o700 });
    try {
      chmodSync(outDir, 0o700);
    } catch {
      // 忽略非 POSIX 文件系统权限错误
    }
    const generated = generateSelfSignedP12();
    writeFileSync(p12Path, generated.p12Buffer, { mode: 0o600 });
    writeFileSync(join(outDir, "sayit-mac-signing.p12.base64"), `${generated.p12Base64}\n`, {
      mode: 0o600,
    });
    writeFileSync(join(outDir, "sayit-mac-signing.password"), `${generated.password}\n`, {
      mode: 0o600,
    });
    writeFileSync(
      join(outDir, "sayit-mac-signing.fingerprint.txt"),
      `CN=${generated.commonName}\nSHA1=${generated.fingerprint}\n`,
      { mode: 0o644 },
    );
    process.stdout.write(`已生成免费固定自签名证书（CN=${generated.commonName}，SHA1=${generated.fingerprint}）-> ${outDir}\n`);
  } else {
    console.error("未知子命令，支持：prepare-dev-app | sign-app | generate-release-p12");
    process.exit(64);
  }
}
